//! 统一处理未受信任的文件区间和小端字段。
use crate::{ChmError, RandomAccess, Result};

pub(super) fn corrupt(what: &'static str, offset: u64) -> ChmError {
    ChmError::Corrupt {
        what,
        offset: Some(offset),
    }
}

pub(super) fn limit(what: &'static str, value: u64, limit: u64) -> Result<()> {
    if value > limit {
        return Err(ChmError::LimitExceeded { what, limit });
    }
    Ok(())
}

pub(super) fn end(start: u64, len: u64, bound: u64, what: &'static str) -> Result<u64> {
    start
        .checked_add(len)
        .filter(|&n| n <= bound)
        .ok_or_else(|| corrupt(what, start))
}

pub(super) fn read(src: &dyn RandomAccess, offset: u64, buf: &mut [u8]) -> Result<()> {
    end(offset, buf.len() as u64, src.len(), "file extent")?;
    src.read_at(offset, buf).map_err(|e| {
        if e.kind() == std::io::ErrorKind::UnexpectedEof {
            corrupt("truncated file", offset)
        } else {
            e.into()
        }
    })
}

pub(super) fn bytes(len: u64) -> Result<Vec<u8>> {
    let error = || ChmError::LimitExceeded {
        what: "buffer length",
        limit: isize::MAX as u64,
    };
    let n = usize::try_from(len).map_err(|_| error())?;
    let mut buf = Vec::new();
    buf.try_reserve_exact(n).map_err(|_| error())?;
    buf.resize(n, 0);
    Ok(buf)
}

// 仅用于已按固定头长读取的字段，位置是格式常量。
pub(super) fn u32_at(data: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(data[at..at + 4].try_into().expect("固定长度字段"))
}

pub(super) fn u64_at(data: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(data[at..at + 8].try_into().expect("固定长度字段"))
}
