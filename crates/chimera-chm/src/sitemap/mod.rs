//! `.hhc`（目录）与 `.hhk`（索引）的 sitemap 格式容错解析。
//!
//! **实现归属：WP1.2**。移植 v1 的 `CHMSitemapParser` 及其测试
//! （`Sources/ChimeraCore/CHMSitemapParser.swift`，含 `.hhk` 双 Name 处理）。
//!
//! sitemap 是 `<UL><LI><OBJECT type="text/sitemap"><param name=".." value=".."></OBJECT>` 的嵌套结构，
//! 真实文件常有未闭合标签、大小写混用、属性无引号等问题，解析必须容错且不得 panic。

use crate::encoding::Encoding;

/// 解析结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sitemap {
    /// 全局属性（`<OBJECT type="text/site properties">` 中的 param），按出现顺序。
    pub properties: Vec<(String, String)>,
    /// 顶层条目。
    pub items: Vec<SitemapItem>,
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

/// 解析 sitemap 字节。`fallback` 为没有声明 charset 时使用的编码（通常是书的默认编码）。
pub fn parse_sitemap(bytes: &[u8], fallback: &'static Encoding) -> Sitemap {
    let _ = (bytes, fallback);
    todo!("WP1.2")
}
