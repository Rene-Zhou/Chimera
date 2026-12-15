//! 仅双 feature 调试包。测试入口模拟受信任的主窗口，全部读写走同一个 Runtime。
//! 不接收文件名。后台准备固定公开样本、等待一次性结果、回收旧工作线程。
use super::*;
use crate::book::Book;
use chimera_chm::BytesSource;
use chimera_locator::BookId;
use serde_json::json;
use std::io::Write;
use std::path::PathBuf;
use std::thread::JoinHandle;

const SAMPLE: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../fixtures/chm-built/chmcmd/anchors.chm"
));

enum Reply {
    Mounted(mpsc::Receiver<ApiResult<ReaderId>>),
    Unmounted(mpsc::Receiver<ApiResult<ReaderUnload>>),
    Stopped(Arc<Sessions>, JoinHandle<()>),
}

static PREPARED: Mutex<Option<(jlong, Arc<Session>)>> = Mutex::new(None);
static RESULT: Mutex<Option<(jlong, Reply)>> = Mutex::new(None);

fn debug_app(env: &mut JNIEnv, app: &JObject) -> Option<()> {
    let name = env
        .call_method(app, "getPackageName", "()Ljava/lang/String;", &[])
        .ok()?
        .l()
        .ok()?;
    if text(env, &name.into(), 128)? != "io.github.rene.chimera.debug.readerport" {
        return None;
    }
    let info = env
        .call_method(
            app,
            "getApplicationInfo",
            "()Landroid/content/pm/ApplicationInfo;",
            &[],
        )
        .ok()?
        .l()
        .ok()?;
    let flags = env.get_field(info, "flags", "I").ok()?.i().ok()?;
    (flags & 2 != 0).then_some(()) // ApplicationInfo.FLAG_DEBUGGABLE
}

fn is_main(env: &mut JNIEnv) -> Option<bool> {
    let looper = env
        .call_static_method(
            "android/os/Looper",
            "getMainLooper",
            "()Landroid/os/Looper;",
            &[],
        )
        .ok()?
        .l()
        .ok()?;
    env.call_method(looper, "isCurrentThread", "()Z", &[])
        .ok()?
        .z()
        .ok()
}

fn string(env: &JNIEnv, value: impl Serialize) -> Option<jstring> {
    Some(
        env.new_string(serde_json::to_string(&value).ok()?)
            .ok()?
            .into_raw(),
    )
}

extern "system" fn prepare(mut env: JNIEnv, _: JObject, app: JObject, owner: jlong) -> jboolean {
    let open = || {
        debug_app(&mut env, &app)?;
        if is_main(&mut env)? || owner <= 0 {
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
        let path = PathBuf::from(text(&mut env, &path.into(), 4096)?)
            .join(format!("anchors-{}.chm", random_token().ok()?));
        // Book 需要真实文件元数据。创建后立即解除目录项，读取源固定为同一份嵌入字节。
        let mut file = std::fs::File::create_new(&path).ok()?;
        std::fs::remove_file(&path).ok()?;
        file.write_all(SAMPLE).ok()?;
        let book = Book::from_source(
            path,
            file.metadata().ok()?,
            Arc::new(BytesSource::new(SAMPLE)),
        )
        .ok()?;
        if book.id != BookId::from_content(SAMPLE) {
            return None;
        }
        let session = Session::new(Arc::new(book), true, |_| Platform::Android.ancestors()).ok()?;
        *PREPARED.lock().ok()? = Some((owner, session));
        Some(())
    };
    open().is_some().into()
}

extern "system" fn start(mut env: JNIEnv, _: JObject, owner: jlong, port: JObject) -> jstring {
    let mut install = || {
        if !is_main(&mut env)? {
            return None;
        }
        let (_, session) = PREPARED.lock().ok()?.take_if(|(id, _)| *id == owner)?;
        let sessions = Arc::new(Sessions::new(true));
        let generation = sessions.generation().ok()?;
        if !matches!(
            sessions.open(session.book.clone(), generation, None),
            Err(ApiError::ContentUnavailable)
        ) || sessions.allows_navigation(&session.base)
        {
            return None;
        }
        sessions
            .registry
            .write()
            .ok()?
            .sessions
            .register(generation, None, &session)
            .ok()?;
        let result = string(
            &env,
            json!({"session":session.token, "book":session.book.id}),
        )?;
        AndroidPort::install(&mut env, &port, owner, sessions)?;
        Some(result)
    };
    install().unwrap_or_default()
}

// 仅用于专用包内的主窗口替身。轮询闭包只移交所有权，不在注册表锁内做 JNI 调用。
extern "system" fn request(
    mut env: JNIEnv,
    _: JObject,
    owner: jlong,
    kind: jint,
    input: JString,
) -> jstring {
    on_ui(owner, |host, generation| {
        let raw = text(&mut env, &input, 32 * 1024)?;
        match kind {
            1 | 2 => {
                let mut slot = RESULT.try_lock().ok()?;
                if slot.is_some() {
                    return None;
                }
                let result = if kind == 1 {
                    Reply::Mounted(
                        host.mount(generation, serde_json::from_str(&raw).ok()?)
                            .ok()?,
                    )
                } else {
                    Reply::Unmounted(
                        host.unmount(generation, serde_json::from_str(&raw).ok()?)
                            .ok()?,
                    )
                };
                *slot = Some((owner, result));
                string(&env, true)
            }
            3 => string(
                &env,
                host.update(generation, serde_json::from_str(&raw).ok()?)
                    .ok()?,
            ),
            4 => {
                let mut events = None;
                host.poll(generation, serde_json::from_str(&raw).ok()?, |batch| {
                    events = Some(batch);
                    Ok(())
                })
                .ok()?;
                string(&env, events?)
            }
            _ => None,
        }
    })
    .unwrap_or_default()
}

extern "system" fn stop(_: JNIEnv, _: JObject, owner: jlong) -> jboolean {
    WINDOW
        .with(|slot| {
            let mut slot = slot.try_borrow_mut().ok()?;
            let host = slot.as_mut().filter(|h| h.adapter.port.owner == owner)?;
            if let Some(view) = &host.active {
                let binding = view.binding;
                host.lost(binding);
                return None;
            }
            let mut reply = RESULT.try_lock().ok()?;
            if reply.is_some() {
                return None;
            }
            let host = slot.take()?;
            *reply = Some((
                owner,
                Reply::Stopped(host.sessions.clone(), host.shutdown()),
            ));
            Some(())
        })
        .is_some()
        .into()
}

extern "system" fn await_result(mut env: JNIEnv, _: JObject, owner: jlong) -> jstring {
    let mut wait = || {
        if is_main(&mut env)? {
            return None;
        }
        let (_, result) = RESULT.lock().ok()?.take_if(|(id, _)| *id == owner)?;
        let limit = Duration::from_secs(12);
        match result {
            Reply::Mounted(rx) => string(&env, rx.recv_timeout(limit).ok()?.ok()?),
            Reply::Unmounted(rx) => string(&env, rx.recv_timeout(limit).ok()?.ok()?),
            Reply::Stopped(sessions, worker) => {
                let cleared = sessions.clear();
                worker.join().ok()?;
                cleared?;
                string(&env, true)
            }
        }
    };
    wait().unwrap_or_default()
}

// SAFETY: 专用 debug Application 先核对自身身份，签名对应 RuntimeFixture 的实例方法。
// 其余 JNI 地址只在库已加载时登记，不导出裸指针。
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
extern "system" fn Java_io_github_rene_chimera_debug_readerport_RuntimeFixture_register(
    mut env: JNIEnv,
    this: JObject,
    app: JObject,
) -> jboolean {
    if debug_app(&mut env, &app).is_none() {
        return 0;
    }
    let methods = [
        method!(prepare, "(Landroid/app/Application;J)Z"),
        method!(start, "(JLjava/lang/Object;)Ljava/lang/String;"),
        method!(request, "(JILjava/lang/String;)Ljava/lang/String;"),
        method!(stop, "(J)Z"),
        method!(await_result, "(J)Ljava/lang/String;"),
    ];
    env.get_object_class(this)
        .and_then(|class| env.register_native_methods(class, &methods))
        .is_ok()
        .into()
}
