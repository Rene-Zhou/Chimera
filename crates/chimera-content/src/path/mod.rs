//! 链接解析与路径索引。对应 `docs/CHM_COMPAT.md` 的 C2（跨书链接）与 C3（路径容错）。
//!
//! **实现归属：WP1.3**。

use std::collections::HashMap;

use chimera_chm::ContainerRead;
use chimera_chm::encoding::Encoding;

/// 一个 `href`/`src` 解析后的目标。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkTarget {
    /// 本书内的页面或资源。`path` 已规范化（以 `/` 开头、正斜杠、`%xx` 已解码、`.`/`..` 已消解），
    /// 但**未**做大小写归一（实际条目由 [`PathIndex::lookup`] 查找）。
    Internal {
        /// 规范化路径。
        path: String,
        /// 锚点（不含 `#`）。
        fragment: Option<String>,
    },
    /// 其他 CHM 中的页面：来自 `ms-its:`、`mk:@MSITStore:`、`its:`。
    ///
    /// 目标书内的路径**保持链接中的原样**（未做百分号解码，也未规范化分隔符）：`%xx` 解码出的字节
    /// 属于目标书的编码，而 GBK/Big5/Shift_JIS 双字节字符的尾字节可能是 `0x5C`（`\`），
    /// 在解码前规范化分隔符会把字符拆坏。目标书打开后，用 [`resolve_other_book_path`] 得到路径。
    OtherBook {
        /// 链接中写的 CHM 文件名或路径（按当前书的路径编码解码；可能是相对路径或绝对 Windows 路径）。
        file: String,
        /// `::` 之后、`#` 与 `?` 之前的原始路径文本（可能为空，表示目标书的默认页）。
        raw_path: String,
        /// 链接中 `#` 之后的原文，未做百分号解码。调用方打开目标书后，用目标书的编码调用 [`decode_fragment`]。
        raw_fragment: Option<String>,
    },
    /// 外部链接（`http:`、`https:`、`ftp:`）。由主界面确认后用系统浏览器打开。
    External(String),
    /// `mailto:` 链接。
    Mailto(String),
    /// `javascript:` 链接（交给页面自身处理，不导航）。
    Script,
    /// 无法识别的 scheme 或格式错误，保留原文。
    Unsupported(String),
}

/// 解析页面 `base_path`（本书内规范化路径）中出现的 `href`。
///
/// `path_encoding` 是本书**内部路径**使用的编码：`%xx` 解码出的字节先按 UTF-8 解释，
/// 不合法时按它解码（通常为 `chimera_chm::encoding::encoding_for_lcid(container.header_lcid())`）。
///
/// 需要处理：相对路径、`./`、`../`（不得越过根）、反斜杠、`%xx`、仅有 `#frag` 的页内链接、
/// `ms-its:file.chm::/p.htm#x`、`mk:@MSITStore:C:\a\b.chm::/p.htm`、`its:`，以及 scheme 的大小写变体。
pub fn resolve_link(base_path: &str, href: &str, path_encoding: &'static Encoding) -> LinkTarget {
    parse(base_path, href.trim(), path_encoding)
        .unwrap_or_else(|| LinkTarget::Unsupported(href.to_owned()))
}

// 只约束需要解析的链接；容器本身另有目录总量限制。
pub(crate) const MAX_LINK: usize = 64 * 1024;

fn parse(base: &str, href: &str, enc: &'static Encoding) -> Option<LinkTarget> {
    if href.len() > MAX_LINK || base.len() > MAX_LINK || href.contains('\0') {
        return None;
    }
    for prefix in ["ms-its:", "mk:@msitstore:", "its:"] {
        if let Some((scheme, rest)) = href.split_at_checked(prefix.len())
            && scheme.eq_ignore_ascii_case(prefix)
        {
            let (target, raw_fragment) = split_target(rest);
            let (file, raw_path) = target.split_once("::").unwrap_or((target, ""));
            if file.is_empty() {
                if !target.starts_with("::") {
                    return None;
                }
                return Some(LinkTarget::Internal {
                    path: resolve_other_book_path(raw_path, enc)?,
                    fragment: raw_fragment.map(|f| decode_fragment(f, enc)),
                });
            }
            let file = decode_segments(file, enc).replace('\\', "/");
            if file.contains('\0')
                || !file
                    .rsplit_once('.')
                    .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("chm"))
            {
                return None;
            }
            return Some(LinkTarget::OtherBook {
                file,
                raw_path: raw_path.to_owned(),
                raw_fragment: raw_fragment.map(str::to_owned),
            });
        }
    }
    if href.starts_with("//") {
        return Some(LinkTarget::External(href.to_owned()));
    }
    if let Some((scheme, _)) = href.split_once(':')
        && scheme
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphabetic)
        && scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+.-".contains(&b))
    {
        return match scheme.to_ascii_lowercase().as_str() {
            "http" | "https" | "ftp" => Some(LinkTarget::External(href.to_owned())),
            "mailto" => Some(LinkTarget::Mailto(href.to_owned())),
            "javascript" => Some(LinkTarget::Script),
            _ => None,
        };
    }
    let (raw, fragment) = split_target(href);
    let fragment = fragment.map(|f| decode_fragment(f, enc));
    let path = if raw.is_empty() {
        base.to_owned()
    } else {
        let dir = base.rsplit_once('/').map_or("", |(dir, _)| dir);
        normalize(dir, &decode_segments(raw, enc))?
    };
    Some(LinkTarget::Internal { path, fragment })
}

fn split_target(href: &str) -> (&str, Option<&str>) {
    let (path, fragment) = href
        .split_once('#')
        .map_or((href, None), |(p, f)| (p, Some(f)));
    (
        path.split_once('?').map_or(path, |(p, _)| p),
        fragment.filter(|f| !f.is_empty()),
    )
}

/// 解码不含 # 的原始锚点。跨书时由调用方打开目标书后，传入目标书的路径编码。
/// 每串连续的百分号转义独立尝试 UTF-8，失败时回退到 path_encoding。
pub fn decode_fragment(raw: &str, path_encoding: &'static Encoding) -> String {
    decode_segments(raw, path_encoding)
}

// 只把连续的 %xx 放在一起判断编码。字面字符（包括非 ASCII）已经是 Unicode。
fn decode_segments(mut raw: &str, enc: &'static Encoding) -> String {
    let mut decoded = String::with_capacity(raw.len());
    let mut bytes = Vec::new();
    while let Some(start) = raw.find('%') {
        decoded.push_str(&raw[..start]);
        raw = &raw[start..];
        bytes.clear();
        while let [b'%', hi, lo, ..] = raw.as_bytes()
            && let Some(h) = char::from(*hi).to_digit(16)
            && let Some(l) = char::from(*lo).to_digit(16)
        {
            bytes.push((h * 16 + l) as u8);
            raw = &raw[3..];
        }
        if bytes.is_empty() {
            decoded.push('%');
            raw = &raw[1..];
        } else {
            let s = decode_path_bytes(&bytes, enc);
            // 仅在末尾可能缺字节时试补一个字面 ASCII。分隔符仍是边界，
            // 例如 GBK 的「乗」需要写成 %81%5C，而「丄」可以写成 %81A。
            if let Some(prefix) = s.strip_suffix(char::REPLACEMENT_CHARACTER)
                && std::str::from_utf8(&bytes).is_err()
                && let Some(&tail) = raw.as_bytes().first()
                && tail.is_ascii()
                && !matches!(tail, b'/' | b'\\')
            {
                bytes.push(tail);
                let (completed, _) = enc.decode_without_bom_handling(&bytes);
                // 只检查末尾是否补全，前面另有坏字节时仍保留其替换字符。
                if let Some(last) = completed.strip_prefix(prefix)
                    && !last.starts_with(char::REPLACEMENT_CHARACTER)
                {
                    decoded.push_str(&completed);
                    raw = &raw[1..];
                    continue;
                }
            }
            decoded.push_str(&s);
        }
    }
    decoded.push_str(raw);
    decoded
}

// 基准目录已解码，不再解释其中的 %。双字节字符已完整解码，此时才处理转义的分隔符。
fn normalize(dir: &str, decoded: &str) -> Option<String> {
    let mut parts = Vec::new();
    if !decoded.starts_with(['/', '\\']) {
        parts.extend(dir.split('/').filter(|part| !part.is_empty()));
    }
    for part in decoded.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            _ if part.contains('\0') => return None,
            _ => parts.push(part),
        }
    }
    let mut path = String::from("/");
    path.push_str(&parts.join("/"));
    if !parts.is_empty() && decoded.ends_with(['/', '\\']) {
        path.push('/');
    }
    Some(path)
}

/// 把路径字节解码为字符串：先按 UTF-8，不合法时按 `path_encoding`。
pub fn decode_path_bytes(bytes: &[u8], path_encoding: &'static Encoding) -> String {
    std::str::from_utf8(bytes).map_or_else(
        |_| {
            path_encoding
                .decode_without_bom_handling(bytes)
                .0
                .into_owned()
        },
        str::to_owned,
    )
}

/// 按目标书的路径编码解析 [`LinkTarget::OtherBook`] 的 `raw_path`：只在链接中**字面出现**的
/// `/`、`\` 处分段，按连续转义串分别解码，最后消解 `.`/`..`。
/// 返回以 `/` 开头的规范化路径；越过根目录等无效路径返回 `None`；空路径返回 `Some("/")`。
///
/// 回归用例：`resolve_other_book_path("/%81%5C.htm", GBK)` 必须得到 `/乗.htm`（「乗」的 GBK 尾字节为 `0x5C`）。
pub fn resolve_other_book_path(raw_path: &str, path_encoding: &'static Encoding) -> Option<String> {
    if raw_path.len() > MAX_LINK {
        return None;
    }
    normalize("", &decode_segments(raw_path, path_encoding))
}

/// 大小写不敏感、容错的路径索引。由书的非目录条目构建一次，之后只读。
#[derive(Debug, Default)]
pub struct PathIndex {
    exact: HashMap<String, Matches>,
    folded: HashMap<String, Matches>,
}

#[derive(Debug)]
struct Matches {
    first: usize,
    ambiguous: bool,
}

impl PathIndex {
    /// 由容器的非目录条目构建（下标即 [`ContainerRead::entries`] 中的位置）。
    /// 多个条目的大小写不敏感键冲突时，保留下标最小者（大小写不敏感查找只返回它）。
    pub fn build(container: &dyn ContainerRead) -> Self {
        let mut result = Self::default();
        for (i, entry) in container.entries().iter().enumerate() {
            if entry.is_dir() {
                continue;
            }
            result.insert(&entry.path, i);
        }
        result
    }

    fn insert(&mut self, path: &str, first: usize) {
        for (map, key) in [
            (&mut self.exact, path.to_owned()),
            (&mut self.folded, fold(path)),
        ] {
            map.entry(key)
                .and_modify(|m| m.ambiguous = true)
                .or_insert(Matches {
                    first,
                    ambiguous: false,
                });
        }
    }

    fn matches(&self, path: &str) -> Option<&Matches> {
        self.exact
            .get(path)
            .or_else(|| self.folded.get(&fold(path)))
    }

    /// 查找 [`LinkTarget::Internal`] 的 `path` 对应的条目下标。先精确匹配，再做大小写不敏感匹配
    /// （Unicode 简单大小写折叠）。
    pub fn lookup(&self, path: &str) -> Option<usize> {
        self.matches(path).map(|m| m.first)
    }

    /// 与 [`Self::lookup`] 一样先精确匹配，只有无精确条目时才做 Unicode 简单大小写折叠。
    /// 返回该优先级下唯一条目的下标。缺失或有多个候选时返回 `None`。
    pub fn lookup_unique(&self, path: &str) -> Option<usize> {
        self.matches(path).filter(|m| !m.ambiguous).map(|m| m.first)
    }
}

fn fold(path: &str) -> String {
    if path.is_ascii() {
        return path.to_ascii_lowercase();
    }
    path.chars()
        .map(|c| {
            unicode_case_mapping::case_folded(c)
                .and_then(|code| char::from_u32(code.get()))
                .unwrap_or(c)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unique_lookup_checks_only_the_best_matching_key() {
        let mut index = PathIndex::default();
        for (i, path) in ["/ςa", "/σa", "/Σa", "/Σa", "/ß", "/aa", "/Aa"]
            .iter()
            .enumerate()
        {
            index.insert(path, i);
        }
        assert_eq!(index.lookup_unique("/ςa"), Some(0));
        assert_eq!(index.lookup_unique("/σa"), Some(1));
        assert_eq!(index.lookup_unique("/Σa"), None); // 精确键也重复
        assert_eq!(index.lookup_unique("/ΣA"), None);
        assert_eq!(index.lookup_unique("/AA"), None);
        assert_eq!(index.lookup_unique("/Aa"), Some(6));
        assert_eq!(index.lookup_unique("/ẞ"), Some(4));
        assert_eq!(index.lookup_unique("/ss"), None);
        assert_eq!(index.lookup("/Σa"), Some(2));
        assert_eq!(index.lookup("/ΣA"), Some(0));
    }
}
