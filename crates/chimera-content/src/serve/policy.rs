//! HTML、CSS 与离线验收共用的属性解码和链接分类。
use super::ServeOptions;
use crate::path::{LinkTarget, MAX_LINK, decode_fragment, resolve_link, resolve_other_book_path};
use lol_html::html_content::Element;
use std::borrow::Cow;
use url::Url;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Usage {
    Resource,
    Navigation,
    LocalOnly,
    Control,
    Css,
}

pub(super) fn usage(el: &Element<'_, '_>, name: &str) -> Usage {
    match (el.tag_name().as_str(), name) {
        ("frame" | "iframe", "src") => Usage::LocalOnly,
        ("a" | "area", "href" | "xlink:href")
        | (_, "action" | "formaction" | "cite" | "longdesc") => Usage::Navigation,
        ("link", "href")
            if attribute(el, "rel").is_some_and(|rel| {
                rel.split_ascii_whitespace().any(|v| {
                    matches!(
                        v.to_ascii_lowercase().as_str(),
                        "stylesheet" | "icon" | "preload" | "modulepreload"
                    )
                })
            }) =>
        {
            Usage::Resource
        }
        ("base" | "link", "href") | (_, "usemap" | "profile") => Usage::LocalOnly,
        _ => Usage::Resource,
    }
}

pub(super) fn attribute(el: &Element<'_, '_>, name: &str) -> Option<String> {
    let raw = el.get_attribute(name)?;
    if raw.len() > MAX_LINK {
        return None;
    }
    decode_attribute(raw)
}

pub(super) fn reserved(path: &str) -> bool {
    path.trim_start_matches('/')
        .split('/')
        .next()
        .is_some_and(|first| first.eq_ignore_ascii_case("_chimera"))
}

// 被删除的站外地址不进入书内链接分母。
#[derive(Debug, PartialEq)]
pub(super) enum Removed {
    Local,
    External,
}

pub(super) fn classify<'a>(
    opts: &ServeOptions,
    origin: &Url,
    base: &str,
    href: &'a str,
    usage: Usage,
) -> Result<(Cow<'a, str>, LinkTarget), Removed> {
    // 与 resolve_link 的 trim 保持一致，避免前导 Unicode 空白令绝对地址
    // 跳过归属校验，在相对路径分支被重新识别成外链。
    let href = href.trim_matches(|c: char| c <= ' ' || c.is_whitespace());
    if href.len() > MAX_LINK || href.contains('\0') {
        return Err(Removed::Local);
    }
    // 与浏览器一致，URL 中的制表符和换行不参与 scheme、主机或路径解析。
    let href = if href.contains(['\t', '\n', '\r']) {
        Cow::Owned(href.replace(['\t', '\n', '\r'], ""))
    } else {
        Cow::Borrowed(href)
    };
    let scheme = href.split_once(':').map(|(s, _)| s).unwrap_or_default();
    if scheme.eq_ignore_ascii_case("data") {
        return matches!(usage, Usage::Resource | Usage::Css)
            .then(|| (href.clone(), LinkTarget::External(href.into_owned())))
            .ok_or(Removed::Local);
    }
    let absolute_form = matches!(href.as_bytes(), [b'/' | b'\\', b'/' | b'\\', ..])
        || ["http", "https", "chm", origin.scheme()]
            .iter()
            .any(|s| scheme.eq_ignore_ascii_case(s));
    let target = if absolute_form {
        absolute(opts, origin, &href).ok_or(Removed::Local)?
    } else {
        resolve_link(base, &href, opts.path_encoding)
    };
    let allowed = match &target {
        LinkTarget::Internal { path, .. } => path.len() <= MAX_LINK && !reserved(path),
        LinkTarget::OtherBook { .. } => matches!(usage, Usage::Navigation | Usage::Control),
        LinkTarget::Mailto(_) => usage == Usage::Navigation,
        LinkTarget::External(_) => absolute_form && matches!(usage, Usage::Navigation | Usage::Css),
        LinkTarget::Script => !matches!(usage, Usage::Control | Usage::Css),
        LinkTarget::Unsupported(_) => false,
    };
    if allowed {
        Ok((href, target))
    } else if matches!(
        target,
        LinkTarget::External(_) | LinkTarget::Mailto(_) | LinkTarget::Script
    ) {
        Err(Removed::External)
    } else {
        Err(Removed::Local)
    }
}

fn absolute(opts: &ServeOptions, base: &Url, href: &str) -> Option<LinkTarget> {
    // URL 解析器处理 userinfo、端口、主机转义和点段，只用解析结果校验归属。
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
    let is_current = |book: &str| book == opts.book.as_str() || book == id;
    let prefix = if host.eq_ignore_ascii_case("chm.localhost")
        && (matches!(url.scheme(), "http" | "https") || href.starts_with("//"))
    {
        let book = url.path().strip_prefix('/')?.split('/').next()?;
        if !is_current(book) {
            return None;
        }
        book
    } else if url.scheme() == "chm" {
        if !is_current(host) {
            return None;
        }
        ""
    } else if same_host && base.scheme() != "chm" {
        url.path().strip_prefix(base.path())?;
        base.path().trim_matches('/')
    } else {
        return matches!(url.scheme(), "http" | "https").then(|| LinkTarget::External(href.into()));
    };

    // Url::path()/fragment() 已把字面 Unicode 与相邻的旧编码 %xx 合并。
    // 从原文剥离 authority 和已校验的整段书前缀，在书内单独解码和消解点段。
    let (address, fragment) = href
        .split_once('#')
        .map_or((href, None), |(p, f)| (p, Some(f)));
    let address = address.split('?').next()?.replace('\\', "/");
    let authority = if address.starts_with("//") {
        &address
    } else {
        address.split_once(':')?.1
    };
    let raw = authority
        .strip_prefix("//")?
        .split_once('/')
        .map_or("", |(_, p)| p);
    let raw = if prefix.is_empty() {
        raw
    } else if raw == prefix {
        ""
    } else {
        raw.strip_prefix(prefix)?.strip_prefix('/')?
    };
    let enc = opts.path_encoding;
    Some(LinkTarget::Internal {
        path: resolve_other_book_path(raw, enc)?,
        fragment: fragment.map(|f| decode_fragment(f, enc)),
    })
}

// 让 HTML 分词器在属性上下文恰好解码一次，包括无分号引用和命名引用的后继字符规则。
fn decode_attribute(raw: String) -> Option<String> {
    if !raw.contains('&') {
        return Some(raw);
    }
    let tag = format!(r#"<x a="{}">"#, raw.replace('"', "&#34;"));
    for token in html5gum::Tokenizer::new(tag.as_str()) {
        if let html5gum::Token::StartTag(tag) = token.ok()? {
            return String::from_utf8(tag.attributes.get(b"a".as_slice())?.to_vec()).ok();
        }
    }
    None
}
