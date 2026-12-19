//! MSCompressed 元数据和随机读取。只有 reset 边界可以从空字典开始解码。
use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Mutex, MutexGuard};
use std::thread;

use lzxd::{Lzxd, MAX_CHUNK_SIZE, WindowSize};

use super::binary::{corrupt, end, limit, read, u32_at, u64_at};
use super::directory::Directory;
use super::{Limits, MAX_LZX_WINDOW, Section};
use crate::{RandomAccess, Result};

const FRAME: u64 = MAX_CHUNK_SIZE as u64;
// 限定单个压缩帧的输入缓冲区。即使字典有 2 MiB，一帧仍只输出 32 KiB。
const MAX_INPUT: u64 = 2 * FRAME;
const STORAGE: &[u8] = b"::DataSpace/Storage/MSCompressed/";
const RESET: &[u8] = b"Transform/{7FC28940-9D31-11D0-9B27-00A0C91E9C7C}/InstanceData/ResetTable";

pub(super) struct Compressed {
    window: WindowSize,
    interval: usize,
    // 绝对文件偏移，统一包含流终点。
    offsets: Vec<u64>,
    cache: Mutex<Cache>,
    extra: u64,
    workers: usize,
    prefetch: Mutex<()>,
}

#[derive(Default)]
struct Cache {
    capacity: usize,
    frames: VecDeque<(usize, Vec<u8>)>,
    // 顺序读可直接续用上一次的解码状态，出错时整个状态丢弃。
    decoder: Option<(usize, Decoder)>,
    previous_end: Option<u64>,
}

impl Compressed {
    pub fn parse(src: &dyn RandomAccess, dir: &Directory, limits: &Limits) -> Result<Option<Self>> {
        let mut control = None;
        let mut reset = None;
        let mut content = None;
        let mut span = None;
        let mut largest = None;
        for entry in &dir.entries {
            if entry.section == Section::Compressed {
                let stop = end(entry.offset, entry.length, u64::MAX, "section 1 extent")?;
                largest = Some(stop.max(largest.unwrap_or(0)));
            }
            let raw = entry.raw_path.strip_prefix(b"/").unwrap_or(&entry.raw_path);
            let Some(name) = raw.strip_prefix(STORAGE) else {
                continue;
            };
            let slot = match name {
                b"ControlData" => &mut control,
                b"Content" => &mut content,
                b"SpanInfo" => &mut span,
                RESET => &mut reset,
                _ => continue,
            };
            if entry.section != Section::Uncompressed || slot.is_some() {
                return Err(corrupt("MSCompressed metadata", dir.data));
            }
            *slot = Some((
                end(dir.data, entry.offset, src.len(), "MSCompressed offset")?,
                entry.length,
            ));
        }
        if largest.is_none()
            && content.is_none()
            && control.is_none()
            && reset.is_none()
            && span.is_none()
        {
            return Ok(None);
        }
        let missing = || corrupt("missing MSCompressed metadata", dir.data);
        let (ctrl, ctrl_len) = control.ok_or_else(missing)?;
        let (window, interval) = control_data(src, ctrl, ctrl_len, limits)?;
        let offsets = reset_table(
            src,
            reset.ok_or_else(missing)?,
            content.ok_or_else(missing)?,
            span,
            largest.unwrap_or(0),
            limits,
        )?;
        Ok(Some(Self {
            window,
            interval,
            offsets,
            extra: limits.max_extra_decode_bytes,
            workers: limits
                .prefetch_workers
                .unwrap_or_else(|| thread::available_parallelism().map_or(1, usize::from))
                .min(8),
            prefetch: Mutex::new(()),
            cache: Mutex::new(Cache {
                capacity: limits.cache_blocks,
                ..Cache::default()
            }),
        }))
    }

    fn cache(&self) -> Result<MutexGuard<'_, Cache>> {
        self.cache.lock().map_err(|_| corrupt("LZX cache", 0))
    }

    pub(super) fn clear_cache(&self) {
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let capacity = cache.capacity;
        let old = std::mem::replace(
            &mut *cache,
            Cache {
                capacity,
                ..Cache::default()
            },
        );
        drop(cache);
        drop(old);
    }

    pub fn read_into(
        &self,
        src: &dyn RandomAccess,
        mut start: u64,
        mut buf: &mut [u8],
        full: bool,
    ) -> Result<()> {
        let sequential = full && self.cache()?.previous_end.take() == Some(start);
        let mut state = ReadState {
            remaining: self.extra.saturating_add(buf.len() as u64),
            decoder: None,
            input: Vec::new(),
        };
        while !buf.is_empty() {
            let frame = usize::try_from(start / FRAME).map_err(|_| corrupt("LZX frame", start))?;
            let from = (start % FRAME) as usize;
            let n = buf.len().min(MAX_CHUNK_SIZE - from);
            if sequential && frame.is_multiple_of(self.interval) {
                // 整帧计入起始偏移，给回退按需读取保留足额预算。
                let requested = (buf.len() as u64).saturating_add(from as u64);
                self.read_ahead(src, frame, &mut state, requested)?;
            }
            let (out, rest) = buf.split_at_mut(n);
            self.copy_frame(src, &mut state, frame, from, out)?;
            buf = rest;
            start = end(start, n as u64, u64::MAX, "LZX range")?;
        }
        let mut cache = self.cache()?;
        cache.previous_end = full.then_some(start);
        if state.decoder.is_some() {
            cache.decoder = state.decoder;
        }
        Ok(())
    }

    // 同一容器最多一个预取批次，按需读取不等待其他调用的预取。
    fn read_ahead(
        &self,
        src: &dyn RandomAccess,
        first: usize,
        state: &mut ReadState,
        requested: u64,
    ) -> Result<()> {
        let Ok(_guard) = self.prefetch.try_lock() else {
            return Ok(());
        };
        let capacity = {
            let cache = self.cache()?;
            if cache.contains(first) {
                return Ok(());
            }
            cache.capacity
        };
        let count = (capacity / 2)
            .min(64)
            .min(self.offsets.len().saturating_sub(1).saturating_sub(first));
        let groups = count / self.interval;
        let workers = self.workers.min(groups);
        if groups < 4 || workers <= 1 {
            return Ok(());
        }
        let count = groups * self.interval;
        // 预取失败也消耗预算。保留本次余下的按需读取额度（含末帧填充）。
        let probe_bytes = if first + count == self.offsets.len() - 1 {
            self.interval as u64 * FRAME
        } else {
            0
        };
        let cost = count as u64 * FRAME + probe_bytes;
        // 若本次请求触及最后一个区间，回退时还需保留末字复核的开销。
        let frames = requested.div_ceil(FRAME);
        let last_reset = (self.offsets.len() - 2) / self.interval * self.interval;
        let tail = frames.saturating_sub(last_reset.saturating_sub(first) as u64);
        if state.remaining.saturating_sub(cost) / FRAME < frames + tail {
            return Ok(());
        }
        let offsets = &self.offsets[first..=first + count];
        let at = offsets[0];
        // 表项已验证严格递增且每帧压缩长度 <= 64 KiB，整个批次 <= 4 MiB。
        let mut input = vec![0; (offsets[count] - at) as usize];
        if read(src, at, &mut input).is_err() {
            return Ok(());
        }
        state.remaining -= cost;
        let mut blocks = vec![Vec::new(); count];
        let batch = groups.div_ceil(workers) * self.interval;
        let success = run_workers(&mut blocks, batch, |start, output| {
            for (k, group) in output.chunks_mut(self.interval).enumerate() {
                let mut decoder = Decoder::new(self.window);
                // 只有最后一个区间会使用已预扣的复核额度。
                let mut probe = probe_bytes;
                for (index, block) in group.iter_mut().enumerate() {
                    let i = start + k * self.interval + index;
                    let Some(data) =
                        input.get((offsets[i] - at) as usize..(offsets[i + 1] - at) as usize)
                    else {
                        break;
                    };
                    let Ok(frame) = self.decode(&mut decoder, data, first + i, &mut probe) else {
                        break;
                    };
                    block.extend_from_slice(frame);
                }
            }
        });
        if success {
            let mut cache = self.cache()?;
            for (n, block) in (first..first + count).zip(blocks).rev() {
                if !block.is_empty() && !cache.contains(n) {
                    cache.insert(n, block);
                }
            }
        }
        Ok(())
    }

    fn copy_frame(
        &self,
        src: &dyn RandomAccess,
        state: &mut ReadState,
        frame: usize,
        from: usize,
        out: &mut [u8],
    ) -> Result<()> {
        let reset = frame - frame % self.interval;
        let reusable = {
            let mut cache = self.cache()?;
            if let Some(pos) = cache.frames.iter().position(|(n, _)| *n == frame) {
                let item = cache
                    .frames
                    .remove(pos)
                    .ok_or_else(|| corrupt("LZX cache", frame as u64))?;
                copy_bytes(&item.1, from, out)?;
                cache.frames.push_front(item);
                return Ok(());
            }
            state
                .decoder
                .take()
                .filter(|(next, _)| (reset..=frame).contains(next))
                .or_else(|| {
                    cache
                        .decoder
                        .take()
                        .filter(|(next, _)| (reset..=frame).contains(next))
                })
        };
        let first = reusable.as_ref().map_or(reset, |(next, _)| *next);
        let cost = (frame - first + 1) as u64 * FRAME;
        self.charge(&mut state.remaining, cost)?;
        let mut decoder =
            reusable.map_or_else(|| Decoder::new(self.window), |(_, decoder)| decoder);
        for i in first..=frame {
            let pair = self
                .offsets
                .get(i..=i + 1)
                .ok_or_else(|| corrupt("LZX frame", i as u64))?;
            let at = pair[0];
            state.input.resize((pair[1] - at) as usize, 0);
            read(src, at, &mut state.input)?;
            let data = self.decode(&mut decoder, &state.input, i, &mut state.remaining)?;
            if i == frame {
                copy_bytes(data, from, out)?;
            }
            let mut cache = self.cache()?;
            if cache.capacity > 0 && !cache.contains(i) {
                cache.insert(i, data.to_vec());
            }
        }
        if frame + 1 < self.offsets.len() - 1 && !(frame + 1).is_multiple_of(self.interval) {
            state.decoder = Some((frame + 1, decoder));
        }
        Ok(())
    }

    fn charge(&self, remaining: &mut u64, cost: u64) -> Result<()> {
        *remaining = remaining
            .checked_sub(cost)
            .ok_or(crate::ChmError::LimitExceeded {
                what: "extra LZX decode bytes",
                limit: self.extra,
            })?;
        Ok(())
    }

    fn decode<'a>(
        &self,
        decoder: &'a mut Decoder,
        data: &[u8],
        frame: usize,
        remaining: &mut u64,
    ) -> Result<&'a [u8]> {
        let at = self.offsets[frame];
        let bad = || corrupt("LZX frame", at);
        if frame.is_multiple_of(self.interval) {
            // lzxd 不公开块剩余长度和消耗的输入字节。reset 处可独立校验首块头。
            // 先跳过 E8 标志及可选的 32 位参数，再取 3 位块类型和 24 位输出长度。
            let skip = if data.get(1).is_some_and(|b| b & 0x80 != 0) {
                4
            } else {
                0
            };
            let h = data.get(skip..skip + 4).ok_or_else(bad)?;
            let header = u32_at(h, 0).rotate_left(16);
            let kind = (header >> 28) & 7;
            let size = u64::from((header >> 4) & 0xff_ffff);
            let count = self.interval.min(self.offsets.len() - 1 - frame);
            let padded = count as u64 * FRAME;
            if size > padded {
                return Err(bad());
            }
            // 未压缩块若覆盖整个区间，只有头、三个距离寄存器和原始数据，没有尾随字。
            if kind == 3 && size == padded {
                if self.offsets[frame + count] - at != 16 + skip as u64 + size {
                    return Err(bad());
                }
            } else if frame + count == self.offsets.len() - 1 {
                decoder.tail_probe = Some(Box::new(Lzxd::new(self.window)));
            }
        }
        // lzxd 到达请求输出长度即停止。末帧允许最后一个 16 位字内的对齐位，
        // 若去掉整个末字仍能解出完整帧，则 Content 含多余数据。复核同样计费。
        if let Some(probe) = &mut decoder.tail_probe {
            self.charge(remaining, FRAME)?;
            let last = frame == self.offsets.len() - 2;
            let input = if last {
                data.split_last_chunk::<2>().ok_or_else(bad)?.0
            } else {
                data
            };
            let complete = catch_unwind(AssertUnwindSafe(|| {
                probe
                    .decompress_next(input, MAX_CHUNK_SIZE)
                    .is_ok_and(|out| out.len() == MAX_CHUNK_SIZE)
            }))
            .map_err(|_| bad())?;
            if complete == last {
                return Err(bad());
            }
        }
        // CHM 按 32 KiB 物理帧解码，逻辑末帧由 ResetTable 的长度和条目边界裁剪。
        // 解码异常时调用方丢弃字典，不缓存部分结果。
        let main = &mut decoder.main;
        let output = catch_unwind(AssertUnwindSafe(move || {
            let state = main;
            state.decompress_next(data, MAX_CHUNK_SIZE)
        }))
        .map_err(|_| bad())?
        .map_err(|_| bad())?;
        if output.len() != MAX_CHUNK_SIZE {
            return Err(bad());
        }
        Ok(output)
    }
}

struct Decoder {
    main: Lzxd,
    // 只在最后一个 reset 区间需要，和主解码器共享生命周期。
    tail_probe: Option<Box<Lzxd>>,
}

impl Decoder {
    fn new(window: WindowSize) -> Self {
        Self {
            main: Lzxd::new(window),
            tail_probe: None,
        }
    }
}

struct ReadState {
    remaining: u64,
    decoder: Option<(usize, Decoder)>,
    input: Vec<u8>,
}

fn copy_bytes(data: &[u8], from: usize, out: &mut [u8]) -> Result<()> {
    let bytes = data
        .get(from..)
        .and_then(|s| s.get(..out.len()))
        .ok_or_else(|| corrupt("LZX output", from as u64))?;
    out.copy_from_slice(bytes);
    Ok(())
}

fn run_workers(
    blocks: &mut [Vec<u8>],
    batch: usize,
    work: impl Fn(usize, &mut [Vec<u8>]) + Sync,
) -> bool {
    thread::scope(|scope| {
        let mut handles = Vec::new();
        let mut ok = true;
        let work = &work;
        for (j, output) in blocks.chunks_mut(batch).enumerate() {
            match thread::Builder::new().spawn_scoped(scope, move || work(j * batch, output)) {
                Ok(handle) => handles.push(handle),
                Err(_) => {
                    ok = false;
                    break;
                }
            }
        }
        // 不短路。所有线程都要显式 join，避免 scope 再次抛出子线程异常。
        for handle in handles {
            ok &= handle.join().is_ok();
        }
        ok
    })
}

impl Cache {
    fn contains(&self, n: usize) -> bool {
        self.frames.iter().any(|(key, _)| *key == n)
    }

    fn insert(&mut self, n: usize, block: Vec<u8>) {
        if self.frames.len() == self.capacity {
            self.frames.pop_back();
        }
        self.frames.push_front((n, block));
    }
}

fn reset_table(
    src: &dyn RandomAccess,
    (table, table_len): (u64, u64),
    (base, compressed): (u64, u64),
    span: Option<(u64, u64)>,
    largest: u64,
    limits: &Limits,
) -> Result<Vec<u64>> {
    let bad = || corrupt("LZX ResetTable", table);
    if table_len < 40 {
        return Err(bad());
    }
    let mut h = [0; 40];
    read(src, table, &mut h)?;
    let count = u64::from(u32_at(&h, 4));
    let length = u64_at(&h, 16);
    limit("reset table entries", count, limits.max_reset_table_entries)?;
    limit(
        "uncompressed length",
        length,
        limits.max_uncompressed_length,
    )?;
    let frames = length.div_ceil(FRAME);
    if u32_at(&h, 0) != 2
        || u32_at(&h, 8) != 8
        || u32_at(&h, 12) != 40
        || count.checked_mul(8).and_then(|n| n.checked_add(40)) != Some(table_len)
        || u64_at(&h, 24) != compressed
        || u64_at(&h, 32) != FRAME
        || !(frames..=frames + 1).contains(&count)
        || largest > length
        || (frames == 0 && compressed != 0)
    {
        return Err(bad());
    }
    if let Some((at, len)) = span {
        let mut b = [0; 8];
        if len != 8 {
            return Err(corrupt("SpanInfo length", at));
        }
        read(src, at, &mut b)?;
        if u64::from_le_bytes(b) != length {
            return Err(corrupt("SpanInfo", at));
        }
    }
    let mut offsets = Vec::new();
    let capacity = usize::try_from(frames + 1).map_err(|_| bad())?;
    offsets.try_reserve_exact(capacity).map_err(|_| bad())?;
    // 以定长小批次读取，不按不可信的表长再分配一份原始字节。
    let mut buf = [0; 8192];
    let mut at = end(table, 40, src.len(), "LZX ResetTable")?;
    let mut remaining = table_len - 40;
    while remaining > 0 {
        let n = remaining.min(buf.len() as u64);
        let batch = &mut buf[..n as usize];
        read(src, at, batch)?;
        for item in batch.as_chunks::<8>().0 {
            let offset = u64::from_le_bytes(*item);
            if offset > compressed || (offsets.is_empty() && offset != 0) {
                return Err(bad());
            }
            offsets.push(end(base, offset, src.len(), "LZX offset")?);
        }
        at = end(at, n, src.len(), "LZX ResetTable")?;
        remaining -= n;
    }
    // chmcmd 多写一个哨兵。只允许它精确地指向 Content 末尾。
    let last = end(base, compressed, src.len(), "LZX Content")?;
    if count == frames {
        offsets.push(last);
    }
    if offsets.last() != Some(&last)
        || offsets
            .windows(2)
            .any(|pair| !matches!(pair[1].checked_sub(pair[0]), Some(2..=MAX_INPUT)))
    {
        return Err(bad());
    }

    Ok(offsets)
}

fn control_data(
    src: &dyn RandomAccess,
    at: u64,
    length: u64,
    limits: &Limits,
) -> Result<(WindowSize, usize)> {
    let bad = || corrupt("LZX ControlData", at);
    if !matches!(length, 24 | 28) {
        return Err(bad());
    }
    let mut data = [0; 24];
    read(src, at, &mut data)?;
    if (u64::from(u32_at(&data, 0)) + 1) * 4 != length || &data[4..8] != b"LZXC" {
        return Err(bad());
    }
    let unit = match u32_at(&data, 8) {
        1 => 1,
        2 => MAX_CHUNK_SIZE as u32,
        _ => return Err(bad()),
    };
    let interval = u32_at(&data, 12).checked_mul(unit).ok_or_else(bad)?;
    let size = u32_at(&data, 16).checked_mul(unit).ok_or_else(bad)?;
    if size > MAX_LZX_WINDOW {
        return Err(bad());
    }
    let window = match size {
        32768 => WindowSize::KB32,
        65536 => WindowSize::KB64,
        131072 => WindowSize::KB128,
        262144 => WindowSize::KB256,
        524288 => WindowSize::KB512,
        1048576 => WindowSize::MB1,
        2097152 => WindowSize::MB2,
        _ => return Err(bad()),
    };
    let windows = u32_at(&data, 20);
    if interval == 0 || windows == 0 || !interval.is_multiple_of(size / 2) {
        return Err(bad());
    }
    // 与 chmlib 的 reset_blkcount 一致，ControlData 的最后一个参数以半窗口为单位。
    let frames = u64::from(interval / (size / 2)) * u64::from(windows);
    limit("LZX reset frames", frames, limits.max_reset_frames)?;
    u32::try_from(frames)
        .ok()
        .and_then(|n| n.checked_mul(MAX_CHUNK_SIZE as u32))
        .ok_or_else(bad)?;
    Ok((window, frames as usize))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worker_panic_discards_the_batch_and_joins_other_workers() {
        let mut blocks = vec![Vec::new(); 4];
        assert!(!run_workers(&mut blocks, 2, |first, output| {
            if first == 0 {
                panic!("模拟工作线程失败");
            }
            output[0].push(1);
        }));
        assert_eq!(blocks[2], [1]);
    }

    #[test]
    fn a_short_cached_frame_returns_corrupt_instead_of_panicking() {
        assert!(matches!(
            copy_bytes(&[1], 1, &mut [0]),
            Err(crate::ChmError::Corrupt { .. })
        ));
        assert!(matches!(
            copy_bytes(&[1], usize::MAX, &mut [0]),
            Err(crate::ChmError::Corrupt { .. })
        ));
    }
}
