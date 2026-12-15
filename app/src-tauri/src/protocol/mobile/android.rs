//! Android 专用验收包的私有 JNI。只借用本次 JNI 调用的局部引用，返回的字符串和
//! byte[] 归 JVM 所有。Rust 持有唯一的视图、会话和请求，不导出指针或文件接口。
//! Kotlin 按视图串行登记、交付与撤销。后台等通知只借接收端，不能阻塞换页或取消。

use super::test_host::{Binding, Fixture, Head, Opened, Pending, Platform, TestHost, Ticket};
use super::{MAX_CHUNK, MAX_LINK, MAX_METHOD, MAX_RANGE};
use jni::objects::{JObject, JString};
use jni::sys::{jboolean, jbyteArray, jint, jlong, jstring};
use jni::{JNIEnv, NativeMethod};
use serde_json::json;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::task::Poll;
use std::time::Duration;
use tauri::wry::prelude::jni;

struct Request {
    ticket: Ticket,
    ready: Mutex<Pending>,
}

struct View {
    owner: jlong,
    host: TestHost,
    book: Opened,
    binding: Binding,
    requests: HashMap<jlong, Arc<Request>>,
}

static VIEW: Mutex<Option<View>> = Mutex::new(None);

fn with_view<T>(owner: jlong, work: impl FnOnce(&mut View) -> Option<T>) -> Option<T> {
    let mut active = VIEW.lock().ok()?;
    work(active.as_mut().filter(|v| v.owner == owner)?)
}

fn string(env: &mut JNIEnv, value: &JString, max: usize) -> Option<String> {
    let len = env
        .call_method(value, "length", "()I", &[])
        .ok()?
        .i()
        .ok()?;
    if usize::try_from(len).ok()? > max {
        return None;
    }
    let text: String = env.get_string(value).ok()?.into();
    (text.len() <= max).then_some(text)
}

fn reply(env: &JNIEnv, value: impl ToString) -> Option<jstring> {
    Some(env.new_string(value.to_string()).ok()?.into_raw())
}

fn head(env: &JNIEnv, response: Head) -> Option<jstring> {
    reply(
        env,
        json!({"status": response.status, "headers": response.headers}),
    )
}

// 只由验收 Application 提供自身上下文。固定子目录由应用在工作线程原样复制，
// TestHost 在解析前与内嵌样本逐字节比对。此处不接受 Kotlin 传入的路径。
fn root(env: &mut JNIEnv, app: &JObject) -> Option<PathBuf> {
    let package = env
        .call_method(app, "getPackageName", "()Ljava/lang/String;", &[])
        .ok()?
        .l()
        .ok()?;
    if string(env, &package.into(), 128)? != "io.github.rene.chimera.debug.readerchm" {
        return None;
    }
    let dir = env
        .call_method(app, "getNoBackupFilesDir", "()Ljava/io/File;", &[])
        .ok()?
        .l()
        .ok()?;
    let path = env
        .call_method(dir, "getAbsolutePath", "()Ljava/lang/String;", &[])
        .ok()?
        .l()
        .ok()?;
    Some(PathBuf::from(string(env, &path.into(), 4096)?).join("reader-chm"))
}

extern "system" fn open(
    mut env: JNIEnv,
    _: JObject,
    app: JObject,
    owner: jlong,
    sample: jint,
) -> jstring {
    let mut start = || -> Option<jstring> {
        let fixture = match sample {
            1 => Fixture::ReaderCss,
            2 => Fixture::Anchors,
            _ => return None,
        };
        let host = TestHost::start(Platform::Android, &root(&mut env, &app)?).ok()?;
        let mount = || {
            let book = host.open(fixture).ok()?;
            let mounted = host.mount(&book).ok()?;
            let result = reply(
                &env,
                json!({
                    "prefix": mounted.prefix, "bind": mounted.bind, "url": mounted.page.url,
                    "book": book.book_id,
                }),
            )?;
            Some((book, mounted.page.binding, result))
        };
        if let Some((book, binding, result)) = mount()
            && let Ok(mut view) = VIEW.lock()
            && view.is_none()
        {
            *view = Some(View {
                owner,
                host,
                book,
                binding,
                requests: HashMap::new(),
            });
            return Some(result);
        }
        let _ = host.shutdown().join();
        None
    };
    let result = start();
    if result.is_none() {
        let _ = env.exception_clear();
    }
    result.unwrap_or_default()
}

// 仅宿主主动导航传入本次前缀内的 URL。同一 iframe 重载只传递下一次 load。
extern "system" fn advance(
    mut env: JNIEnv,
    _: JObject,
    owner: jlong,
    href: JString,
    load: jint,
) -> jstring {
    with_view(owner, |v| {
        let (binding, url) = if href.is_null() {
            (
                v.host
                    .iframe_reload(v.binding, load.try_into().ok()?)
                    .ok()?,
                None,
            )
        } else {
            let url = string(&mut env, &href, MAX_LINK + 256)?;
            let page = v.host.navigate(v.binding, &url).ok()?;
            (page.binding, Some(page.url))
        };
        v.binding = binding;
        v.requests.clear();
        reply(
            &env,
            json!({"doc": binding.doc(), "load": binding.load(), "url": url}),
        )
    })
    .unwrap_or_default()
}

extern "system" fn submit(
    mut env: JNIEnv,
    _: JObject,
    owner: jlong,
    number: jlong,
    method: JString,
    uri: JString,
    range: JString,
) -> jstring {
    with_view(owner, |v| {
        let method = string(&mut env, &method, MAX_METHOD)?;
        let uri = string(&mut env, &uri, MAX_LINK + 256)?;
        let range = if range.is_null() {
            None
        } else {
            Some(string(&mut env, &range, MAX_RANGE)?)
        };
        match v.host.submit(
            v.binding,
            number.try_into().ok()?,
            &method,
            &uri,
            range.as_deref(),
        ) {
            Ok(pending) => {
                let request = Request {
                    ticket: pending.ticket,
                    ready: Mutex::new(pending),
                };
                v.requests.insert(number, Arc::new(request));
                reply(&env, "pending")
            }
            Err(response) => head(&env, response),
        }
    })
    .unwrap_or_default()
}

fn wait(owner: jlong, number: jlong) -> Option<()> {
    let request = with_view(owner, |v| v.requests.get(&number).cloned())?;
    request
        .ready
        .try_lock()
        .ok()?
        .wait_ready(Duration::from_millis(2500))
        .ok()
}

extern "system" fn claim(env: JNIEnv, _: JObject, owner: jlong, number: jlong) -> jstring {
    wait(owner, number)
        .and_then(|()| {
            with_view(owner, |v| {
                let ticket = v.requests.get(&number)?.ticket;
                head(&env, v.host.claim_head(ticket)?)
            })
        })
        .unwrap_or_default()
}

// 只按 InputStream 的本次需求读一块。空数组是 EOF，null 是中断或超时。
extern "system" fn read(
    env: JNIEnv,
    _: JObject,
    owner: jlong,
    number: jlong,
    length: jint,
) -> jbyteArray {
    let pull = || -> Option<jbyteArray> {
        let mut bytes = vec![0; usize::try_from(length).ok()?.min(MAX_CHUNK)];
        let mut poll = || {
            with_view(owner, |v| {
                let ticket = v.requests.get(&number)?.ticket;
                v.host.read_chunk(ticket, &mut bytes)
            })
        };
        let n = match poll()? {
            Poll::Ready(n) => n,
            Poll::Pending => {
                wait(owner, number)?;
                let Poll::Ready(n) = poll()? else { return None };
                n
            }
        };
        Some(env.byte_array_from_slice(bytes.get(..n)?).ok()?.into_raw())
    };
    pull().unwrap_or_default()
}

extern "system" fn finish(_: JNIEnv, _: JObject, owner: jlong, number: jlong, cancel: jboolean) {
    with_view(owner, |v| {
        let ticket = v.requests.remove(&number)?.ticket;
        if cancel != 0 {
            v.host.cancel(ticket)
        } else {
            v.host.release(ticket)
        }
        Some(())
    });
}

extern "system" fn shutdown(_: JNIEnv, _: JObject, owner: jlong) {
    let view = VIEW
        .lock()
        .ok()
        .and_then(|mut v| v.take_if(|v| v.owner == owner));
    if let Some(view) = view {
        view.host.unmount(view.binding);
        view.host.close(&view.book);
        let _ = view.host.shutdown().join();
    }
}

// SAFETY: 唯一导出的名称对应 ChmNative.register() 实例方法。其余签名逐一与
// Kotlin external 声明匹配；函数地址在进程加载库期间有效，不持有任何 Java 引用。
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
extern "system" fn Java_io_github_rene_chimera_debug_reader_ChmNative_register(
    mut env: JNIEnv,
    this: JObject,
) -> jboolean {
    macro_rules! method {
        ($name:ident, $sig:literal) => {
            NativeMethod {
                name: stringify!($name).into(),
                sig: $sig.into(),
                fn_ptr: $name as *const () as *mut _,
            }
        };
    }
    let methods = [
        method!(open, "(Landroid/app/Application;JI)Ljava/lang/String;"),
        method!(advance, "(JLjava/lang/String;I)Ljava/lang/String;"),
        method!(
            submit,
            "(JJLjava/lang/String;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;"
        ),
        method!(claim, "(JJ)Ljava/lang/String;"),
        method!(read, "(JJI)[B"),
        method!(finish, "(JJZ)V"),
        method!(shutdown, "(J)V"),
    ];
    env.get_object_class(this)
        .and_then(|class| env.register_native_methods(class, &methods))
        .is_ok()
        .into()
}
