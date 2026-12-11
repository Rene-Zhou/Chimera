//! 内容服务管线：路径解析、HTML 改写、桥接注入、HTML Help 控件降级，以及正文文本提取。
//! 见 `docs/ARCHITECTURE.md` §3.3。
//!
//! | 模块 | 内容 | 工作包 |
//! |---|---|---|
//! | [`path`] | 链接解析（`ms-its:` 等）、大小写不敏感的路径索引 | WP1.3 |
//! | [`serve`] | 协议请求 → 响应：解码转 UTF-8、lol_html 改写、注入、CSP | WP1.3 |
//! | [`text`] | HTML → 纯文本/标题/小标题（供检索与 AI 使用） | WP1.4 |
//!
//! 本 crate 不依赖 Tauri：协议处理器（`app/src-tauri`）只负责把请求转给 [`serve::ContentService`]。

pub mod path;
pub mod serve;
pub mod text;
