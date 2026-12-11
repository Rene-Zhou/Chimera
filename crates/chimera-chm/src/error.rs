//! 错误类型。

use std::io;

/// `chimera-chm` 的结果类型。
pub type Result<T, E = ChmError> = std::result::Result<T, E>;

/// 解析或读取 CHM 时的错误。
///
/// 畸形输入一律映射为 [`ChmError::Corrupt`] 或 [`ChmError::LimitExceeded`]，不得 panic。
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ChmError {
    /// 底层读取失败。
    #[error("I/O 错误: {0}")]
    Io(#[from] io::Error),

    /// 文件头签名不是 `ITSF`，不是 CHM 文件。
    #[error("不是 CHM 文件（签名不匹配）")]
    NotChm,

    /// 结构损坏：`what` 描述损坏的结构，`offset` 为文件内的大致偏移（未知时为 `None`）。
    #[error("CHM 结构损坏: {what}（偏移 {offset:?}）")]
    Corrupt {
        /// 损坏的结构，例如 `"PMGL chunk"`、`"LZX reset table"`。
        what: &'static str,
        /// 文件内偏移。
        offset: Option<u64>,
    },

    /// 超出 [`crate::Limits`] 中的上限（防御恶意文件）。
    #[error("超出上限: {what}（上限 {limit}）")]
    LimitExceeded {
        /// 超限的量，例如 `"entry count"`。
        what: &'static str,
        /// 上限值。
        limit: u64,
    },

    /// 合法但尚不支持的特性（例如未知的压缩方式）。
    #[error("不支持的特性: {0}")]
    Unsupported(String),

    /// 容器中不存在该路径。
    #[error("条目不存在: {0}")]
    NotFound(String),
}
