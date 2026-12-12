//! MSCompressed 元数据和随机读取。只有 reset 边界可以从空字典开始解码。
use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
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
}

#[derive(Default)]
struct Cache {
    capacity: usize,
    frames: VecDeque<(usize, Vec<u8>)>,
    // 顺序读可直接续用上一次的解码状态，出错时整个状态丢弃。
    decoder: Option<(usize, Lzxd)>,
    input: Vec<u8>,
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
        let (window, interval) = control_data(src, ctrl, ctrl_len)?;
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
            cache: Mutex::new(Cache {
                capacity: limits.cache_blocks,
                ..Cache::default()
            }),
        }))
    }

    pub fn read_into(
        &self,
        src: &dyn RandomAccess,
        mut start: u64,
        mut buf: &mut [u8],
        full: bool,
    ) -> Result<()> {
        let mut cache = self.cache.lock().map_err(|_| corrupt("LZX cache", start))?;
        let sequential = full && cache.previous_end.take() == Some(start);
        while !buf.is_empty() {
            let frame = usize::try_from(start / FRAME).map_err(|_| corrupt("LZX frame", start))?;
            let from = (start % FRAME) as usize;
            let n = buf.len().min(MAX_CHUNK_SIZE - from);
            let (out, rest) = buf.split_at_mut(n);
            if sequential && frame.is_multiple_of(self.interval) && !cache.contains(frame) {
                self.read_ahead(src, &mut cache, frame);
            }
            self.copy_frame(src, &mut cache, frame, from, out)?;
            buf = rest;
            start = end(start, n as u64, u64::MAX, "LZX range")?;
        }
        cache.previous_end = full.then_some(start);
        Ok(())
    }

    // 只在连续整条读取时并行预取，最多用半个缓存和 64 帧。
    // 按 reset 区间划分任务，预取失败的块留给正常按需读取报告错误。
    fn read_ahead(&self, src: &dyn RandomAccess, cache: &mut Cache, first: usize) {
        let count = (cache.capacity / 2)
            .min(64)
            .min(self.offsets.len() - 1 - first);
        let groups = count / self.interval;
        if groups < 4 {
            return;
        }
        let workers = thread::available_parallelism()
            .map_or(1, usize::from)
            .min(8)
            .min(groups);
        if workers <= 1 {
            return;
        }
        let count = groups * self.interval;
        let offsets = &self.offsets[first..=first + count];
        let at = offsets[0];
        // 表项已验证严格递增且每帧压缩长度 <= 64 KiB。
        let mut input = vec![0; (offsets[count] - at) as usize];
        if read(src, at, &mut input).is_err() {
            return;
        }
        let mut blocks = vec![Vec::new(); count];
        let batch = groups.div_ceil(workers) * self.interval;
        let input = &input;
        thread::scope(|scope| {
            for (j, output) in blocks.chunks_mut(batch).enumerate() {
                let start = j * batch;
                let _ = thread::Builder::new().spawn_scoped(scope, move || {
                    for (k, group) in output.chunks_mut(self.interval).enumerate() {
                        let mut decoder = Lzxd::new(self.window);
                        for (index, block) in group.iter_mut().enumerate() {
                            let i = start + k * self.interval + index;
                            let data =
                                &input[(offsets[i] - at) as usize..(offsets[i + 1] - at) as usize];
                            let Ok(frame) = decode(&mut decoder, data, offsets[i]) else {
                                break;
                            };
                            block.extend_from_slice(frame);
                        }
                    }
                });
            }
        });
        for (n, block) in (first..first + count).zip(blocks).rev() {
            if !block.is_empty() && !cache.contains(n) {
                cache.insert(n, block);
            }
        }
    }

    fn copy_frame(
        &self,
        src: &dyn RandomAccess,
        cache: &mut Cache,
        frame: usize,
        from: usize,
        out: &mut [u8],
    ) -> Result<()> {
        if let Some(pos) = cache.frames.iter().position(|(n, _)| *n == frame) {
            let item = cache
                .frames
                .remove(pos)
                .ok_or_else(|| corrupt("LZX cache", frame as u64))?;
            out.copy_from_slice(&item.1[from..from + out.len()]);
            cache.frames.push_front(item);
            return Ok(());
        }
        let reset = frame - frame % self.interval;
        let (first, mut decoder) = cache
            .decoder
            .take()
            .filter(|(next, _)| (reset..=frame).contains(next))
            .unwrap_or_else(|| (reset, Lzxd::new(self.window)));
        for i in first..=frame {
            let at = self.offsets[i];
            let len = (self.offsets[i + 1] - at) as usize;
            cache.input.resize(len, 0);
            read(src, at, &mut cache.input)?;
            // CHM 最后一帧也填充到 32 KiB；只返回条目请求的部分。
            let data = decode(&mut decoder, &cache.input, at)?;
            if i == frame {
                out.copy_from_slice(&data[from..from + out.len()]);
            }
            if cache.capacity > 0 && !cache.contains(i) {
                cache.insert(i, data.to_vec());
            }
        }
        if !(frame + 1).is_multiple_of(self.interval) {
            cache.decoder = Some((frame + 1, decoder));
        }
        Ok(())
    }
}

// 把外部解码器的异常限制在单帧。两个调用点在失败后都丢弃整个字典，
// 不会把部分更新的状态交给下一次读取，也不会污染缓存锁。
fn decode<'a>(decoder: &'a mut Lzxd, data: &[u8], at: u64) -> Result<&'a [u8]> {
    let bad = || corrupt("LZX frame", at);
    catch_unwind(AssertUnwindSafe(move || {
        let state = decoder;
        state.decompress_next(data, MAX_CHUNK_SIZE)
    }))
    .map_err(|_| bad())?
    .map_err(|_| bad())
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

fn control_data(src: &dyn RandomAccess, at: u64, length: u64) -> Result<(WindowSize, usize)> {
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
    let frames = (interval / (size / 2))
        .checked_mul(windows)
        .ok_or_else(bad)?;
    frames.checked_mul(MAX_CHUNK_SIZE as u32).ok_or_else(bad)?;
    Ok((window, frames as usize))
}
