//! 统一的阅读位置模型 [`Locator`]。见 `docs/ARCHITECTURE.md` §3.2。
//!
//! 阅读位置、书签、搜索命中、AI 引用、`chimera://open` 深链接都使用同一个类型。
//! JSON 表示以 `schema/locator.schema.json` 为准，前端与 bridge.js 的 TypeScript 类型
//! （`app/bridge/protocol.ts`）与之保持一致，由跨语言测试保证。
//!
//! **解析顺序**（由 bridge.js 实现）：`fragment` 命中即结束 → `quote` 模糊匹配
//! （容忍空白差异）→ `css` → `progress`。

use std::fmt;
use std::str::FromStr;

use base64::Engine as _;
use serde::{Deserialize, Serialize};

/// Locator JSON 的 schema 版本。不兼容的修改必须递增。
pub const LOCATOR_SCHEMA_VERSION: u32 = 1;

/// 深链接的 scheme 与主机部分。
pub const DEEP_LINK_PREFIX: &str = "chimera://open?loc=";

/// 书的标识：书文件**完整内容**的 SHA-256（小写十六进制，64 字符）。
///
/// 与文件路径无关，书被移动或改名后仍然有效。计算一次后由 `chimera-store`
/// 以 `(路径, 大小, 修改时间)` 为键缓存，避免重复哈希大文件。
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct BookId(String);

impl BookId {
    /// 由文件内容计算。
    pub fn from_content(bytes: &[u8]) -> Self {
        use sha2::Digest as _;
        let digest = sha2::Sha256::digest(bytes);
        Self(digest.iter().map(|b| format!("{b:02x}")).collect())
    }

    /// 由已计算好的 SHA-256 摘要（32 字节）构造，用于流式哈希大文件。
    pub fn from_digest(digest: [u8; 32]) -> Self {
        Self(digest.iter().map(|b| format!("{b:02x}")).collect())
    }

    /// 十六进制字符串。
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for BookId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl FromStr for BookId {
    type Err = LocatorError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            Ok(Self(s.to_owned()))
        } else {
            Err(LocatorError::InvalidBookId(s.to_owned()))
        }
    }
}

impl TryFrom<String> for BookId {
    type Error = LocatorError;

    fn try_from(s: String) -> Result<Self, Self::Error> {
        s.parse()
    }
}

impl From<BookId> for String {
    fn from(id: BookId) -> Self {
        id.0
    }
}

/// 文本引用（借鉴 W3C Web Annotation 的 TextQuoteSelector）。
///
/// `exact` 是被定位的文本；`prefix`/`suffix` 是紧邻的上下文（建议各 ≤ 32 个字符），
/// 用于在 `exact` 多次出现时消歧。比较时忽略空白差异。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextQuote {
    /// 紧邻 `exact` 之前的文本。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub prefix: String,
    /// 被定位的文本（非空）。
    pub exact: String,
    /// 紧邻 `exact` 之后的文本。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub suffix: String,
}

/// 书中的一个位置。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Locator {
    /// 书的标识。
    pub book: BookId,
    /// 规范化后的内部路径（以 `/` 开头，不含 fragment）。
    pub path: String,
    /// 页内锚点（不含 `#`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fragment: Option<String>,
    /// 最近块级元素的结构路径，例如 `body>div:nth-of-type(3)>p:nth-of-type(2)`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub css: Option<String>,
    /// 文本引用。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<TextQuote>,
    /// 偏移比例 `0.0..=1.0`：有 `css` 时相对于该元素，否则相对于整页。最后的兜底。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<f32>,
}

impl Locator {
    /// 只指向页面（页首）的 Locator。
    pub fn page(book: BookId, path: impl Into<String>) -> Self {
        Self {
            book,
            path: path.into(),
            fragment: None,
            css: None,
            quote: None,
            progress: None,
        }
    }

    /// 校验字段约束：`path` 以 `/` 开头且不含 `#`；`quote.exact` 非空；`progress` 在 `0..=1`。
    pub fn validate(&self) -> Result<(), LocatorError> {
        if !self.path.starts_with('/') || self.path.contains('#') {
            return Err(LocatorError::InvalidField("path"));
        }
        if self.quote.as_ref().is_some_and(|q| q.exact.is_empty()) {
            return Err(LocatorError::InvalidField("quote.exact"));
        }
        if self
            .progress
            .is_some_and(|p| !(0.0..=1.0).contains(&p) || p.is_nan())
        {
            return Err(LocatorError::InvalidField("progress"));
        }
        Ok(())
    }

    /// 编码为深链接 `chimera://open?loc=<base64url(JSON)>`（无填充）。
    pub fn to_deep_link(&self) -> String {
        let json = serde_json::to_vec(self).expect("Locator 序列化不会失败");
        let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(json);
        format!("{DEEP_LINK_PREFIX}{b64}")
    }

    /// 解析深链接，并做 [`Locator::validate`] 校验。
    pub fn from_deep_link(link: &str) -> Result<Self, LocatorError> {
        let b64 = link
            .strip_prefix(DEEP_LINK_PREFIX)
            .ok_or(LocatorError::InvalidDeepLink)?;
        let json = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(b64)
            .map_err(|_| LocatorError::InvalidDeepLink)?;
        let loc: Self = serde_json::from_slice(&json).map_err(|_| LocatorError::InvalidDeepLink)?;
        loc.validate()?;
        Ok(loc)
    }
}

/// Locator 相关错误。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LocatorError {
    /// 不是 64 位小写十六进制。
    #[error("无效的 BookId: {0}")]
    InvalidBookId(String),
    /// 字段不满足约束。
    #[error("Locator 字段无效: {0}")]
    InvalidField(&'static str),
    /// 深链接格式错误。
    #[error("无效的深链接")]
    InvalidDeepLink,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book() -> BookId {
        BookId::from_content(b"chimera")
    }

    #[test]
    fn book_id_is_lowercase_hex_and_validated() {
        let id = book();
        assert_eq!(id.as_str().len(), 64);
        assert_eq!(id.as_str().parse::<BookId>().unwrap(), id);
        assert!("ABC".parse::<BookId>().is_err());
        assert!(serde_json::from_str::<BookId>("\"xyz\"").is_err());
    }

    #[test]
    fn minimal_json_omits_empty_fields() {
        let loc = Locator::page(book(), "/a.htm");
        let json = serde_json::to_value(&loc).unwrap();
        assert_eq!(json.as_object().unwrap().len(), 2);
    }

    #[test]
    fn deep_link_round_trip() {
        let loc = Locator {
            fragment: Some("sec2".into()),
            css: Some("body>p:nth-of-type(2)".into()),
            quote: Some(TextQuote {
                prefix: "施放".into(),
                exact: "法术".into(),
                suffix: "时".into(),
            }),
            progress: Some(0.25),
            ..Locator::page(book(), "/玩家手册/法术.htm")
        };
        let link = loc.to_deep_link();
        assert!(link.starts_with(DEEP_LINK_PREFIX));
        assert_eq!(Locator::from_deep_link(&link).unwrap(), loc);
    }

    #[test]
    fn validate_rejects_bad_fields() {
        let mut loc = Locator::page(book(), "a.htm");
        assert_eq!(loc.validate(), Err(LocatorError::InvalidField("path")));
        loc.path = "/a.htm".into();
        loc.progress = Some(1.5);
        assert_eq!(loc.validate(), Err(LocatorError::InvalidField("progress")));
        assert!(Locator::from_deep_link("chimera://open?loc=!!").is_err());
    }

    /// schema 文件中的示例必须能被 Rust 类型接受（跨语言一致性的 Rust 侧）。
    #[test]
    fn schema_examples_deserialize() {
        let schema: serde_json::Value =
            serde_json::from_str(include_str!("../schema/locator.schema.json")).unwrap();
        let examples = schema["examples"].as_array().unwrap();
        assert!(!examples.is_empty());
        for ex in examples {
            let loc: Locator = serde_json::from_value(ex.clone()).unwrap();
            loc.validate().unwrap();
        }
    }
}
