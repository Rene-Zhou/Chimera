//! 与 ReaderPort.h 配对。输入输出只在同步调用内借用，不接受指针句柄或回调。
use super::*;

#[derive(Clone, Copy, Default, Eq, Ord, PartialEq, PartialOrd)]
#[repr(C)]
pub(super) struct Key {
    pub(super) generation: u64,
    pub(super) instance: u64,
    pub(super) document: u64,
    pub(super) load: u64,
    pub(super) number: u64,
}

impl From<Binding> for Key {
    fn from(b: Binding) -> Self {
        Self {
            generation: b.generation,
            instance: b.instance,
            document: b.document,
            load: b.load,
            number: 0,
        }
    }
}

impl Key {
    pub(super) fn binding(self) -> Binding {
        Binding {
            generation: self.generation,
            instance: self.instance,
            document: self.document,
            load: self.load,
        }
    }
}

#[allow(unsafe_code)]
unsafe extern "C" {
    fn pthread_main_np() -> i32;
    fn chimera_reader_deliver(key: Key, input: *const u8, len: usize) -> i32;
}

#[allow(unsafe_code)]
pub(super) fn is_main() -> bool {
    // SAFETY: Darwin 的无参数线程查询，不借用任何对象。
    unsafe { pthread_main_np() != 0 }
}

#[allow(unsafe_code)]
pub(super) fn deliver(key: Key, data: &[u8]) -> bool {
    // SAFETY: start / with_host 只允许主线程进入，Swift 同步解码，不保留指针。
    is_main() && unsafe { chimera_reader_deliver(key, data.as_ptr(), data.len()) == 1 }
}

pub(super) const PENDING: i32 = -2;

pub(super) fn encode(value: impl Serialize, out: &mut [u8]) -> Option<i32> {
    let bytes = serde_json::to_vec(&value).ok()?;
    out.get_mut(..bytes.len())?.copy_from_slice(&bytes);
    i32::try_from(bytes.len()).ok()
}

fn event(key: Key, op: u32, bytes: &mut [u8], len: usize) -> Option<i32> {
    let b = key.binding();
    match op {
        1 => return ios_boot(std::str::from_utf8(&bytes[..len]).ok()?).then_some(0),
        12 => return join().ok().map(|_| 0),
        #[cfg(chimera_mobile_reader)]
        14 => return flow::install(key.generation).ok().map(|_| 0),
        #[cfg(chimera_mobile_reader)]
        15 => return flow::retire(key.generation).ok().map(|_| 0),
        20..=25 => return resources::call(key, op, bytes, len),
        _ => {}
    }
    let text = std::str::from_utf8(&bytes[..len]).ok()?;
    with_host(|host| {
        #[cfg(chimera_mobile_reader)]
        if b.instance == 0 && b.document == 1 && b.load == 1 {
            match op {
                2 => host.checked(b, Some(text))?,
                6 => host.checked(b, None)?,
                7 => {
                    host.native_port().retire(b);
                    // Swift 已完成移除。即使预检不通过也要让它释放原 key。
                    let _ = host.checked_removal(b);
                }
                _ => return Err(UNAVAILABLE),
            }
            return Ok(0);
        }
        match op {
            2 => host.receive(b, text),
            3 => host.native_port().observed(b, text)?,
            4 => host.navigating(b, text),
            5 => host.layout_ready(b, key.number.try_into().map_err(|_| UNAVAILABLE)?),
            6 => host.lost(b),
            7 => {
                host.destroyed(b);
                if host.active.is_none() {
                    host.native_port().retire(b);
                }
            }
            8 => host.removal_ready(b),
            9 => host.tick(),
            10 => host.focus(key.generation, key.number != 0)?,
            11 => host.save(key.generation, Duration::from_millis(key.number.min(1000)))?,
            13 => host.back(key.generation, Duration::from_millis(key.number.min(1000)))?,
            16 if len == 0 && key.instance == 0 && key.document == 0 && key.load == 0 => {
                host.trim_memory(key.generation)?;
            }
            _ => return Err(UNAVAILABLE),
        }
        Ok(0)
    })
    .ok()
}

// SAFETY: 所有调用方在返回前独占已初始化的 capacity 字节，len 不超过该长度。
// Swift 侧先验 4 Mi UTF-16 码元，原文最多占 12 MiB。其余请求另设较小上限。
#[allow(unsafe_code)]
pub(super) unsafe fn buffer(
    ptr: *mut u8,
    len: usize,
    capacity: usize,
    limit: usize,
    run: impl FnOnce(&mut [u8]) -> Option<i32> + std::panic::UnwindSafe,
) -> i32 {
    if ptr.is_null() || len > capacity || capacity == 0 || capacity > limit {
        return -1;
    }
    std::panic::catch_unwind(|| {
        // SAFETY: 见上方私有 ABI 约定，不保存切片。
        run(unsafe { std::slice::from_raw_parts_mut(ptr, capacity) })
    })
    .ok()
    .flatten()
    .unwrap_or(-1)
}

#[allow(unsafe_code)]
#[unsafe(no_mangle)]
unsafe extern "C" fn chimera_reader_event(
    key: Key,
    op: u32,
    ptr: *mut u8,
    len: usize,
    capacity: usize,
) -> i32 {
    let limit = if op == 2 { 12 * 1024 * 1024 } else { 64 * 1024 };
    // SAFETY: 与 ReaderPort.h 的独占缓冲约定一致。
    unsafe {
        buffer(ptr, len, capacity, limit, |bytes| {
            event(key, op, bytes, len)
        })
    }
}
