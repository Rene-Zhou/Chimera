//! 临时实现，WP1.7 将替换为 `chimera_content::path` 与 `chimera_chm::sitemap`。

use std::borrow::Cow;
use std::collections::HashMap;

use chimera_chm::ContainerRead;
use chimera_chm::encoding::Encoding;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum LinkTarget {
    Internal {
        path: String,
        fragment: Option<String>,
    },
    /// 跨书链接。`raw_path` 保持链接中的原样（未做百分号解码、未规范化分隔符）：
    /// `%xx` 解码出的字节属于目标书的编码，GBK/Big5/Shift_JIS 的尾字节可能是 `0x5C`（`\`），
    /// 必须先按目标书编码解码成 Unicode 再规范化分隔符，见 [`decode_other_book_path`]。
    OtherBook {
        file: String,
        raw_path: String,
        fragment: Option<Vec<u8>>,
    },
    External,
    Mailto,
    Script,
    Unsupported,
    InvalidPath,
}

pub(crate) fn resolve_link(base: &str, href: &str, encoding: &'static Encoding) -> LinkTarget {
    let href = href.trim();
    for scheme in ["ms-its:", "mk:@msitstore:", "its:"] {
        if let Some(rest) = href
            .get(..scheme.len())
            .filter(|prefix| prefix.eq_ignore_ascii_case(scheme))
            .map(|_| &href[scheme.len()..])
        {
            return resolve_chm(rest, encoding);
        }
    }

    if href.starts_with("//") {
        return LinkTarget::External;
    }
    if let Some((scheme, _)) = href.split_once(':')
        && is_scheme(scheme)
    {
        return match scheme.to_ascii_lowercase().as_str() {
            "http" | "https" | "ftp" => LinkTarget::External,
            "mailto" => LinkTarget::Mailto,
            "javascript" => LinkTarget::Script,
            _ => LinkTarget::Unsupported,
        };
    }
    resolve_internal(base, href, encoding)
}

fn is_scheme(value: &str) -> bool {
    value
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphabetic)
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"+.-".contains(&byte))
}

fn resolve_chm(rest: &str, encoding: &'static Encoding) -> LinkTarget {
    let (file, target) = rest.split_once("::").unwrap_or((rest, ""));
    if file.is_empty() {
        return resolve_internal("/", target, encoding);
    }
    let file = decode_link_path(file, encoding);
    if !file
        .get(file.len().saturating_sub(4)..)
        .is_some_and(|ext| ext.eq_ignore_ascii_case(".chm"))
    {
        return LinkTarget::InvalidPath;
    }
    let (path, fragment) = split_target(target);
    LinkTarget::OtherBook {
        file,
        raw_path: path.to_owned(),
        fragment: fragment.map(percent_decode),
    }
}

/// 按目标书的路径编码解析跨书链接的路径：只在链接里**字面出现**的 `/`、`\` 处分段，
/// 每段单独百分号解码并按 `encoding` 解码，最后消解 `.`/`..`。越过根目录时返回 `None`。
pub(crate) fn decode_other_book_path(
    raw_path: &str,
    encoding: &'static Encoding,
) -> Option<String> {
    let decoded = decode_link_path(raw_path, encoding);
    let segments = normalized_segments(b"", decoded.as_bytes())?;
    Some(decode_path_bytes(
        &with_root(&segments, decoded.as_bytes()),
        encoding,
    ))
}

fn resolve_internal(base: &str, href: &str, encoding: &'static Encoding) -> LinkTarget {
    let (path, fragment) = split_target(href);
    let fragment = fragment.map(|fragment| decode_path_bytes(&percent_decode(fragment), encoding));
    if path.is_empty() {
        return LinkTarget::Internal {
            path: base.to_owned(),
            fragment,
        };
    }
    // 先单独解码新路径，保留已解码的 Unicode 基准路径。
    let path = decode_link_path(path, encoding);
    let base_dir = base.rsplit_once('/').map_or("", |(dir, _)| dir);
    let Some(segments) = normalized_segments(base_dir.as_bytes(), path.as_bytes()) else {
        return LinkTarget::InvalidPath;
    };
    let path = decode_path_bytes(&with_root(&segments, path.as_bytes()), encoding);
    LinkTarget::Internal { path, fragment }
}

fn split_target(value: &str) -> (&str, Option<&str>) {
    let (path, fragment) = value
        .split_once('#')
        .map_or((value, None), |(path, fragment)| (path, Some(fragment)));
    let path = path.split_once('?').map_or(path, |(path, _)| path);
    (path, fragment.filter(|fragment| !fragment.is_empty()))
}

fn normalized_segments<'a>(base: &'a [u8], path: &'a [u8]) -> Option<Vec<&'a [u8]>> {
    let slash = |byte: &u8| matches!(byte, b'/' | b'\\');
    let mut segments = Vec::new();
    if !path.first().is_some_and(slash) {
        segments.extend(base.split(slash).filter(|part| !part.is_empty()));
    }
    for part in path.split(slash) {
        match part {
            b"" | b"." => {}
            b".." => {
                segments.pop()?;
            }
            part if part.contains(&0) => return None,
            part => segments.push(part),
        }
    }
    Some(segments)
}

fn with_root(segments: &[&[u8]], original: &[u8]) -> Vec<u8> {
    let mut path = vec![b'/'];
    path.extend(segments.join(&b'/'));
    if !segments.is_empty()
        && original
            .last()
            .is_some_and(|byte| matches!(byte, b'/' | b'\\'))
    {
        path.push(b'/');
    }
    path
}

fn decode_link_path(value: &str, encoding: &'static Encoding) -> String {
    value
        .split(['/', '\\'])
        .map(|segment| decode_path_bytes(&percent_decode(segment), encoding))
        .collect::<Vec<_>>()
        .join("/")
}

pub(crate) fn decode_path_bytes(bytes: &[u8], encoding: &'static Encoding) -> String {
    std::str::from_utf8(bytes)
        .map_or_else(
            |_| encoding.decode_without_bom_handling(bytes).0,
            Cow::Borrowed,
        )
        .into_owned()
}

fn percent_decode(value: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(value.len());
    let mut rest = value.as_bytes();
    while let Some((&first, tail)) = rest.split_first() {
        if let [b'%', high, low, remaining @ ..] = rest
            && let (Some(high), Some(low)) = (hex(*high), hex(*low))
        {
            bytes.push((high << 4) | low);
            rest = remaining;
        } else {
            bytes.push(first);
            rest = tail;
        }
    }
    bytes
}

fn hex(value: u8) -> Option<u8> {
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        b'A'..=b'F' => Some(value - b'A' + 10),
        _ => None,
    }
}

pub(crate) struct PathIndex {
    exact: HashMap<String, usize>,
    folded: HashMap<String, usize>,
}

impl PathIndex {
    pub(crate) fn build(container: &dyn ContainerRead) -> Self {
        let mut exact = HashMap::new();
        let mut folded = HashMap::new();
        for (index, entry) in container.entries().iter().enumerate() {
            if !entry.is_dir() {
                exact.entry(entry.path.clone()).or_insert(index);
                folded.entry(entry.path.to_lowercase()).or_insert(index);
            }
        }
        Self { exact, folded }
    }

    pub(crate) fn lookup(&self, path: &str) -> Option<(usize, bool)> {
        self.exact
            .get(path)
            .map(|&index| (index, false))
            .or_else(|| {
                self.folded
                    .get(&path.to_lowercase())
                    .map(|&index| (index, true))
            })
    }
}

#[cfg(test)]
#[path = "path_tests.rs"]
mod tests;
