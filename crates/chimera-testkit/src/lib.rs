//! 加载测试样本、比对预期结果并执行差分测试。见 `docs/ARCHITECTURE.md` §9。
//!
//! 仅作开发依赖，可以包含 chmlib，不得被产品 crate 依赖。
//!
//! ```
//! assert_eq!(env!("CARGO_PKG_NAME"), "chimera-testkit");
//! ```
