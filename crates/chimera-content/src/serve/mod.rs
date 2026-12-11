//! 协议请求 → 响应。见 `docs/ARCHITECTURE.md` §3.3。
//!
//! **实现归属：WP1.3**。
//!
//! HTML 的处理流程：按 `chimera_chm::encoding::detect_page_encoding` 解码 → 转 UTF-8 → lol_html 流式改写：
//! - 链接：`ms-its:`/`mk:@MSITStore:`/`its:`/相对路径 → [`ServeOptions::origin_base`] 下的绝对地址
//!   （跨书链接 → `<origin_base>_chimera/open-book?file=…&path=…`，由主界面处理）；
//! - `<OBJECT classid="clsid:adb880a6-d8ff-11cf-9377-00aa003b7a11">`（HHCtrl）→ 可点击的 HTML 降级
//!   （Related Topics 输出链接列表；ALink/KLink 输出 `<origin_base>_chimera/klink?…` 链接）；
//! - `<meta charset>`/`http-equiv` 改为 utf-8；
//! - 在 `<head>`（没有则在文档开头）注入 bridge 脚本与主题样式。
//!
//! 路径以 `_chimera/` 开头的请求是应用保留地址，由协议处理器处理，不进入本服务。

use std::ops::Range;
use std::sync::Arc;

use chimera_chm::Chm;
use chimera_locator::BookId;

/// 服务配置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServeOptions {
    /// 书的标识（出现在地址中）。
    pub book: BookId,
    /// 本书内容的地址前缀，以 `/` 结尾。各平台不同：
    /// macOS/iOS/Linux 为 `chm://<book>/`，Windows/Android 为 `http://chm.localhost/<book>/`。
    pub origin_base: String,
    /// bridge 脚本的绝对地址（例如 `chm://_chimera/bridge.js`）。
    pub bridge_script_url: String,
    /// 主题样式表的绝对地址；`None` 表示不注入。
    pub theme_css_url: Option<String>,
}

/// 一个协议响应。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentResponse {
    /// HTTP 状态码：200、206（Range）、404、416、500。
    pub status: u16,
    /// MIME 类型（HTML 一律为 `text/html; charset=utf-8`）。
    pub mime: String,
    /// 额外响应头（含 [`CSP`]、`X-Content-Type-Options: nosniff`、Range 相关头）。
    pub headers: Vec<(String, String)>,
    /// 响应体。
    pub body: Vec<u8>,
}

/// 内容页的 Content-Security-Policy：禁止一切 http(s) 子资源（离线策略），
/// 允许 inline 脚本与 eval 以兼容 IE 时代的旧页面。WP1.3 可以收紧，但不得放宽网络访问。
pub const CSP: &str = "default-src 'self' chm: data: blob: 'unsafe-inline' 'unsafe-eval'; \
connect-src 'none'; form-action 'none'; base-uri 'none'";

/// 一本书的内容服务。线程安全，可被协议处理器并发调用。
#[derive(Debug)]
pub struct ContentService {
    _chm: Arc<Chm>,
    _opts: ServeOptions,
    // WP1.3：PathIndex 等。
}

impl ContentService {
    /// 创建服务（会构建路径索引）。
    pub fn new(chm: Arc<Chm>, opts: ServeOptions) -> Self {
        let _ = (chm, opts);
        todo!("WP1.3")
    }

    /// 处理一个请求。`path_and_query` 是地址中 `origin_base` 之后的部分（已去掉前缀，可能含 `?`/`#`，
    /// 可能是百分号编码）；`range` 为 HTTP Range 请求（只对非 HTML 资源生效）。
    ///
    /// 不返回错误：找不到时为 404 页面（路径经 HTML 转义），读取失败时为 500。
    pub fn serve(&self, path_and_query: &str, range: Option<Range<u64>>) -> ContentResponse {
        let _ = (path_and_query, range);
        todo!("WP1.3")
    }
}
