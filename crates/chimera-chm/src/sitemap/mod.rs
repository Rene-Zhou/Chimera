//! `.hhc`（目录）与 `.hhk`（索引）的 sitemap 格式容错解析。
//!
//! **实现归属：WP1.2**。移植 v1 的 `CHMSitemapParser` 及其测试
//! （`Sources/ChimeraCore/CHMSitemapParser.swift`，含 `.hhk` 双 Name 处理）。
//!
//! sitemap 是 `<UL><LI><OBJECT type="text/sitemap"><param name=".." value=".."></OBJECT>` 的嵌套结构，
//! 真实文件常有未闭合标签、大小写混用、属性无引号等问题，解析必须容错且不得 panic。

use crate::encoding::{Encoding, decode, detect_page_encoding, html};
use crate::meta::MAX_TOC_NODES;

/// 解析结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sitemap {
    /// 全局属性（`<OBJECT type="text/site properties">` 中的 param），按出现顺序。
    pub properties: Vec<(String, String)>,
    /// 顶层条目。
    pub items: Vec<SitemapItem>,
    /// 实际采用的文本 sitemap 条目路径（容器中的规范化路径，如 `/guide/contents.hhc`）。
    /// 条目中相对的 `Local` 应以该文件所在目录为基准解析。来自二进制目录（`#TOCIDX`）或
    /// `#TOPICS` 回退时为 `None`（这些来源中的路径相对书根）。由 [`crate::Chm::toc`] /
    /// [`crate::Chm::index`] 填写，[`parse_sitemap`] 本身不知道来源，总是 `None`。
    pub source: Option<String>,
}

/// 一个目录或索引条目。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SitemapItem {
    /// 显示名称。有多个 `Name` 时取最适合显示的一个（v1 规则：避开 `书\章\词条` 形态的层级别名）。
    pub name: String,
    /// 全部 `Name` 参数，按出现顺序（`.hhk` 常有多个）。
    pub names: Vec<String>,
    /// `Local` 参数：书内路径，可能带 `#fragment`，原样保留（不做规范化）。
    pub local: Option<String>,
    /// `URL` 参数（少见；可能是 `ms-its:` 等跨书链接）。
    pub url: Option<String>,
    /// `Merge` 参数（合并其他 CHM 的目录）。
    pub merge: Option<String>,
    /// `See Also` 参数（索引中的"参见"）。
    pub see_also: Option<String>,
    /// `ImageNumber` 参数。
    pub image_number: Option<u32>,
    /// 其余全部参数（名称保持原样），按出现顺序。
    pub params: Vec<(String, String)>,
    /// 子条目。
    pub children: Vec<SitemapItem>,
}

pub(crate) const MAX_SITEMAP_BYTES: usize = 32 * 1024 * 1024;
const MAX_DEPTH: usize = 128;
const MAX_PARAMS: usize = 500_000;

/// 解析 sitemap 字节。`fallback` 为没有声明 charset 时使用的编码（通常是书的默认编码）。
/// 忽略没有显示名称和导航目标的条目，其有效子条目提升到上一层。
/// 在深度或条目预算耗尽时保留已经解析出的节点。超过字节预算的输入返回空目录。
pub fn parse_sitemap(bytes: &[u8], fallback: &'static Encoding) -> Sitemap {
    if bytes.len() > MAX_SITEMAP_BYTES {
        return Sitemap::default();
    }

    let text = decode(bytes, detect_page_encoding(bytes, fallback));
    let mut sitemap = Sitemap::default();
    let mut levels = vec![Level::default()];
    let mut pending = PendingItem::default();
    let mut site_properties = false;
    let mut item_count = 0;
    let mut param_count = 0;

    for tag in html::tags(text.as_bytes()) {
        if !tag.closing && tag.name.eq_ignore_ascii_case(b"param") {
            let (Some(name), Some(value)) = (tag.attribute(b"name"), tag.attribute(b"value"))
            else {
                continue;
            };
            let (Ok(name), Ok(value)) = (std::str::from_utf8(name), std::str::from_utf8(value))
            else {
                continue;
            };
            if param_count == MAX_PARAMS {
                break;
            }
            param_count += 1;
            let value = decode_entities(value);
            if site_properties {
                sitemap.properties.push((name.to_owned(), value));
            } else {
                pending.add(name, value);
            }
            continue;
        }

        let list = tag.name.eq_ignore_ascii_case(b"ul");
        let object = tag.name.eq_ignore_ascii_case(b"object");
        let item_start = !tag.closing && tag.name.eq_ignore_ascii_case(b"li");
        if list || object || item_start {
            if let Some(item) = std::mem::take(&mut pending).finish() {
                if let Some(level) = levels.last_mut() {
                    level.items.push(item);
                    level.attach_children = true;
                }
                item_count += 1;
                if item_count == MAX_TOC_NODES {
                    break;
                }
            }
            site_properties = object
                && !tag.closing
                && tag.attribute(b"type").is_some_and(|kind| {
                    kind.trim_ascii()
                        .eq_ignore_ascii_case(b"text/site properties")
                });
            if (item_start || (object && !tag.closing && !site_properties))
                && let Some(level) = levels.last_mut()
            {
                level.attach_children = false;
            }
        }
        if list {
            if tag.closing {
                close_level(&mut levels);
            } else if levels.len() == MAX_DEPTH {
                break;
            } else {
                levels.push(Level::default());
            }
        }
    }

    if let Some(item) = pending.finish()
        && let Some(level) = levels.last_mut()
    {
        level.items.push(item);
    }
    while levels.len() > 1 {
        close_level(&mut levels);
    }
    sitemap.items = levels.pop().unwrap_or_default().items;
    sitemap
}

#[derive(Default)]
struct Level {
    items: Vec<SitemapItem>,
    attach_children: bool,
}

fn close_level(levels: &mut Vec<Level>) {
    if levels.len() > 1
        && let Some(level) = levels.pop()
        && let Some(parent) = levels.last_mut()
    {
        // HTML Help encodes a node's children with a list after that node's object.
        if parent.attach_children
            && let Some(item) = parent.items.last_mut()
        {
            item.children.extend(level.items);
        } else {
            // 空的父条目被忽略时，该列表提升到父层，保持原有条目顺序。
            parent.items.extend(level.items);
        }
    }
}

#[derive(Default)]
struct PendingItem {
    item: SitemapItem,
    keyword: Option<String>,
}

impl PendingItem {
    fn add(&mut self, name: &str, value: String) {
        match name.to_ascii_lowercase().as_str() {
            "name" => self.item.names.push(value),
            "keyword" => self.keyword = Some(value),
            "local" if self.item.local.is_none() => self.item.local = Some(value),
            "url" if self.item.url.is_none() => self.item.url = Some(value),
            "merge" if self.item.merge.is_none() => self.item.merge = Some(value),
            "see also" if self.item.see_also.is_none() => self.item.see_also = Some(value),
            "imagenumber" if self.item.image_number.is_none() => {
                if let Ok(number) = value.trim().parse() {
                    self.item.image_number = Some(number);
                } else {
                    self.item.params.push((name.to_owned(), value));
                }
            }
            // Retain additional Local targets and other repeated parameters in source order.
            _ => self.item.params.push((name.to_owned(), value)),
        }
    }

    fn finish(mut self) -> Option<SitemapItem> {
        self.item.name = self
            .keyword
            .filter(|value| !value.trim().is_empty())
            .or_else(|| {
                let mut names = self
                    .item
                    .names
                    .iter()
                    .filter(|name| !name.trim().is_empty());
                let first = names.next()?;
                std::iter::once(first)
                    .chain(names)
                    .find(|name| !name.contains('\\'))
                    .or(Some(first))
                    .cloned()
            })
            .unwrap_or_default();

        if !self.item.name.is_empty() {
            return Some(self.item);
        }
        let targets = [
            &self.item.local,
            &self.item.url,
            &self.item.merge,
            &self.item.see_also,
        ];
        let has_target = targets
            .into_iter()
            .flatten()
            .any(|value| !value.trim().is_empty())
            || self.item.params.iter().any(|(name, value)| {
                !value.trim().is_empty()
                    && ["local", "url", "merge", "see also"]
                        .iter()
                        .any(|target| name.eq_ignore_ascii_case(target))
            });
        has_target.then_some(self.item)
    }
}

fn decode_entities(mut text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    while let Some(amp) = text.find('&') {
        output.push_str(&text[..amp]);
        let rest = &text[amp + 1..];
        let entity = rest
            .as_bytes()
            .iter()
            .take(11)
            .position(|&byte| byte == b';')
            .and_then(|end| decode_entity(&rest[..end]).map(|scalar| (end, scalar)));
        if let Some((end, scalar)) = entity {
            output.push(scalar);
            text = &rest[end + 1..];
        } else {
            output.push('&');
            text = rest;
        }
    }
    output.push_str(text);
    output
}

fn decode_entity(entity: &str) -> Option<char> {
    let lower = entity.to_ascii_lowercase();
    match lower.as_str() {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some('\u{a0}'),
        number => {
            let code = if let Some(hex) = number.strip_prefix("#x") {
                u32::from_str_radix(hex, 16).ok()?
            } else {
                number.strip_prefix('#')?.parse().ok()?
            };
            char::from_u32(code)
        }
    }
}
