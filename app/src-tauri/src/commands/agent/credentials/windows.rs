//! Credential Manager 的通用凭据上限为 2560 字节。长 Key 先写备用尾段，
//! 再一次替换首段及其尾段编号，避免写入中断后把新旧两段混用。
use super::*;
const PART: usize = 2048;
struct Split<V>(V);

impl<V: Vault> Vault for Split<V> {
    fn get(&self, account: &str) -> ApiResult<Option<Secret>> {
        let Some(head) = self.0.get(account)? else {
            return Ok(None);
        };
        let (tag, data) = head.as_str().split_at_checked(1).ok_or(UNAVAILABLE)?;
        let mut value = Secret::new(String::with_capacity(MAX_KEY));
        value.0.push_str(data);
        match tag {
            "0" if data.len() <= PART => {}
            "1" | "2" if data.len() == PART => {
                let tail = self
                    .0
                    .get(&format!("{account}-{tag}"))?
                    .ok_or(UNAVAILABLE)?;
                if tail.as_str().is_empty() {
                    return Err(UNAVAILABLE);
                }
                value.0.push_str(tail.as_str());
            }
            _ => return Err(UNAVAILABLE),
        }
        value.validate()?;
        Ok(Some(value))
    }
    fn set(&self, account: &str, value: &Secret) -> ApiResult<()> {
        value.validate()?;
        let current = self.0.get(account)?;
        let previous = current.as_ref().and_then(|v| v.as_str().chars().next());
        let next = if value.as_str().len() <= PART {
            '0'
        } else if previous == Some('1') {
            '2'
        } else {
            '1'
        };
        let (first, last) = value.as_str().split_at(value.as_str().len().min(PART));
        let spare = format!("{account}-{next}");
        if next != '0' {
            self.0.set(&spare, &Secret::new(last.into()))?;
        }
        if let Err(error) = self.0.set(account, &Secret::new(format!("{next}{first}"))) {
            if next != '0' {
                let _ = self.0.clear(&spare);
            }
            return Err(error);
        }
        if let Some(old @ ('1' | '2')) = previous {
            self.0.clear(&format!("{account}-{old}"))?;
        }
        Ok(())
    }
    fn clear(&self, account: &str) -> ApiResult<()> {
        self.0.clear(account)?;
        for suffix in ['1', '2'] {
            self.0.clear(&format!("{account}-{suffix}"))?;
        }
        Ok(())
    }
}

#[cfg(windows)]
use native::CredentialManager;

#[cfg(windows)]
impl Vault for System {
    fn present(&self, account: &str) -> ApiResult<bool> {
        CredentialManager.present(account)
    }
    fn get(&self, account: &str) -> ApiResult<Option<Secret>> {
        Split(CredentialManager).get(account)
    }
    fn set(&self, account: &str, value: &Secret) -> ApiResult<()> {
        Split(CredentialManager).set(account, value)
    }
    fn clear(&self, account: &str) -> ApiResult<()> {
        Split(CredentialManager).clear(account)
    }
}

#[test]
fn long_keys_roundtrip_replace_and_clear() {
    let vault = Split(crate::commands::agent::network_tests::Memory::default());
    for (size, c) in [(4096, "x"), (2049, "y"), (2048, "z"), (1, "w")] {
        let input = Secret::new(c.repeat(size));
        vault.set("demo", &input).unwrap();
        assert!(vault.get("demo").unwrap().unwrap().as_str() == input.as_str());
    }
    vault.clear("demo").unwrap();
    assert!(vault.get("demo").unwrap().is_none());
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod native {
    use super::*;
    use windows_sys::Win32::{
        Foundation::{ERROR_NOT_FOUND, GetLastError},
        Security::Credentials::{
            CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree,
            CredReadW, CredWriteW,
        },
    };

    pub(super) struct CredentialManager;
    fn target(account: &str) -> Vec<u16> {
        format!("{account}.io.github.rene.chimera.agent")
            .encode_utf16()
            .chain([0])
            .collect()
    }

    struct Record(*mut CREDENTIALW);
    impl Drop for Record {
        fn drop(&mut self) {
            // SAFETY: 仅接管 CredReadW 成功返回的单块缓冲区。
            unsafe { CredFree(self.0.cast()) }
        }
    }
    fn lookup(account: &str) -> ApiResult<Option<Record>> {
        let mut record = std::ptr::null_mut();
        // SAFETY: 名称为零终止 UTF-16，输出指针在本次调用期间有效。
        if unsafe { CredReadW(target(account).as_ptr(), CRED_TYPE_GENERIC, 0, &mut record) } == 0 {
            // SAFETY: 立即读取同线程上的失败状态。
            return if unsafe { GetLastError() } == ERROR_NOT_FOUND {
                Ok(None)
            } else {
                Err(UNAVAILABLE)
            };
        }
        if record.is_null() {
            return Err(UNAVAILABLE);
        }
        Ok(Some(Record(record)))
    }
    impl Vault for CredentialManager {
        fn present(&self, account: &str) -> ApiResult<bool> {
            // Windows 通用凭据没有独立的存在性查询。只看返回状态，不访问 CredentialBlob。
            Ok(lookup(account)?.is_some())
        }
        fn get(&self, account: &str) -> ApiResult<Option<Secret>> {
            let Some(record) = lookup(account)? else {
                return Ok(None);
            };
            // SAFETY: record 仍持有由系统填充的结构及其数据，切片不越过记录生存期。
            let data = unsafe { &*record.0 };
            let len = data.CredentialBlobSize as usize;
            if len == 0 || len > PART + 1 || data.CredentialBlob.is_null() {
                return Err(UNAVAILABLE);
            }
            let bytes = unsafe { std::slice::from_raw_parts(data.CredentialBlob, len) };
            Ok(Some(Secret::new(
                std::str::from_utf8(bytes).map_err(|_| UNAVAILABLE)?.into(),
            )))
        }
        fn set(&self, account: &str, value: &Secret) -> ApiResult<()> {
            let mut name = target(account);
            let mut bytes = Zeroizing::new(value.as_str().as_bytes().to_vec());
            let item = CREDENTIALW {
                Type: CRED_TYPE_GENERIC,
                TargetName: name.as_mut_ptr(),
                Persist: CRED_PERSIST_LOCAL_MACHINE,
                CredentialBlobSize: bytes.len() as u32,
                CredentialBlob: bytes.as_mut_ptr(),
                ..Default::default()
            };
            // SAFETY: 名称和凭据缓冲区都存活至同步写入返回。
            if unsafe { CredWriteW(&item, 0) } == 0 {
                Err(UNAVAILABLE)
            } else {
                Ok(())
            }
        }
        fn clear(&self, account: &str) -> ApiResult<()> {
            // SAFETY: 同步借用零终止的名称，失败时立即读取错误码。
            if unsafe { CredDeleteW(target(account).as_ptr(), CRED_TYPE_GENERIC, 0) } != 0
                || unsafe { GetLastError() } == ERROR_NOT_FOUND
            {
                Ok(())
            } else {
                Err(UNAVAILABLE)
            }
        }
    }
}
