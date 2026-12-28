//! 仅由阻塞线程调用。凭据不实现 Serialize、Display 或 Debug。
use super::*;
use zeroize::Zeroizing;
const UNAVAILABLE: ApiError = ApiError::CredentialUnavailable;
const MAX_KEY: usize = 4096;
pub(crate) struct Secret(Zeroizing<String>);
// 只允许字符串输入。丢弃 serde 的原始类型诊断和所有不合法值。
impl<'de> Deserialize<'de> for Secret {
    fn deserialize<D: serde::Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        String::deserialize(input)
            .map(Self::new)
            .map_err(|_| serde::de::Error::custom("invalid key"))
    }
}
impl Secret {
    pub(super) fn trimmed(self) -> ApiResult<Self> {
        let trimmed = self.as_str().trim();
        let secret = if trimmed.len() == self.0.len() {
            self
        } else {
            Self::new(trimmed.into())
        };
        secret.validate().map_err(|_| ApiError::InvalidInput)?;
        Ok(secret)
    }
    pub(super) fn new(value: String) -> Self {
        Self(Zeroizing::new(value))
    }
    pub(super) fn as_str(&self) -> &str {
        self.0.as_str()
    }
    pub(super) fn validate(&self) -> ApiResult<()> {
        if self.0.is_empty()
            || self.0.len() > MAX_KEY
            || !self.0.bytes().all(|b| b.is_ascii_graphic())
        {
            Err(UNAVAILABLE)
        } else {
            Ok(())
        }
    }
}

pub(super) trait Vault: Send + Sync {
    // 存在性查询不能退化为 get。
    fn present(&self, _account: &str) -> ApiResult<bool> {
        Err(UNAVAILABLE)
    }
    fn get(&self, account: &str) -> ApiResult<Option<Secret>>;
    fn set(&self, account: &str, value: &Secret) -> ApiResult<()>;
    fn clear(&self, account: &str) -> ApiResult<()>;
}
pub(super) struct System;
#[cfg(target_os = "android")]
pub(super) mod android;
#[cfg(target_vendor = "apple")]
pub(super) mod apple;
#[cfg(target_os = "linux")]
fn entry(account: &str) -> ApiResult<keyring::Entry> {
    keyring::Entry::new("io.github.rene.chimera.agent", account).map_err(|_| UNAVAILABLE)
}
#[cfg(any(windows, test))]
mod windows;
#[cfg(target_os = "linux")]
impl Vault for System {
    fn present(&self, account: &str) -> ApiResult<bool> {
        match entry(account)?.get_attributes() {
            Ok(_) => Ok(true),
            Err(keyring::Error::NoEntry) => Ok(false),
            Err(_) => Err(UNAVAILABLE),
        }
    }
    fn get(&self, account: &str) -> ApiResult<Option<Secret>> {
        match entry(account)?.get_secret() {
            Ok(value) => Ok(Some(Secret::new(
                String::from_utf8(value).map_err(|_| UNAVAILABLE)?,
            ))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(UNAVAILABLE),
        }
    }
    fn set(&self, account: &str, value: &Secret) -> ApiResult<()> {
        entry(account)?
            .set_secret(value.as_str().as_bytes())
            .map_err(|_| UNAVAILABLE)
    }
    fn clear(&self, account: &str) -> ApiResult<()> {
        match entry(account)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(UNAVAILABLE),
        }
    }
}
