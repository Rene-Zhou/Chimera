//! 按用途处理 URL。CSS 的 url()、@import 与脚本动态请求由 WP2.2 在协议层隔离。
use super::{ContentService, ServeOptions, reserved, rewrite::Budget};
use crate::path::{LinkTarget, MAX_LINK, decode_fragment, resolve_link, resolve_other_book_path};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use url::Url;

const COMPONENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'~')
    .remove(b'.');
const PATH: &AsciiSet = &COMPONENT.remove(b'/');

pub(super) fn component(s: &str) -> String {
    utf8_percent_encode(s, COMPONENT).to_string()
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Usage {
    Resource,
    Navigation,
    LocalOnly,
    Control,
}

pub(super) struct Links {
    pub opts: ServeOptions,
    pub base: String,
    pub origin: Url,
    pub budget: Budget,
}

impl Links {
    pub fn url(
        &self,
        href: &str,
        usage: Usage,
        service: Option<&ContentService>,
    ) -> Option<String> {
        let href = href.trim_matches(|c: char| c <= ' ');
        if href.len() > MAX_LINK || href.contains('\0') {
            return None;
        }
        // 与浏览器一致，URL 中的制表符和换行不参与 scheme、主机或路径解析。
        let clean;
        let href = if href.contains(['\t', '\n', '\r']) {
            clean = href.replace(['\t', '\n', '\r'], "");
            &clean
        } else {
            href
        };
        let scheme = href.split_once(':').map(|(s, _)| s).unwrap_or_default();
        if scheme.eq_ignore_ascii_case("data") {
            return (usage == Usage::Resource).then(|| href.to_owned());
        }
        if scheme.eq_ignore_ascii_case("javascript") {
            // 兼容书页自身的脚本，实际导航由 bridge 和 WP2.2 拦截。
            return service.is_some().then(|| href.to_owned());
        }
        if matches!(href.as_bytes(), [b'/' | b'\\', b'/' | b'\\', ..])
            || ["http", "https", "chm", self.origin.scheme()]
                .iter()
                .any(|s| scheme.eq_ignore_ascii_case(s))
        {
            return self.absolute(href, usage, service);
        }
        let enc = self.opts.path_encoding;
        match resolve_link(&self.base, href, enc) {
            LinkTarget::Internal { path, fragment } => {
                let query = href.split('#').next()?.split_once('?').map(|(_, q)| q);
                self.internal(&path, query, fragment, service)
            }
            LinkTarget::OtherBook {
                file,
                raw_path,
                raw_fragment,
            } if matches!(usage, Usage::Navigation | Usage::Control) => {
                let mut url = format!(
                    "{}?file={}&path={}",
                    self.opts.reserved_url("open-book"),
                    component(&file),
                    component(&raw_path)
                );
                // path 经 URLSearchParams 还原一次，hash 保留原始转义，均由目标书解码。
                if let Some(f) = raw_fragment {
                    url.push('#');
                    url.push_str(&f);
                }
                Some(url)
            }
            LinkTarget::Mailto(s) if usage == Usage::Navigation => Some(s),
            _ => None,
        }
    }

    fn absolute(
        &self,
        href: &str,
        usage: Usage,
        service: Option<&ContentService>,
    ) -> Option<String> {
        // URL 解析器先处理 userinfo、端口、主机转义和点段，再比较完整的书标识。
        let base = &self.origin;
        let url = base.join(href).ok()?;
        let host = url.host_str()?;
        let same_host = base
            .host_str()
            .is_some_and(|h| h.eq_ignore_ascii_case(host));
        let id = if base.scheme() == "chm" {
            base.host_str()?
        } else {
            base.path().trim_end_matches('/').rsplit('/').next()?
        };
        // origin_base 是调用方登记的本书前缀。跨平台形式还可直接使用书的内容哈希。
        let is_current = |book: &str| book == self.opts.book.as_str() || book == id;
        let raw = if host.eq_ignore_ascii_case("chm.localhost")
            && (matches!(url.scheme(), "http" | "https") || href.starts_with("//"))
        {
            let path = url.path().strip_prefix('/')?;
            let (book, path) = path.split_once('/').unwrap_or((path, ""));
            if !is_current(book) {
                return None;
            }
            path
        } else if url.scheme() == "chm" {
            if !is_current(host) {
                return None;
            }
            url.path()
        } else if same_host && base.scheme() != "chm" {
            url.path().strip_prefix(base.path())?
        } else {
            return (usage == Usage::Navigation && matches!(url.scheme(), "http" | "https"))
                .then(|| url.into());
        };
        let enc = self.opts.path_encoding;
        let path = resolve_other_book_path(raw, enc)?;
        self.internal(
            &path,
            url.query(),
            url.fragment().map(|f| decode_fragment(f, enc)),
            service,
        )
    }

    fn internal(
        &self,
        path: &str,
        query: Option<&str>,
        fragment: Option<String>,
        service: Option<&ContentService>,
    ) -> Option<String> {
        let path = service
            .and_then(|s| s.entry(path))
            .map_or(path, |entry| entry.path.as_str());
        if reserved(path) || path.len() > MAX_LINK {
            return None;
        }
        let mut url = self.opts.origin_base.clone();
        url.extend(utf8_percent_encode(path.trim_start_matches('/'), PATH));
        if let Some(query) = query {
            url.push('?');
            url.push_str(query);
        }
        if let Some(fragment) = fragment {
            url.push('#');
            url.extend(utf8_percent_encode(&fragment, COMPONENT));
        }
        Some(url)
    }

    // URL 由空白结束，尾部逗号分隔无描述符的候选。data: 内部的逗号属于 URL。
    pub fn srcset(
        &self,
        mut input: &str,
        service: &ContentService,
    ) -> Result<Option<String>, &'static str> {
        let mut out = String::new();
        while !input.is_empty() {
            input = input.trim_start_matches(|c: char| c == ',' || c.is_ascii_whitespace());
            let end = input
                .find(|c: char| c.is_ascii_whitespace())
                .unwrap_or(input.len());
            let (token, rest) = input.split_at(end);
            let (desc, rest) = if token.ends_with(',') {
                ("", rest)
            } else {
                rest.split_once(',').unwrap_or((rest, ""))
            };
            input = rest;
            let desc = desc.trim_ascii();
            let href = token.trim_end_matches(',');
            if href.is_empty()
                || !desc.bytes().all(|c| {
                    c.is_ascii_whitespace() || c.is_ascii_digit() || b".+-eExwh".contains(&c)
                })
            {
                continue;
            }
            if let Some(url) = self.url(href, Usage::Resource, Some(service)) {
                let cost = url.len() + desc.len() + 3;
                // 短候选可能反复展开同一个很长的基准目录，不能等整条属性拼好才检查。
                if cost > 2 * 1024 * 1024 - out.len() {
                    return Err("srcset 输出超过上限");
                }
                self.budget.charge(cost)?;
                if !out.is_empty() {
                    out.push_str(", ");
                }
                out.push_str(&url);
                if !desc.is_empty() {
                    out.push(' ');
                    out.push_str(desc);
                }
            }
        }
        Ok((!out.is_empty()).then_some(out))
    }
}
