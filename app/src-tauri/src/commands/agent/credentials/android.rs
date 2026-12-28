//! 仅在视图线程借用 Activity 构造适配器。Keystore 和文件访问均在 Rust 阻塞线程上执行。
use super::*;
use jni::objects::{JByteArray, JValue};
use std::{sync::mpsc, time::Duration};
use tauri::wry::prelude::{dispatch, find_class, jni};

fn call(op: i32, account: &str, input: &[u8]) -> ApiResult<Option<Vec<u8>>> {
    let (tx, rx) = mpsc::channel();
    dispatch(move |env, activity, _| {
        let result = env
            .with_local_frame(12, |env| -> jni::errors::Result<_> {
                let class = find_class(
                    env,
                    activity,
                    "io/github/rene/chimera/debug/AgentKeys".into(),
                )?;
                let bridge = env.new_object(
                    class,
                    "(Lio/github/rene/chimera/debug/MainActivity;)V",
                    &[activity.into()],
                )?;
                Ok((env.get_java_vm()?, env.new_global_ref(bridge)?))
            })
            .map_err(|_| {
                let _ = env.exception_clear();
                UNAVAILABLE
            });
        let _ = tx.send(result);
    });
    let (vm, bridge) = rx
        .recv_timeout(Duration::from_secs(5))
        .map_err(|_| UNAVAILABLE)??;
    let mut env = vm.attach_current_thread().map_err(|_| UNAVAILABLE)?;
    let output = env
        .with_local_frame(12, |env| -> jni::errors::Result<_> {
            let name = env.new_string(account)?;
            let data = env.byte_array_from_slice(input)?;
            let result = env
                .call_method(
                    &bridge,
                    "perform",
                    "(ILjava/lang/String;[B)[B",
                    &[JValue::Int(op), (&name).into(), (&data).into()],
                )?
                .l()?;
            if result.is_null() {
                return Ok(None);
            }
            let result = JByteArray::from(result);
            let bytes = env.convert_byte_array(&result)?;
            env.set_byte_array_region(&result, 0, &vec![0; bytes.len()])?;
            Ok(Some(bytes))
        })
        .map_err(|_| {
            let _ = env.exception_clear();
            UNAVAILABLE
        })?;
    Ok(output)
}

// Tauri Android 的 app_local_data_dir 为 Activity.dataDir。使用系统返回的
// noBackupFilesDir 而非硬编码子目录名，同时拒绝离开本机应用目录的路径。
pub(in crate::commands::agent) fn no_backup_dir(
    root: &std::path::Path,
) -> ApiResult<std::path::PathBuf> {
    let bytes = call(6, "", &[]).ok().flatten().ok_or(ApiError::Storage)?;
    let dir = std::path::PathBuf::from(String::from_utf8(bytes).map_err(|_| ApiError::Storage)?);
    if !dir.starts_with(root) || dir == root {
        return Err(ApiError::Storage);
    }
    Ok(dir)
}

impl Vault for System {
    fn present(&self, account: &str) -> ApiResult<bool> {
        Ok(call(5, account, &[])?.is_some())
    }
    fn get(&self, account: &str) -> ApiResult<Option<Secret>> {
        call(1, account, &[])?
            .map(|value| {
                String::from_utf8(value)
                    .map(Secret::new)
                    .map_err(|_| UNAVAILABLE)
            })
            .transpose()
    }
    fn set(&self, account: &str, value: &Secret) -> ApiResult<()> {
        call(2, account, value.as_str().as_bytes()).map(drop)
    }
    fn clear(&self, account: &str) -> ApiResult<()> {
        call(3, account, &[]).map(drop)
    }
}

pub(in crate::commands::agent) fn request_lan() -> ApiResult<()> {
    call(4, "", &[])
        .map(drop)
        .map_err(|_| ApiError::NetworkError)
}
