//! 只链接到专用模拟器验收应用。Swift 充当授权窗口，独立调用现成的 Runtime。
use super::*;
use crate::book::Book;
use chimera_chm::{BytesSource, RandomAccess};
use std::sync::mpsc::Receiver;

const ANCHORS: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../fixtures/chm-built/chmcmd/anchors.chm"
));

// 只在准备和窗口清空时传递同一个 Arc。没有独立的书目或会话表。
static WINDOW: Mutex<Option<Arc<Sessions>>> = Mutex::new(None);

enum Reply {
    Mount(Receiver<ApiResult<ReaderId>>),
    Unmount(Receiver<ApiResult<ReaderUnload>>),
}
static REPLY: Mutex<Option<Reply>> = Mutex::new(None);

fn prepare(out: &mut [u8]) -> Option<i32> {
    let exe = std::env::current_exe().ok()?;
    let bundle = exe.parent()?;
    if bundle.file_name()? != "PortProbe.app" || exe.file_name()? != "PortProbe" {
        return None;
    }
    let dir = bundle.join("ReaderFixtures");
    let path = dir.join("anchors.chm");
    let metadata = path.symlink_metadata().ok()?;
    if !dir.symlink_metadata().ok()?.is_dir()
        || !metadata.is_file()
        || metadata.len() != ANCHORS.len() as u64
    {
        return None;
    }
    let mut bytes = vec![0; ANCHORS.len()];
    chimera_chm::FileSource::open(&path)
        .ok()?
        .read_at(0, &mut bytes)
        .ok()?;
    if bytes != ANCHORS {
        return None;
    }
    // 使用已核对的同一份字节，登记前后均不再按路径打开。
    let book = Arc::new(Book::from_source(path, metadata, Arc::new(BytesSource::new(bytes))).ok()?);
    let sessions = Arc::new(Sessions::default());
    let generation = sessions.generation().ok()?;
    let session = Session::new(book, false, |_| Platform::Ios.ancestors()).ok()?;
    sessions
        .registry
        .write()
        .ok()?
        .sessions
        .register(generation, None, &session)
        .ok()?;
    let n = abi::encode(
        serde_json::json!({"session":session.token,"book":session.book.id,"generation":generation}),
        out,
    )?;
    let mut window = WINDOW.lock().ok()?;
    if window.is_some() {
        return None;
    }
    *window = Some(sessions);
    Some(n)
}

fn await_reply(out: &mut [u8]) -> Option<i32> {
    let reply = REPLY.lock().ok()?.take()?;
    match reply {
        Reply::Mount(rx) => abi::encode(rx.recv_timeout(Duration::from_secs(12)).ok()?.ok()?, out),
        Reply::Unmount(rx) => match rx.recv_timeout(Duration::from_secs(3)).ok()? {
            Ok(result) => abi::encode(result, out),
            Err(ApiError::ContentUnavailable) => abi::encode("unavailable", out),
            Err(_) => None,
        },
    }
}

fn run(op: u32, bytes: &mut [u8], len: usize) -> Option<i32> {
    if !abi::is_main() {
        return match op {
            1 => prepare(bytes),
            7 => await_reply(bytes),
            8 => WINDOW.lock().ok()?.take()?.clear().map(|_| 0),
            _ => None,
        };
    }
    match op {
        2 => {
            return start(WINDOW.try_lock().ok()?.as_ref()?.clone())
                .ok()
                .map(|_| 0);
        }
        9 => {
            return match shutdown() {
                Ok(()) => Some(0),
                Err(ApiError::Busy) => Some(abi::PENDING),
                _ => None,
            };
        }
        _ => {}
    }
    with_host(|host| {
        let generation = host.sessions.generation()?;
        let input = &bytes[..len];
        match op {
            3 | 6 => {
                let mut pending = REPLY.try_lock().map_err(|_| ApiError::Busy)?;
                if pending.is_some() {
                    return Err(ApiError::Busy);
                }
                *pending = Some(if op == 3 {
                    Reply::Mount(host.mount(
                        generation,
                        serde_json::from_slice(input).map_err(|_| ApiError::InvalidInput)?,
                    )?)
                } else {
                    Reply::Unmount(host.unmount(
                        generation,
                        serde_json::from_slice(input).map_err(|_| ApiError::InvalidInput)?,
                    )?)
                });
                Ok(0)
            }
            4 => {
                let request = serde_json::from_slice(input).map_err(|_| ApiError::InvalidInput)?;
                abi::encode(host.update(generation, request)?, bytes).ok_or(UNAVAILABLE)
            }
            5 => {
                let request = serde_json::from_slice(input).map_err(|_| ApiError::InvalidInput)?;
                let mut batch = None;
                host.poll(generation, request, |events| {
                    batch = Some(events);
                    Ok(())
                })?;
                abi::encode(batch, bytes).ok_or(UNAVAILABLE)
            }
            _ => Err(ApiError::InvalidInput),
        }
    })
    .ok()
}

// SAFETY: 只有独立 PortProbe 的私有头文件声明该入口。参数只在本次调用中有效。
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
unsafe extern "C" fn chimera_reader_port_probe(
    op: u32,
    ptr: *mut u8,
    len: usize,
    capacity: usize,
) -> i32 {
    // SAFETY: 与 ReaderPort.h 的独占缓冲约定相同。
    unsafe { abi::buffer(ptr, len, capacity, 256 * 1024, |bytes| run(op, bytes, len)) }
}
