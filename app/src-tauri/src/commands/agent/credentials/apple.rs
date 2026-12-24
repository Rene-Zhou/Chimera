//! C 入口同步借用缓冲区，由阻塞线程调用 Keychain。
#![allow(unsafe_code)]
use super::*;
use std::ffi::{CString, c_char};

unsafe extern "C" {
    fn chimera_ai_key(
        op: i32,
        account: *const c_char,
        input: *const u8,
        len: usize,
        output: *mut u8,
    ) -> i32;
}

fn call(op: i32, account: &str, input: &[u8]) -> ApiResult<Option<Secret>> {
    let account = CString::new(account).map_err(|_| UNAVAILABLE)?;
    let mut output = Zeroizing::new([0u8; MAX_KEY]);
    // SAFETY: 原生函数返回前结束借用，最多写入 MAX_KEY 字节。-1 缺失，-2 失败。
    let size = unsafe {
        chimera_ai_key(
            op,
            account.as_ptr(),
            input.as_ptr(),
            input.len(),
            output.as_mut_ptr(),
        )
    };
    match size {
        -1 | 0 => Ok(None),
        1..=4096 => Ok(Some(Secret::new(
            std::str::from_utf8(&output[..size as usize])
                .map_err(|_| UNAVAILABLE)?
                .to_owned(),
        ))),
        _ => Err(UNAVAILABLE),
    }
}
impl Vault for System {
    fn get(&self, account: &str) -> ApiResult<Option<Secret>> {
        call(1, account, &[])
    }
    fn set(&self, account: &str, value: &Secret) -> ApiResult<()> {
        call(2, account, value.as_str().as_bytes()).map(drop)
    }
    fn clear(&self, account: &str) -> ApiResult<()> {
        call(3, account, &[]).map(drop)
    }
}
