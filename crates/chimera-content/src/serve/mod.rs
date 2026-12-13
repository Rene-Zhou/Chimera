//! 协议请求 → 响应。见 `docs/ARCHITECTURE.md` §3.3。
//!
//! **实现归属：WP1.3**。
//!
//! HTML 的处理流程：按 `chimera_chm::encoding::detect_page_encoding` 解码 → 转 UTF-8 → lol_html 流式改写：
//! - 链接：`ms-its:`/`mk:@MSITStore:`/`its:`/相对路径 → [`ServeOptions::origin_base`] 下的绝对地址
//!   （跨书链接 → `<origin_base>_chimera/open-book?file=…&path=…&fragment=…`，由主界面处理）；
//! - 改写内联和独立 CSS 的静态地址，清除跨书直接引用；
//! - `<OBJECT classid="clsid:adb880a6-d8ff-11cf-9377-00aa003b7a11">`（HHCtrl）→ 可点击的 HTML 降级
//!   （Related Topics 输出链接列表；ALink/KLink 输出 `<origin_base>_chimera/klink?…` 链接）；
//! - `<meta charset>`/`http-equiv` 改为 utf-8；
//! - 在 `<head>`（没有则在文档前导内容之后的隐式 head）注入 bridge 脚本与主题样式。
//!
//! 路径以 `_chimera/` 开头的请求是应用保留地址（bridge 脚本、主题样式、跨书跳转等），由协议处理器处理，
//! 不进入本服务。保留地址**挂在每本书自己的 origin 下**（`<origin_base>_chimera/…`），
//! 因此与书页同源，CSP 的 `'self'` 即可放行，无需为它们放宽任何来源。

mod controls;
mod css;
mod objects;
mod policy;
use policy::reserved;
mod rewrite;
mod urls;

use std::ops::Range;
use std::sync::Arc;

use crate::path::{MAX_LINK, PathIndex, resolve_other_book_path};
use chimera_chm::Entry;
use html_escape::encode_text;

use chimera_chm::ContainerRead;
use chimera_chm::encoding::Encoding;
use chimera_locator::BookId;

/// 服务配置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServeOptions {
    /// 书的标识（出现在地址中）。
    pub book: BookId,
    /// 书的默认编码（页面没有声明时使用；由调用方通过 `chimera_chm::Chm::default_encoding` 得到）。
    pub book_encoding: &'static Encoding,
    /// 内部路径的编码（见 [`crate::path::resolve_link`]）。
    pub path_encoding: &'static Encoding,
    /// 本书内容的地址前缀，以 `/` 结尾。各平台不同：
    /// macOS/iOS/Linux 为 `chm://<book>/`，Windows/Android 为 `http://chm.localhost/<book>/`。
    pub origin_base: String,
    /// 是否注入主题样式表（[`ServeOptions::theme_css_url`]）。
    pub inject_theme: bool,
    /// 允许嵌入本内容的来源（CSP `frame-ancestors`）：应用主界面的 origin（各平台不同，
    /// 例如 `tauri://localhost`、`http://tauri.localhost`）以及内容 origin 自身（用于书内 frameset/iframe，C4）。
    pub frame_ancestors: Vec<String>,
}

impl ServeOptions {
    /// 应用保留地址：`<origin_base>_chimera/<name>`，与书页同源。
    pub fn reserved_url(&self, name: &str) -> String {
        format!("{}_chimera/{name}", self.origin_base)
    }

    /// 注入到每个 HTML 页面的 bridge 脚本地址（同源，见 [`ServeOptions::reserved_url`]）。
    pub fn bridge_script_url(&self) -> String {
        self.reserved_url("bridge.js")
    }

    /// 主题样式表地址（同源）。
    pub fn theme_css_url(&self) -> String {
        self.reserved_url("theme.css")
    }
}

/// HTTP Range 请求（单区间）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ByteRange {
    /// `bytes=a-b`（含两端）。
    Closed(u64, u64),
    /// `bytes=a-`。
    From(u64),
    /// `bytes=-n`（最后 n 个字节）。
    Suffix(u64),
}

/// 一个协议响应。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContentResponse {
    /// HTTP 状态码：200、206（Range）、404、416、500。
    pub status: u16,
    /// MIME 类型（HTML 一律为 `text/html; charset=utf-8`）。
    pub mime: String,
    /// 额外响应头（含 [`csp`] 生成的 CSP、`X-Content-Type-Options: nosniff`、Range 相关头）。
    pub headers: Vec<(String, String)>,
    /// 响应体。
    pub body: Vec<u8>,
}

/// 内容页的 Content-Security-Policy。
///
/// - 禁止一切网络访问（离线策略）：资源只能来自 `'self'`（内容 origin）与 `data:`/`blob:`；
/// - 允许 inline 脚本与 eval，以兼容 IE 时代的旧页面（脚本本身被视为不可信，隔离靠 origin 与 IPC 权限）；
/// - `object-src 'none'`（HHCtrl 等 OBJECT 已在改写阶段降级）；`frame-ancestors` 只允许 `frame_ancestors`。
///
/// 顶层导航与弹窗不由 CSP 控制，由主界面（iframe sandbox 属性与导航拦截）限制。WP1.3 可以收紧，不得放宽。
pub fn csp(frame_ancestors: &[String]) -> String {
    let ancestors = if frame_ancestors.is_empty() {
        "'none'".to_owned()
    } else {
        frame_ancestors.join(" ")
    };
    format!(
        "default-src 'self' data: blob: 'unsafe-inline' 'unsafe-eval'; connect-src 'none'; \
object-src 'none'; form-action 'none'; base-uri 'none'; frame-ancestors {ancestors}"
    )
}

/// 一本书的内容服务。线程安全，可被协议处理器并发调用。
///
/// 只依赖 [`ContainerRead`]，因此可以在 WP1.1 完成前用 chmlib 参考读取器开发与测试。
pub struct ContentService {
    container: Arc<dyn ContainerRead>,
    opts: ServeOptions,
    index: PathIndex,
}

impl std::fmt::Debug for ContentService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContentService").finish_non_exhaustive()
    }
}

impl ContentService {
    /// 创建服务（会构建路径索引）。
    pub fn new(container: Arc<dyn ContainerRead>, opts: ServeOptions) -> Self {
        let index = PathIndex::build(container.as_ref());
        Self {
            container,
            opts,
            index,
        }
    }

    /// 处理一个请求。
    ///
    /// - `raw_path`：地址中 `origin_base` 之后、`?` 之前的部分，**尚未做百分号解码**
    ///   （由服务只解码一次，因此文件名中的 `%23`、`%3F` 不会被误当作 `#`、`?`）；
    /// - `query`：`?` 之后的部分（不含 `?`），没有则为 `None`；fragment 不会到达服务端；
    /// - `range`：HTTP Range 请求，HTML、CSS 必须完整改写，忽略 Range 并返回 200。
    ///
    /// 不返回错误：找不到时为 404 页面（路径经 HTML 转义），区间无效为 416，读取失败为 500。
    pub fn serve(
        &self,
        raw_path: &str,
        query: Option<&str>,
        range: Option<ByteRange>,
    ) -> ContentResponse {
        // 查询参数由页面脚本读取，不参与 CHM 条目查找。
        let _ = query;
        let resolved = self.resolve_request_path(raw_path);
        let Some((_, Some(entry))) = &resolved else {
            let display = resolved.as_ref().map_or_else(
                || {
                    if raw_path.len() <= MAX_LINK {
                        raw_path
                    } else {
                        "…"
                    }
                },
                |(path, _)| path.as_str(),
            );
            return self.response(
                404,
                HTML,
                format!(
                    "<!doctype html><meta charset=utf-8><h1>404</h1><p>{}</p>",
                    encode_text(display)
                )
                .into_bytes(),
            );
        };
        self.read(entry, range)
            .unwrap_or_else(|| self.response(500, "text/plain; charset=utf-8", b"500".to_vec()))
    }

    /// 解析内容会话前缀之后的 URL 路径。无效或保留路径返回 `None`。
    /// 其余返回规范化请求路径与实际条目，存在时按精确路径优先匹配。
    pub fn resolve_request_path(&self, raw_path: &str) -> Option<(String, Option<&Entry>)> {
        let path = resolve_other_book_path(raw_path, self.opts.path_encoding)?;
        if reserved(&path) {
            return None;
        }
        let entry = self
            .entry(&path)
            .filter(|e| !e.is_dir() && !reserved(&e.path));
        Some((path, entry))
    }

    fn entry(&self, path: &str) -> Option<&Entry> {
        self.container.entries().get(self.index.lookup(path)?)
    }

    fn read(&self, entry: &Entry, range: Option<ByteRange>) -> Option<ContentResponse> {
        let len = entry.length;
        let mime = match mime_type(&entry.path) {
            Some(mime) => mime,
            None => {
                // 仅未知类型需要读取文件头。Range 可能从文件中间开始。
                let prefix = self.container.read_range(entry, 0..len.min(512)).ok()?;
                sniff(&prefix)
            }
        };
        // CSS 与 HTML 一样，先完整扫描再响应，避免分段绕过改写。
        if matches!(mime, HTML | CSS) {
            if len > MAX_DOCUMENT {
                return None;
            }
            let bytes = self.container.read(entry).ok()?;
            if bytes.len() as u64 != len {
                return None;
            }
            let body = if mime == CSS {
                css::stylesheet(self, &entry.path, &bytes)?
            } else {
                rewrite::html(self, &entry.path, &bytes)?
            };
            return Some(self.response(200, mime, body));
        }

        let mut content_range = None;
        let (status, body) = if let Some(request) = range {
            if let Some(span) = request.span(len) {
                let size = span.end - span.start;
                if size > MAX_BODY as u64 {
                    return None;
                }
                content_range = Some(format!("bytes {}-{}/{len}", span.start, span.end - 1));
                let bytes = self.container.read_range(entry, span).ok()?;
                if bytes.len() as u64 != size {
                    return None;
                }
                (206, bytes)
            } else {
                content_range = Some(format!("bytes */{len}"));
                (416, Vec::new())
            }
        } else {
            if len > MAX_BODY as u64 {
                return None;
            }
            let bytes = self.container.read(entry).ok()?;
            if bytes.len() as u64 != len {
                return None;
            }
            (200, bytes)
        };
        let mut response = self.response(status, mime, body);
        response
            .headers
            .push(("Accept-Ranges".into(), "bytes".into()));
        if let Some(value) = content_range {
            response.headers.push(("Content-Range".into(), value));
        }
        Some(response)
    }

    fn response(&self, status: u16, mime: &str, body: Vec<u8>) -> ContentResponse {
        let headers = vec![
            (
                "Content-Security-Policy".into(),
                csp(&self.opts.frame_ancestors),
            ),
            ("X-Content-Type-Options".into(), "nosniff".into()),
            ("Content-Length".into(), body.len().to_string()),
        ];
        ContentResponse {
            status,
            mime: mime.to_owned(),
            headers,
            body,
        }
    }
}

const CSS: &str = "text/css; charset=utf-8";
const HTML: &str = "text/html; charset=utf-8";
// 分别限制解码前的 HTML/CSS、大资源的单次读取和改写输出。更大的媒体仍可分段读取。
const MAX_DOCUMENT: u64 = 16 * 1024 * 1024;
const MAX_BODY: usize = 64 * 1024 * 1024;

fn mime_type(path: &str) -> Option<&'static str> {
    let ext = path.rsplit('/').next()?.rsplit_once('.')?.1;
    match ext.to_ascii_lowercase().as_str() {
        "htm" | "html" | "shtml" | "xhtml" | "xht" => Some(HTML),
        _ => match mime_guess::from_ext(ext).first_raw() {
            Some("text/html") => Some(HTML),
            Some("text/css") => Some(CSS),
            other => other,
        },
    }
}

fn sniff(prefix: &[u8]) -> &'static str {
    match prefix {
        [0x89, b'P', b'N', b'G', 13, 10, 26, 10, ..] => "image/png",
        [0xff, 0xd8, 0xff, ..] => "image/jpeg",
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => "image/gif",
        _ => {
            let decoded;
            let start = if let Some((encoding, skip)) = Encoding::for_bom(prefix) {
                decoded = encoding.decode_without_bom_handling(&prefix[skip..]).0;
                decoded.as_bytes()
            } else {
                prefix
            }
            .trim_ascii_start();
            let lower = start.to_ascii_lowercase();
            if ["<!doctype html", "<html", "<head", "<body"]
                .iter()
                .any(|tag| {
                    lower
                        .strip_prefix(tag.as_bytes())
                        .and_then(|rest| rest.first())
                        .is_some_and(|c| c.is_ascii_whitespace() || *c == b'>')
                })
            {
                HTML
            } else {
                "application/octet-stream"
            }
        }
    }
}

impl ByteRange {
    fn span(self, len: u64) -> Option<Range<u64>> {
        let span = match self {
            Self::Closed(a, b) => a..b.saturating_add(1).min(len),
            Self::From(a) => a..len,
            Self::Suffix(n) => len.saturating_sub(n)..len,
        };
        (!span.is_empty()).then_some(span)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reserved_urls_share_the_book_origin() {
        let opts = ServeOptions {
            book: BookId::from_content(b"x"),
            book_encoding: encoding_rs::GBK,
            path_encoding: encoding_rs::GBK,
            origin_base: "chm://abc/".to_owned(),
            inject_theme: true,
            frame_ancestors: vec![],
        };
        // 与书页同源，CSP 的 'self' 才能放行 bridge（PR #4 Codex 评审）。
        assert_eq!(opts.bridge_script_url(), "chm://abc/_chimera/bridge.js");
        assert_eq!(opts.theme_css_url(), "chm://abc/_chimera/theme.css");
    }

    #[test]
    fn csp_forbids_network_and_objects() {
        let p = csp(&["tauri://localhost".to_owned(), "chm:".to_owned()]);
        assert!(p.contains("connect-src 'none'"));
        assert!(p.contains("object-src 'none'"));
        assert!(p.ends_with("frame-ancestors tauri://localhost chm:"));
        assert!(!p.contains("http:") && !p.contains("https:"));
        assert!(csp(&[]).ends_with("frame-ancestors 'none'"));
    }
}
