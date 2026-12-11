//! 统一的阅读位置模型 [`Locator`]。见 `docs/ARCHITECTURE.md` §3.2。
//!
//! 阅读位置、书签、搜索命中、AI 引用、`chimera://open` 深链接都使用同一个类型。
//! JSON 表示以 `schema/locator.schema.json` 为准，前端与 bridge.js 的 TypeScript 类型
//! （`app/bridge/protocol.ts`）与之保持一致，由跨语言测试保证。
//!
//! **解析顺序**（由 bridge.js 实现）：`fragment` 命中即结束 → `quote` 模糊匹配
//! （容忍空白差异）→ `css` → `progress`。`quote` 在页内有多个候选时（同页存在完全相同的段落），
//! 选择位置与 `progress` 最接近的一处；没有 `progress` 时取第一处。生成 Locator 的一方
//! （检索、bridge）因此应尽量同时填写 `quote` 与 `progress`。
//!
//! **三方一致**：Rust 类型、`schema/locator.schema.json`、TS 类型必须接受与拒绝同一组输入，
//! 以 `schema/locator.vectors.json` 中的正反例为准（Rust 侧见本 crate 测试，TS 侧由 WP2.3 补充）。
//! 规则：未知字段拒绝；可选字段可以缺失，但**不能为 `null`**；字段约束见 [`Locator::validate`]。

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
#[serde(from = "MapOnly<TextQuoteWire>")]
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
///
/// 反序列化会做完整校验（见模块文档的一致性规则）；手工构造的值请在使用前调用 [`Locator::validate`]。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "MapOnly<LocatorWire>")]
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

    /// 编码为深链接 `chimera://open?loc=<base64url(JSON)>`（无填充）。先做 [`Locator::validate`]，
    /// 保证生成的链接一定能被 [`Locator::from_deep_link`] 接受。
    pub fn to_deep_link(&self) -> Result<String, LocatorError> {
        self.validate()?;
        let json = serde_json::to_vec(self).map_err(|_| LocatorError::InvalidField("json"))?;
        let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(json);
        Ok(format!("{DEEP_LINK_PREFIX}{b64}"))
    }

    /// 解析深链接，并做 [`Locator::validate`] 校验。
    pub fn from_deep_link(link: &str) -> Result<Self, LocatorError> {
        let b64 = link
            .strip_prefix(DEEP_LINK_PREFIX)
            .ok_or(LocatorError::InvalidDeepLink)?;
        let json = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(b64)
            .map_err(|_| LocatorError::InvalidDeepLink)?;
        serde_json::from_slice(&json).map_err(|_| LocatorError::InvalidDeepLink)
    }
}

/// 只接受映射（JSON 对象）形式的输入。serde 派生的结构体默认也接受序列（按位置），而 Schema 只允许对象。
struct MapOnly<T>(T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for MapOnly<T> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for V<T> {
            type Value = MapOnly<T>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an object")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                map: A,
            ) -> Result<Self::Value, A::Error> {
                T::deserialize(serde::de::value::MapAccessDeserializer::new(map)).map(MapOnly)
            }
        }
        d.deserialize_map(V(std::marker::PhantomData))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TextQuoteWire {
    #[serde(default)]
    prefix: String,
    exact: String,
    #[serde(default)]
    suffix: String,
}

impl From<MapOnly<TextQuoteWire>> for TextQuote {
    fn from(MapOnly(w): MapOnly<TextQuoteWire>) -> Self {
        Self {
            prefix: w.prefix,
            exact: w.exact,
            suffix: w.suffix,
        }
    }
}

/// 反序列化用的线上表示：拒绝未知字段与 `null`，转换时做 [`Locator::validate`]。
/// `progress` 先按 `f64` 校验范围再收窄为 `f32`，避免 `1.00000001` 被舍入成 `1.0` 后通过校验。
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LocatorWire {
    book: BookId,
    path: String,
    #[serde(default, deserialize_with = "non_null")]
    fragment: Option<String>,
    #[serde(default, deserialize_with = "non_null")]
    css: Option<String>,
    #[serde(default, deserialize_with = "non_null")]
    quote: Option<TextQuote>,
    #[serde(default, deserialize_with = "non_null")]
    progress: Option<f64>,
}

/// 字段出现时必须是 `T`（`null` 会因为 `T` 不接受 `null` 而报错）；字段缺失时由 `default` 得到 `None`。
fn non_null<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(d).map(Some)
}

impl TryFrom<MapOnly<LocatorWire>> for Locator {
    type Error = LocatorError;

    fn try_from(MapOnly(w): MapOnly<LocatorWire>) -> Result<Self, Self::Error> {
        if w.progress.is_some_and(|p| !(0.0..=1.0).contains(&p)) {
            return Err(LocatorError::InvalidField("progress"));
        }
        let loc = Self {
            book: w.book,
            path: w.path,
            fragment: w.fragment,
            css: w.css,
            quote: w.quote,
            progress: w.progress.map(|p| p as f32),
        };
        loc.validate()?;
        Ok(loc)
    }
}

/// Locator 相关错误。
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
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
        let link = loc.to_deep_link().unwrap();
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
        assert!(loc.to_deep_link().is_err());
    }

    /// 与 schema、TS 共用的正反例。
    #[test]
    fn shared_vectors() {
        let v: serde_json::Value =
            serde_json::from_str(include_str!("../schema/locator.vectors.json")).unwrap();
        for case in v["valid"].as_array().unwrap() {
            let loc: Locator = serde_json::from_value(case["value"].clone())
                .unwrap_or_else(|e| panic!("应接受 {}: {e}", case["name"]));
            // 往返后不变。
            let again: Locator =
                serde_json::from_value(serde_json::to_value(&loc).unwrap()).unwrap();
            assert_eq!(again, loc);
        }
        for case in v["invalid"].as_array().unwrap() {
            assert!(
                serde_json::from_value::<Locator>(case["value"].clone()).is_err(),
                "应拒绝 {}",
                case["name"]
            );
        }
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
