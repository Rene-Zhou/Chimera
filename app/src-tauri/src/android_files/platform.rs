//! Wry 主线程负责 Activity 与选择结果。文件线程只持有应用上下文适配器。

use super::*;
use jni::objects::{GlobalRef, JObject, JObjectArray, JString, JValue};
use jni::sys::{jboolean, jint};
use jni::{JNIEnv, JavaVM, NativeMethod};
use std::os::fd::FromRawFd;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Mutex, OnceLock, Weak};
use tauri::Manager;
use tauri::wry::prelude::{dispatch, find_class, jni};

pub(super) type Selection = GlobalRef;
type PickResult = ApiResult<Option<Selection>>;
type Bridge = (JavaVM, GlobalRef);

static HOST: OnceLock<Weak<mpsc::Sender<Task>>> = OnceLock::new();
static VIEWS: OnceLock<Arc<Views>> = OnceLock::new();
static BRIDGE: OnceLock<ApiResult<Bridge>> = OnceLock::new();
static REQUEST: Mutex<Option<(i64, mpsc::Sender<PickResult>)>> = Mutex::new(None);
static NEXT: AtomicI64 = AtomicI64::new(1);

// API 29 未公开 Os.fcntlInt。只允许查询、开启和清除 O_NONBLOCK，返回操作前的标志。
// 每次变更（包括还原）都重新读取，避免把先前的其他状态位写回。
#[allow(unsafe_code)]
extern "system" fn fd_flags(_: JNIEnv, _: JObject, fd: jint, operation: jint) -> jint {
    if fd < 0 {
        return -1;
    }
    // SAFETY: Kotlin 在 AssetFileDescriptor.use 内同步借用尚未关闭的描述符。
    // F_GETFL 无附加参数，不获取所有权，不保存 fd，也不改变文件游标。
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 {
        return -1;
    }
    let updated = match operation {
        0 => flags,
        1 => flags | libc::O_NONBLOCK,
        2 => flags & !libc::O_NONBLOCK,
        _ => return -1,
    };
    // SAFETY: 同一借用仍有效，F_SETFL 的可变参数为 c_int，仅改变非阻塞位。
    if updated != flags && unsafe { libc::fcntl(fd, libc::F_SETFL, updated) } < 0 {
        return -1;
    }
    flags
}

// SAFETY: 唯一的注册入口对应 @Keep BookFdNative.register() 实例方法。
// fdFlags(II)I 的签名和实例接收者与上方函数一致。未保存任何 JNI 引用。
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
extern "system" fn Java_io_github_rene_chimera_debug_BookFdNative_register(
    mut env: JNIEnv,
    this: JObject,
) -> jboolean {
    frame(&mut env, |env| {
        let class = env.get_object_class(this)?;
        env.register_native_methods(
            class,
            &[NativeMethod {
                name: "fdFlags".into(),
                sig: "(II)I".into(),
                fn_ptr: fd_flags as *const () as *mut _,
            }],
        )
    })
    .is_ok()
    .into()
}

pub(crate) fn host() -> ApiResult<Host> {
    HOST.get()
        .and_then(Weak::upgrade)
        .map(Host)
        .ok_or(ApiError::Io)
}

fn frame<T>(
    env: &mut JNIEnv,
    work: impl FnOnce(&mut JNIEnv) -> jni::errors::Result<T>,
) -> ApiResult<T> {
    env.with_local_frame(32, work).map_err(|_| {
        // 原生异常可能含有 URI。仅清除当前异常，不向日志或 WebView 传递原文。
        let _ = env.exception_clear();
        ApiError::Io
    })
}

pub(crate) fn bind(store: Arc<Store>, pending: Arc<crate::OpenRequests>) -> anyhow::Result<Host> {
    VIEWS
        .set(Views::new(pending))
        .map_err(|_| ApiError::Internal)?;
    let files = Host::start(store, Box::new(Android))?;
    HOST.set(Arc::downgrade(&files.0))
        .map_err(|_| ApiError::Internal)?;
    dispatch(|env, activity, _| {
        let result = frame(env, |env| {
            let class = find_class(
                env,
                activity,
                "io/github/rene/chimera/debug/AndroidFileHost".into(),
            )?;
            // 实例 native 方法，签名与下方 extern "system" 及 Kotlin 声明一致。
            env.register_native_methods(
                &class,
                &[
                    NativeMethod {
                        name: "picked".into(),
                        sig: "(JLio/github/rene/chimera/debug/BookSelection;)V".into(),
                        fn_ptr: picked as *const () as *mut _,
                    },
                    NativeMethod {
                        name: "viewed".into(),
                        sig: "(Lio/github/rene/chimera/debug/BookSelection;)V".into(),
                        fn_ptr: viewed as *const () as *mut _,
                    },
                    NativeMethod {
                        name: "closeViews".into(),
                        sig: "()V".into(),
                        fn_ptr: close_views as *const () as *mut _,
                    },
                ],
            )?;
            let bridge = env.new_object(
                class,
                "(Lio/github/rene/chimera/debug/MainActivity;)V",
                &[activity.into()],
            )?;
            Ok((env.get_java_vm()?, env.new_global_ref(bridge)?))
        });
        let _ = BRIDGE.set(result);
    });
    Ok(files)
}

fn finish(token: i64, result: PickResult) {
    if let Ok(mut pending) = REQUEST.lock()
        && pending.as_ref().is_some_and(|(id, _)| *id == token)
        && let Some((_, tx)) = pending.take()
    {
        let _ = tx.send(result);
    }
}

extern "system" fn picked(mut env: JNIEnv, _this: JObject, token: i64, selection: JObject) {
    let result = if selection.is_null() {
        Ok(None)
    } else {
        frame(&mut env, |env| env.new_global_ref(&selection)).map(Some)
    };
    finish(token, result);
}

extern "system" fn viewed(mut env: JNIEnv, _this: JObject, selection: JObject) {
    let Some(views) = VIEWS.get() else { return };
    let Some(request) = views.begin() else { return };
    match host().and_then(|files| {
        let selection = frame(&mut env, |env| env.new_global_ref(&selection))?;
        Ok((files, selection))
    }) {
        Ok((files, selection)) => {
            tauri::async_runtime::spawn_blocking(move || request.import(&files, selection));
        }
        Err(error) => request.reject(error),
    }
}

extern "system" fn close_views(_: JNIEnv, _this: JObject) {
    if let (Some(views), Ok(files)) = (VIEWS.get(), host()) {
        views.close(&files);
    }
}

pub(crate) fn pick(app: tauri::AppHandle) -> ApiResult<Option<PathBuf>> {
    let sessions = &app.state::<crate::AppState>().sessions;
    let generation = sessions.generation()?;
    let token = NEXT.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = mpsc::channel();
    {
        let mut pending = REQUEST.lock().map_err(|_| ApiError::Internal)?;
        if pending.is_some() {
            return Err(ApiError::Busy);
        }
        *pending = Some((token, tx));
    }
    dispatch(move |env, _, _| {
        let launched = BRIDGE
            .get()
            .and_then(|result| result.as_ref().ok())
            .ok_or(ApiError::Io)
            .and_then(|(_, bridge)| {
                frame(env, |env| {
                    env.call_method(bridge, "pick", "(J)Z", &[JValue::Long(token)])?
                        .z()
                })
            });
        match launched {
            Ok(true) => {}
            Ok(false) => finish(token, Err(ApiError::Busy)),
            Err(error) => finish(token, Err(error)),
        }
    });
    let selection = rx.recv_timeout(Duration::from_secs(600)).map_err(|_| {
        finish(token, Err(ApiError::Cancelled));
        ApiError::Cancelled
    })??;
    let Some(selection) = selection else {
        return Ok(None);
    };
    let files = host()?;
    if sessions.generation()? != generation {
        return Err(ApiError::Cancelled);
    }
    let path = files.stage(selection)?;
    if sessions.generation() != Ok(generation) {
        files.abandon(&path);
        return Err(ApiError::Cancelled);
    }
    Ok(Some(path))
}

struct Android;

impl Android {
    fn run<T>(
        &self,
        work: impl FnOnce(&mut JNIEnv, &GlobalRef) -> jni::errors::Result<T>,
    ) -> ApiResult<T> {
        let (vm, bridge) = BRIDGE.wait().as_ref().map_err(|error| *error)?;
        let mut env = vm
            .attach_current_thread_permanently()
            .map_err(|_| ApiError::Io)?;
        frame(&mut env, |env| work(env, bridge))
    }

    fn change(&self, method: &str, handle: &str) -> ApiResult<()> {
        self.run(|env, bridge| {
            let id = env.new_string(handle)?;
            env.call_method(bridge, method, "(Ljava/lang/String;)V", &[(&id).into()])?
                .v()
        })
    }
}

impl NativeFiles for Android {
    fn stage(&mut self, selection: Selection) -> ApiResult<String> {
        self.run(|env, bridge| {
            let id = JString::from(
                env.call_method(
                    bridge,
                    "stage",
                    "(Lio/github/rene/chimera/debug/BookSelection;)Ljava/lang/String;",
                    &[selection.as_obj().into()],
                )?
                .l()?,
            );
            Ok(env.get_string(&id)?.into())
        })
    }

    fn open(&mut self, handle: &str) -> ApiResult<File> {
        self.run(|env, bridge| {
            let id = env.new_string(handle)?;
            let fd = env
                .call_method(bridge, "open", "(Ljava/lang/String;)I", &[(&id).into()])?
                .i()?;
            if fd < 0 {
                return Err(jni::errors::Error::NullPtr("descriptor"));
            }
            // SAFETY: Kotlin 仅返回独占只读 ParcelFileDescriptor.detachFd() 的结果，
            // 失败由 Kotlin 关闭。成功立即且仅一次移交 File，所有错误分支与最后一个
            // RandomAccess 引用析构时均由 File 关闭，Java 不再拥有这个描述符。
            #[allow(unsafe_code)]
            Ok(unsafe { File::from_raw_fd(fd) })
        })
    }

    fn commit(&mut self, handle: &str) -> ApiResult<()> {
        self.change("commit", handle)
    }
    fn discard(&mut self, handle: &str) -> ApiResult<()> {
        self.change("discard", handle)
    }
    fn forget(&mut self, handle: &str) -> ApiResult<()> {
        self.change("forget", handle)
    }

    fn kept_handles(&mut self) -> ApiResult<Vec<String>> {
        self.run(|env, bridge| {
            let array = JObjectArray::from(
                env.call_method(bridge, "keptHandles", "()[Ljava/lang/String;", &[])?
                    .l()?,
            );
            (0..env.get_array_length(&array)?)
                .map(|i| {
                    env.with_local_frame(8, |env| {
                        let id = JString::from(env.get_object_array_element(&array, i)?);
                        Ok(env.get_string(&id)?.into())
                    })
                })
                .collect()
        })
    }
}

impl Drop for Android {
    fn drop(&mut self) {
        let _ = self.run(|env, bridge| env.call_method(bridge, "close", "()V", &[])?.v());
    }
}
