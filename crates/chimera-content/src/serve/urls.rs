//! 将通过分类的 URL 编码为内容服务地址。
use super::{
    ContentService, ServeOptions,
    policy::{Usage, classify},
    reserved,
    rewrite::Budget,
};
use crate::path::{LinkTarget, MAX_LINK};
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

pub(super) struct Links {
    pub opts: ServeOptions,
    pub base: String,
    pub origin: Url,
    pub budget: Budget,
    pub css_base_cost: usize,
}

impl Links {
    pub fn new(opts: &ServeOptions, path: &str) -> Option<Self> {
        if path.len() > MAX_LINK || opts.origin_base.len() > MAX_LINK {
            return None;
        }
        // normalize 会收集目录分段并拼接路径；预估分段向量扩容、拼接与路径查找的开销。
        let dir = path.rsplit_once('/').map_or("", |(dir, _)| dir);
        let parts = dir.split('/').filter(|part| !part.is_empty()).count();
        let css_base_cost = parts * 2 * size_of::<&str>() + 4 * dir.len();
        Some(Self {
            css_base_cost,
            opts: opts.clone(),
            base: path.into(),
            origin: Url::parse(&opts.origin_base).ok()?,
            budget: Budget::new(2 * super::MAX_BODY),
        })
    }

    pub fn url(
        &self,
        href: &str,
        usage: Usage,
        service: Option<&ContentService>,
    ) -> Option<String> {
        let (href, target) = classify(&self.opts, &self.origin, &self.base, href, usage).ok()?;
        match target {
            LinkTarget::Internal { path, fragment } => {
                let query = href.split('#').next()?.split_once('?').map(|(_, q)| q);
                self.internal(&path, query, fragment, service)
            }
            LinkTarget::OtherBook {
                file,
                raw_path,
                raw_fragment,
            } => {
                let mut url = format!(
                    "{}?file={}&path={}",
                    self.opts.reserved_url("open-book"),
                    component(&file),
                    component(&raw_path)
                );
                // path、fragment 都以原文的 UTF-8 字节做查询参数转义。接收端先用
                // URLSearchParams 还原一次，再以目标书编码分别调用
                // resolve_other_book_path / decode_fragment，不能用浏览器 hash 中转。
                if let Some(f) = raw_fragment {
                    url.push_str("&fragment=");
                    url.push_str(&component(&f));
                }
                Some(url)
            }
            LinkTarget::External(s) | LinkTarget::Mailto(s) => Some(s),
            LinkTarget::Script if service.is_some() => Some(href.into()),
            _ => None,
        }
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
