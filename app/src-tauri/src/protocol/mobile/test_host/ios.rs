//! 仅供独立 iOS 验收工程链接。Swift 主线程持有值类型身份，不能传文件路径、
//! 指针句柄或回调。打开、等待和退出在后台执行。唯一的视图拥有全部请求。

use super::{Binding, Fixture, Head, Opened, Page, Pending, Platform, TestHost, Ticket};
use serde::Deserialize;
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::task::Poll;
use std::time::Duration;

#[derive(Deserialize)]
enum Sample {
    ReaderCss,
    Anchors,
}

#[derive(Deserialize)]
#[serde(tag = "op", deny_unknown_fields)]
enum Command {
    Open {
        fixture: Sample,
    },
    Navigate {
        href: String,
    },
    Reload {
        next: u64,
    },
    Submit {
        method: String,
        uri: String,
        range: Option<String>,
    },
    Wait,
    Head,
    Read,
    Cancel,
    Release,
    Unmount,
    Shutdown,
}

// 与 CHM/Probe.h 对齐。编号只在该次加载内有效，不是内存地址。
#[repr(C)]
#[derive(Clone, Copy)]
struct Key {
    instance: u64,
    doc: u64,
    load: u64,
    number: u64,
}

struct Request {
    ticket: Ticket,
    // 只有后台 wait 持此锁。取消只需 ticket，移除请求会断开通知。
    pending: Arc<Mutex<Pending>>,
}

struct View {
    host: TestHost,
    opened: Opened,
    binding: Binding,
    requests: BTreeMap<u64, Request>,
    mounted: bool,
}

static VIEW: Mutex<Option<View>> = Mutex::new(None);
const FAILED: i32 = -1;
const PENDING: i32 = -2;

fn encode(value: serde_json::Value, out: &mut [u8]) -> Option<i32> {
    let data = serde_json::to_vec(&value).ok()?;
    out.get_mut(..data.len())?.copy_from_slice(&data);
    i32::try_from(data.len()).ok()
}

fn page_info(page: &Page) -> serde_json::Value {
    json!({
        "doc": page.binding.doc(), "load": page.binding.load(), "url": page.url,
        "path": page.path, "query": page.query, "fragment": page.fragment,
    })
}

fn headers(head: Head, out: &mut [u8]) -> Option<i32> {
    encode(json!({"status": head.status, "headers": head.headers}), out)
}

// 独立模拟器应用只从可执行文件旁的固定目录读取。TestHost 另核对每本书的全部字节。
fn open(fixture: Sample, out: &mut [u8]) -> Option<i32> {
    let exe = std::env::current_exe().ok()?;
    let bundle = exe.parent()?;
    if bundle.file_name()? != "CHMProbe.app" {
        return None;
    }
    let root = bundle.join("ReaderFixtures");
    if !root.symlink_metadata().ok()?.is_dir() {
        return None;
    }
    let host = TestHost::start(Platform::Ios, &root).ok()?;
    let mut prepare = || {
        let book = host
            .open(match fixture {
                Sample::ReaderCss => Fixture::ReaderCss,
                Sample::Anchors => Fixture::Anchors,
            })
            .ok()?;
        let mount = host.mount(&book).ok()?;
        let n = encode(
            json!({
                "instance": mount.page.binding.instance, "bind": mount.bind,
                "prefix": mount.prefix, "page": page_info(&mount.page),
                "toc": book.toc.iter().filter_map(|entry| entry.url.as_ref()).collect::<Vec<_>>(),
            }),
            out,
        )?;
        Some((book, mount.page.binding, n))
    };
    let prepared = prepare();
    if let Some((opened, binding, n)) = prepared
        && let Ok(mut slot) = VIEW.lock()
        && slot.is_none()
    {
        *slot = Some(View {
            host,
            opened,
            binding,
            requests: BTreeMap::new(),
            mounted: true,
        });
        return Some(n);
    }
    let _ = host.shutdown().join();
    None
}

fn call(key: Key, command: Command, out: &mut [u8]) -> Option<i32> {
    if let Command::Open { fixture } = command {
        return open(fixture, out);
    }
    let mut slot = VIEW.lock().ok()?;
    let view = slot.as_mut()?;
    let binding = view.binding;
    if (key.instance, key.doc, key.load) != (binding.instance, binding.doc(), binding.load()) {
        return None;
    }
    if matches!(command, Command::Shutdown) && !view.mounted {
        let old = slot.take()?;
        drop(slot);
        old.host.shutdown().join().ok()?;
        return Some(0);
    }
    if !view.mounted {
        return None;
    }
    let host = &view.host;
    let requests = &mut view.requests;
    match command {
        Command::Open { .. } | Command::Shutdown => return None,
        Command::Navigate { href } => {
            let page = host.navigate(binding, &href).ok()?;
            view.binding = page.binding;
            requests.clear();
            return encode(page_info(&page), out);
        }
        Command::Reload { next } => {
            view.binding = host.iframe_reload(binding, next).ok()?;
            requests.clear();
        }
        Command::Submit { method, uri, range } => {
            match host.submit(binding, key.number, &method, &uri, range.as_deref()) {
                Err(head) => return headers(head, out),
                Ok(pending) => {
                    requests.insert(
                        key.number,
                        Request {
                            ticket: pending.ticket,
                            pending: Arc::new(Mutex::new(pending)),
                        },
                    );
                }
            }
        }
        Command::Wait => {
            let pending = requests.get(&key.number)?.pending.clone();
            drop(slot);
            pending
                .try_lock()
                .ok()?
                .wait_ready(Duration::from_secs(4))
                .ok()?;
        }
        Command::Head => return headers(host.claim_head(requests.get(&key.number)?.ticket)?, out),
        Command::Read => {
            return match host.read_chunk(requests.get(&key.number)?.ticket, out)? {
                Poll::Pending => Some(PENDING),
                Poll::Ready(n) => i32::try_from(n).ok(),
            };
        }
        Command::Cancel | Command::Release => {
            if let Some(request) = requests.remove(&key.number) {
                if matches!(command, Command::Cancel) {
                    host.cancel(request.ticket);
                } else {
                    host.release(request.ticket);
                }
            }
        }
        Command::Unmount => {
            host.unmount(binding);
            host.close(&view.opened);
            requests.clear();
            view.mounted = false;
        }
    }
    Some(0)
}

// SAFETY: 唯一的 C 符号与验收工程的私有声明成对使用。Swift 在同步调用期间
// 独占一个已初始化的读写缓冲，前 len 字节是命令，返回值为覆写的字节数或负状态。
// 先反序列化为自有数据，不把指针或切片保留到下一次调用。panic 不跨越 ABI。
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
unsafe extern "C" fn chimera_ios_probe(
    key: Key,
    buffer: *mut u8,
    len: usize,
    capacity: usize,
) -> i32 {
    if buffer.is_null() || len == 0 || len > capacity || capacity > 64 * 1024 {
        return FAILED;
    }
    std::panic::catch_unwind(|| {
        // SAFETY: 见上方调用约定，容量有界且生命周期仅覆盖此调用。
        let bytes = unsafe { std::slice::from_raw_parts_mut(buffer, capacity) };
        let command = serde_json::from_slice(&bytes[..len]).ok()?;
        call(key, command, bytes)
    })
    .ok()
    .flatten()
    .unwrap_or(FAILED)
}
