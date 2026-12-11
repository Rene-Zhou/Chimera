#![forbid(unsafe_code)]

//! 解析 CHM 容器、解压 LZX 并读取内部元数据。见 `docs/ARCHITECTURE.md` §3.1。
//!
//! ```
//! assert_eq!(env!("CARGO_PKG_NAME"), "chimera-chm");
//! ```
