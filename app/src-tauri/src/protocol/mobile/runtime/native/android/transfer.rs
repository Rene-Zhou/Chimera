//! 每个请求只持原 Source 和票据。等待不占登记锁，摘除后唤醒等候方，再释放流。
use super::*;
use crate::protocol::empty;
use crate::protocol::mobile::{MAX_CHUNK, MAX_METHOD, MAX_RANGE};
use jni::sys::jbyteArray;
use serde_json::json;
use std::collections::{BTreeMap, HashMap};
use std::task::Poll;

pub(super) fn methods() -> [NativeMethod; 4] {
    [
        method!(
            submit,
            "([JJLjava/lang/String;Ljava/lang/String;Ljava/lang/String;)I"
        ),
        method!(claim, "([JJ)Ljava/lang/String;"),
        method!(read, "([JJI)[B"),
        method!(finish, "([JJZ)V"),
    ]
}

struct Task {
    ready: Mutex<Pending>,
    stream: Stream,
}

struct Transfers {
    key: Key,
    source: Source,
    live: HashMap<jlong, Arc<Task>>,
}

static CURRENT: Mutex<Option<Transfers>> = Mutex::new(None);

pub(super) fn replace(next: Option<(Key, Source)>) {
    let old = {
        let mut slot = CURRENT.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::replace(
            &mut *slot,
            next.map(|(key, source)| Transfers {
                key,
                source,
                live: HashMap::new(),
            }),
        )
    };
    if let Some(old) = old {
        for task in old.live.into_values() {
            task.stream.cancel();
        }
    }
}

fn active<T>(key: Key, f: impl FnOnce(&mut Transfers) -> Option<T>) -> Option<T> {
    let mut slot = CURRENT.lock().ok()?;
    f(slot.as_mut().filter(|t| t.key == key)?)
}

fn task(key: Key, number: jlong) -> Option<Arc<Task>> {
    active(key, |t| t.live.get(&number).cloned())
}

impl Task {
    fn wait(&self) -> Result<(), mpsc::RecvTimeoutError> {
        if WINDOW.with(|slot| slot.try_borrow().map_or(true, |s| s.is_some())) {
            return Err(mpsc::RecvTimeoutError::Disconnected);
        }
        self.ready
            .try_lock()
            .map_err(|_| mpsc::RecvTimeoutError::Disconnected)?
            .wait_ready(Duration::from_secs(3))
    }
}

extern "system" fn submit(
    mut env: JNIEnv,
    _: JObject,
    key: JLongArray,
    number: jlong,
    method: JString,
    uri: JString,
    range: JString,
) -> jint {
    let mut start = || {
        let key = Key::from_java(&env, &key)?;
        let method = text(&mut env, &method, MAX_METHOD)?;
        let uri = text(&mut env, &uri, crate::MAX_LINK + 256)?;
        let range = if range.is_null() {
            None
        } else {
            Some(text(&mut env, &range, MAX_RANGE)?)
        };
        active(key, |t| {
            match t
                .source
                .submit(number.try_into().ok()?, &method, &uri, range.as_deref())
            {
                Ok((ready, stream)) => {
                    t.live.insert(
                        number,
                        Arc::new(Task {
                            ready: Mutex::new(ready),
                            stream,
                        }),
                    );
                    Some(0)
                }
                Err(status) => Some(i32::from(status.as_u16())),
            }
        })
    };
    start().unwrap_or(403)
}

extern "system" fn claim(env: JNIEnv, _: JObject, key: JLongArray, number: jlong) -> jstring {
    let head = || {
        let key = Key::from_java(&env, &key)?;
        let response = match task(key, number)?.wait() {
            Ok(()) => task(key, number)?.stream.claim_head()?,
            Err(mpsc::RecvTimeoutError::Disconnected) => empty(StatusCode::FORBIDDEN).map(|_| ()),
            Err(mpsc::RecvTimeoutError::Timeout) => return None,
        };
        let headers = response
            .headers()
            .iter()
            .map(|(k, v)| Some((k.as_str(), v.to_str().ok()?)))
            .collect::<Option<BTreeMap<_, _>>>()?;
        let value = json!({"status":response.status().as_u16(), "headers":headers});
        Some(env.new_string(value.to_string()).ok()?.into_raw())
    };
    head().unwrap_or_default()
}

extern "system" fn read(
    env: JNIEnv,
    _: JObject,
    key: JLongArray,
    number: jlong,
    length: jint,
) -> jbyteArray {
    let pull = || {
        let key = Key::from_java(&env, &key)?;
        let mut out = vec![0; usize::try_from(length).ok()?.min(MAX_CHUNK)];
        let first = task(key, number)?;
        let n = match first.stream.read_chunk(&mut out)? {
            Poll::Ready(n) => n,
            Poll::Pending => {
                first.wait().ok()?;
                let Poll::Ready(n) = task(key, number)?.stream.read_chunk(&mut out)? else {
                    return None;
                };
                n
            }
        };
        Some(env.byte_array_from_slice(out.get(..n)?).ok()?.into_raw())
    };
    pull().unwrap_or_default()
}

extern "system" fn finish(
    env: JNIEnv,
    _: JObject,
    key: JLongArray,
    number: jlong,
    cancel: jboolean,
) {
    if let Some(key) = Key::from_java(&env, &key)
        && let Some(task) = active(key, |t| t.live.remove(&number))
        && cancel != 0
    {
        task.stream.cancel();
    }
}
