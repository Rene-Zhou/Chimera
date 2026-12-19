//! Android 主线程的唯一入口。JNI 只在安装窗口时登记，不暴露指针或任意执行接口。
//! 所有会改变 Runtime 的回调在 deliver 返回后执行，后台只能访问资源票据。
use super::*;
use jni::objects::{GlobalRef, JLongArray, JObject, JString, JValue};
use jni::sys::{jboolean, jint, jlong, jstring};
use jni::{JNIEnv, JavaVM, NativeMethod};
use std::cell::RefCell;
use std::sync::Mutex;
use tauri::wry::prelude::jni;

macro_rules! method {
    ($name:ident, $sig:literal) => {
        NativeMethod {
            name: stringify!($name).into(),
            sig: $sig.into(),
            fn_ptr: $name as *const () as *mut _,
        }
    };
}

#[cfg(all(feature = "mobile-reader-test-host", debug_assertions))]
mod fixture;
#[cfg(chimera_mobile_reader)]
mod flow;
mod transfer;
#[cfg(chimera_mobile_reader)]
pub(crate) use flow::connect;

type Host = Runtime<Native<AndroidPort>>;
thread_local! {
    static WINDOW: RefCell<Option<Host>> = const { RefCell::new(None) };
}

// Kotlin 只持有私有数值副本。窗口重建即使从相同的 generation 开始也不复用 owner。
#[derive(Clone, Copy, PartialEq, Eq)]
struct Key {
    owner: jlong,
    binding: Binding,
}

impl Key {
    fn values(self) -> [jlong; 5] {
        let b = self.binding;
        [
            self.owner,
            b.generation as _,
            b.instance as _,
            b.document as _,
            b.load as _,
        ]
    }

    fn from_java(env: &JNIEnv, key: &JLongArray) -> Option<Self> {
        let mut fields = [0; 5];
        if env.get_array_length(key).ok()? != 5 {
            return None;
        }
        env.get_long_array_region(key, 0, &mut fields).ok()?;
        let [owner, generation, instance, document, load] = fields;
        Some(Self {
            owner,
            binding: Binding {
                generation: generation as _,
                instance: instance as _,
                document: document as _,
                load: load as _,
            },
        })
    }
}

fn text(env: &mut JNIEnv, value: &JString, limit: usize) -> Option<String> {
    let n = env
        .call_method(value, "length", "()I", &[])
        .ok()?
        .i()
        .ok()?;
    if usize::try_from(n).ok()? > limit {
        return None;
    }
    Some(env.get_string(value).ok()?.into())
}

fn on_ui<T>(owner: jlong, f: impl FnOnce(&mut Host, u64) -> Option<T>) -> Option<T> {
    WINDOW.with(|slot| {
        let mut slot = slot.try_borrow_mut().ok()?;
        let host = slot.as_mut().filter(|h| h.adapter.port.owner == owner)?;
        f(host, host.adapter.port.generation)
    })
}

struct AndroidPort {
    vm: JavaVM,
    window: GlobalRef,
    owner: jlong,
    generation: u64,
    observed: Option<(Binding, String)>,
}

impl AndroidPort {
    fn install(
        env: &mut JNIEnv,
        window: &JObject,
        owner: jlong,
        sessions: Arc<Sessions>,
    ) -> Option<()> {
        let methods = [
            method!(callback, "([JIILjava/lang/String;)V"),
            method!(clock, "(J)V"),
            method!(focus, "(JZ)V"),
            method!(back, "(J)V"),
            method!(save, "(J)V"),
            method!(trim_memory, "(J)V"),
            #[cfg(chimera_mobile_reader)]
            method!(activity_destroyed, "(J)V"),
        ];
        let class = env.get_object_class(window).ok()?;
        env.register_native_methods(&class, &methods).ok()?;
        env.register_native_methods(&class, &transfer::methods())
            .ok()?;
        let port = Self {
            vm: env.get_java_vm().ok()?,
            window: env.new_global_ref(window).ok()?,
            owner,
            generation: sessions.generation().ok()?,
            observed: None,
        };
        WINDOW.with(|slot| {
            let mut slot = slot.try_borrow_mut().ok()?;
            if slot.is_some() {
                return None;
            }
            *slot = Some(Host::start(sessions, Platform::Android, Native::new(port)).ok()?);
            Some(())
        })
    }

    // 当前线程已由 Android 附加。每次重新借用 JNIEnv，不跨线程、不跨 JNI 调用缓存。
    fn call(&self, method: &str, binding: Option<Binding>, value: &str) -> bool {
        let Ok(mut env) = self.vm.get_env() else {
            return false;
        };
        let mut invoke = || -> jni::errors::Result<bool> {
            let owner = [self.owner, self.generation as jlong];
            let identity = binding.map(|binding| {
                Key {
                    owner: self.owner,
                    binding,
                }
                .values()
            });
            let fields = identity.as_ref().map_or(owner.as_slice(), |v| v.as_slice());
            let key = env.new_long_array(fields.len() as jint)?;
            env.set_long_array_region(&key, 0, fields)?;
            let value = env.new_string(value)?;
            env.call_method(
                &self.window,
                method,
                "([JLjava/lang/String;)Z",
                &[JValue::Object(&key), JValue::Object(&value)],
            )?
            .z()
        };
        invoke().unwrap_or_else(|_| {
            let _ = env.exception_clear();
            false
        })
    }
}

impl Port for AndroidPort {
    fn deliver(&mut self, binding: Binding, control: Control<'_>) -> ApiResult<()> {
        let key = Key {
            owner: self.owner,
            binding,
        };
        let serialized = serde_json::to_string(&control).map_err(|_| UNAVAILABLE)?;
        if !self.call("deliver", Some(binding), &serialized) {
            return Err(UNAVAILABLE);
        }
        match control {
            Control::Init { source, .. } | Control::Rebind { source } => {
                self.observed = None;
                transfer::replace(Some((key, source)));
            }
            Control::Destroy => {
                self.observed = None;
                transfer::replace(None);
            }
            _ => {}
        }
        Ok(())
    }

    fn document_url(&self, binding: Binding) -> Option<&str> {
        self.observed
            .as_ref()
            .filter(|(b, _)| *b == binding)
            .map(|(_, url)| url.as_str())
    }

    fn system(&mut self, generation: u64, result: System) {
        if generation != self.generation {
            return;
        }
        self.call(
            "system",
            None,
            match result {
                System::DefaultBack => "defaultBack",
                System::Handled => "handled",
                System::Disconnected => "disconnected",
                System::Saved(true) => "saved",
                System::Saved(false) => "unsaved",
            },
        );
    }
}

// 绑定始终来自发起该次操作的对象。原文（含 doc、load、seq）交给共用解码器。
extern "system" fn callback(
    mut env: JNIEnv,
    _: JObject,
    key: JLongArray,
    kind: jint,
    seq: jint,
    value: JString,
) {
    let Some(Key { owner, binding }) = Key::from_java(&env, &key) else {
        return;
    };
    on_ui(owner, |host, _| {
        #[cfg(chimera_mobile_reader)]
        if binding.instance == 0 {
            return match kind {
                1 => host
                    .checked(binding, text(&mut env, &value, 65536).as_deref())
                    .ok(),
                3 => host.checked_removal(binding).ok(),
                _ => host.checked(binding, None).ok(),
            };
        }
        match kind {
            1 => match text(&mut env, &value, 65_536) {
                Some(raw) => host.receive(binding, &raw),
                None => host.lost(binding),
            },
            2 if seq > 0 => host.layout_ready(binding, seq as u32),
            3 => host.destroyed(binding),
            4 | 5 => {
                if !host.active.as_ref().is_some_and(|v| v.binding == binding) {
                    return None;
                }
                match text(&mut env, &value, crate::MAX_LINK + 256) {
                    Some(url) if kind == 4 => host.navigating(binding, &url),
                    Some(url) if host.native_port().observed.is_none() => {
                        host.native_port().observed = Some((binding, url));
                    }
                    _ => host.lost(binding),
                }
            }
            6 => host.removal_ready(binding),
            _ => host.lost(binding),
        }
        Some(())
    });
}

extern "system" fn clock(_: JNIEnv, _: JObject, owner: jlong) {
    #[cfg(chimera_mobile_reader)]
    flow::retire(owner);
    on_ui(owner, |h, _| {
        h.tick();
        Some(())
    });
}

#[cfg(chimera_mobile_reader)]
extern "system" fn activity_destroyed(_: JNIEnv, _: JObject, owner: jlong) {
    flow::activity_destroyed(owner);
}

extern "system" fn focus(_: JNIEnv, _: JObject, owner: jlong, focused: jboolean) {
    on_ui(owner, |h, generation| {
        h.focus(generation, focused != 0).ok()
    });
}

extern "system" fn back(_: JNIEnv, _: JObject, owner: jlong) {
    on_ui(owner, |h, generation| h.back(generation, SECOND).ok());
}

extern "system" fn save(_: JNIEnv, _: JObject, owner: jlong) {
    on_ui(owner, |h, generation| h.save(generation, SECOND).ok());
}

extern "system" fn trim_memory(_: JNIEnv, _: JObject, owner: jlong) {
    on_ui(owner, |host, generation| host.trim_memory(generation).ok());
}
