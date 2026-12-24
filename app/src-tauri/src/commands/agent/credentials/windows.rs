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
impl Vault for System {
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
