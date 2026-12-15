//! WP4.1p 的 request 和成功返回值，见 app/ipc/mobile-reader.ts。
//! 仅由测试引入。这里没有命令、原生资源入口或运行时注册表。

use chimera_locator::{Locator, TextQuote};
use serde::{Deserialize, Deserializer, Serialize, de::Error};

use crate::book::{entry_path, is_page, page_url_with_query, validate_locator};
use crate::protocol::{PageTarget, Session, valid_token};
use crate::{ApiError, ApiResult, MAX_LINK};

mod tests;

/// 视图、窗口事件和会话各自独立生成，均沿用宿主的随机标识格式。
#[derive(Deserialize, Serialize, PartialEq, Eq)]
#[serde(try_from = "String")]
struct Token(String);

impl TryFrom<String> for Token {
    type Error = ApiError;

    fn try_from(value: String) -> ApiResult<Self> {
        valid_token(&value)
            .then_some(Self(value))
            .ok_or(ApiError::InvalidInput)
    }
}

/// 取两端共同支持的正 Int32，耗尽时重建，禁止回绕。
#[derive(Deserialize, Serialize, PartialEq, Eq)]
#[serde(try_from = "u32")]
struct Serial(u32);

impl TryFrom<u32> for Serial {
    type Error = ApiError;

    fn try_from(value: u32) -> ApiResult<Self> {
        (1..=i32::MAX as u32)
            .contains(&value)
            .then_some(Self(value))
            .ok_or(ApiError::InvalidInput)
    }
}

#[derive(Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct ReaderId {
    bind: Token,
    doc: Serial,
    load: Serial,
}

impl ReaderId {
    /// 仅判断父页 loading 的身份关系。卸载中即使匹配也只能推进待收尾身份。
    fn follows_reload(&self, previous: &Self) -> bool {
        self.bind == previous.bind && self.doc == previous.doc && self.load.0 == previous.load.0 + 1
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Mount {
    session: Token,
    page: ReaderPage,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ReaderPage {
    locator: Locator,
    #[serde(deserialize_with = "query")]
    query: Option<String>,
    theme: Theme,
    background: String,
    #[serde(deserialize_with = "Option::deserialize")]
    reveal: Option<InitialReveal>,
}

/// 显式 null 表示无查询。禁止 serde 把缺失的 query 自动补成 None。
fn query<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let value = Option::<String>::deserialize(d)?;
    if value.as_ref().is_some_and(|s| {
        s.len() >= MAX_LINK
            || !s
                .bytes()
                .all(|b| b.is_ascii_graphic() && !matches!(b, b'#' | b'\\'))
    }) {
        return Err(D::Error::custom("无效的原始查询"));
    }
    Ok(value)
}

impl ReaderPage {
    /// 只从已复核的会话构造地址。锚点留给初始定位，不进入原生资源请求。
    fn target(&self, session: &Session) -> ApiResult<PageTarget> {
        let locator = &self.locator;
        validate_locator(locator)?;
        if locator.book != session.book.id {
            return Err(ApiError::InvalidInput);
        }
        let path = entry_path(&locator.path);
        let url = page_url_with_query(&session.base, &path, self.query.as_deref(), None)?;
        let target = session.resolve_page_target(&url)?;
        if !target.exists || !session.book.entry(&path).is_some_and(is_page) {
            return Err(ApiError::NotFound);
        }
        if target.path != locator.path || target.query != self.query || target.url != url {
            return Err(ApiError::InvalidInput);
        }
        Ok(target)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct InitialReveal {
    request_id: Serial,
    highlight: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Update {
    current: ReaderId,
    seq: Serial,
    change: Change,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
enum Change {
    Load {
        page: ReaderPage,
    },
    Layout {
        #[serde(deserialize_with = "Option::deserialize")]
        layout: Option<Layout>,
    },
    Theme {
        theme: Theme,
        background: String,
    },
    Confirm {},
    Content {
        message: ToContent,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Layout {
    viewport: Rect,
    rect: Rect,
    overlays: Vec<Rect>,
    visible: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Rect {
    x: f64,
    y: f64,
    #[serde(deserialize_with = "extent")]
    width: f64,
    #[serde(deserialize_with = "extent")]
    height: f64,
}

fn extent<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    let n = f64::deserialize(d)?;
    if n.is_finite() && n > 0.0 {
        Ok(n)
    } else {
        Err(D::Error::custom("阅读矩形尺寸必须为正数"))
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Poll {
    #[serde(deserialize_with = "Option::deserialize")]
    reply: Option<WindowReply>,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
enum WindowReply {
    Back { id: Token, handled: bool },
    Save { id: Token, saved: bool },
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
enum ReaderEvent {
    Back {
        id: Token,
    },
    Save {
        id: Token,
    },
    Layout {
        current: ReaderId,
        seq: Serial,
        visible: bool,
    },
    State {
        current: ReaderId,
        seq: Serial,
        state: ReaderState,
    },
    Content {
        current: ReaderId,
        seq: Serial,
        message: FromContent,
    },
    Closed {
        current: ReaderId,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "phase", rename_all = "camelCase", deny_unknown_fields)]
enum ReaderState {
    Loading {},
    Ready { r#match: bool },
    Shown { via: Via, reveal: Shown },
    Degraded { via: Via, reveal: Degraded },
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Via {
    Target,
    Confirm,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Shown {
    None,
    Found,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
enum Degraded {
    NotFound,
    Timeout,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Unmount {
    current: ReaderId,
    capture: bool,
}

/// 每次预留 doc 都从 Reserved 开始。视图线程先核对身份、版本和隐藏布局，
/// 再串行执行发送或注销。此状态只决定能否下发命令，不改变资源授权。
enum DocumentDelivery {
    Reserved,
    Sent,
    Revoked,
}

enum UnmountAction {
    Destroy(ReaderUnload),
    SendUnload { capture: bool },
}

impl DocumentDelivery {
    /// post 返回成功表示原生通道已接收 load，不等待父页 loading / ready。
    fn send_load(&mut self, post: impl FnOnce() -> ApiResult<()>) -> ApiResult<()> {
        if !matches!(self, Self::Reserved) {
            return Err(ApiError::SessionClosed);
        }
        *self = Self::Revoked;
        post()?;
        *self = Self::Sent;
        Ok(())
    }

    /// 先使布局回调失效。已下发的文档只保留独立的卸载回执身份。
    fn begin_unmount(&mut self, request: &Unmount) -> ApiResult<UnmountAction> {
        match std::mem::replace(self, Self::Revoked) {
            Self::Reserved => Ok(UnmountAction::Destroy(ReaderUnload::None {})),
            Self::Sent => Ok(UnmountAction::SendUnload {
                capture: request.capture,
            }),
            Self::Revoked => Err(ApiError::SessionClosed),
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "position", rename_all = "lowercase", deny_unknown_fields)]
enum ReaderUnload {
    Captured { locator: PageLocator },
    Timeout {},
    None {},
    Aborted {},
}

// 以下只映射 bridge v1 的 JSON 字段。输入仍须按 validate.ts 检查并由 contentHost 授权。
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Theme {
    request_id: Serial,
    css: String,
    #[serde(deserialize_with = "Option::deserialize")]
    remap: Option<Remap>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Remap {
    paper: String,
    ink: String,
    link: String,
    dark: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(
    tag = "type",
    content = "payload",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum ToContent {
    Reveal {
        request_id: Serial,
        locator: PageLocator,
        highlight: bool,
    },
    Find {
        request_id: Serial,
        query: String,
        direction: FindDirection,
    },
    RequestPosition {},
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum FindDirection {
    Next,
    Prev,
}

// 与 bridge/validate.ts 一致，长度按 UTF-16 码元计。可选字段缺失才走 default，
// 显式 null 由字段反序列化器拒绝。PageLocator 不借用带 book 的 Locator 或收窄精度。
fn page_path<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let path = String::deserialize(d)?;
    if !path.starts_with('/')
        || path.encode_utf16().count() > 4096
        || path.bytes().any(|b| b == b'#' || b.is_ascii_control())
    {
        return Err(D::Error::custom("无效的正文路径"));
    }
    Ok(path)
}

fn locator_text<'de, D: Deserializer<'de>, const MIN: usize>(
    d: D,
) -> Result<Option<String>, D::Error> {
    let value = String::deserialize(d)?;
    if !(MIN..=1024).contains(&value.encode_utf16().count()) {
        return Err(D::Error::custom("无效的定位文本长度"));
    }
    Ok(Some(value))
}

fn locator_quote<'de, D: Deserializer<'de>>(d: D) -> Result<Option<TextQuote>, D::Error> {
    let quote = TextQuote::deserialize(d)?;
    if quote.exact.is_empty()
        || [&quote.prefix, &quote.exact, &quote.suffix]
            .iter()
            .any(|s| s.encode_utf16().count() > 16384)
    {
        return Err(D::Error::custom("无效的定位引用"));
    }
    Ok(Some(quote))
}

fn progress<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    let n = f64::deserialize(d)?;
    if !(0.0..=1.0).contains(&n) {
        return Err(D::Error::custom("无效的阅读进度"));
    }
    Ok(Some(n))
}

// serde 的结构体派生实现还接受按字段排列的数组，bridge v1 只接受对象。
#[derive(Serialize)]
#[serde(transparent)]
struct MapOnly<T>(T);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for MapOnly<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Object<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for Object<T> {
            type Value = MapOnly<T>;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("JSON 对象")
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                map: A,
            ) -> Result<Self::Value, A::Error> {
                T::deserialize(serde::de::value::MapAccessDeserializer::new(map)).map(MapOnly)
            }
        }
        d.deserialize_map(Object(std::marker::PhantomData))
    }
}

type PageLocator = MapOnly<PageLocatorFields>;
type Heading = MapOnly<HeadingFields>;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct PageLocatorFields {
    #[serde(deserialize_with = "page_path")]
    path: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "locator_text::<_, 0>"
    )]
    fragment: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "locator_text::<_, 1>"
    )]
    css: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "locator_quote"
    )]
    quote: Option<TextQuote>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "progress"
    )]
    progress: Option<f64>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct HeadingFields {
    #[serde(deserialize_with = "heading_level")]
    level: u8,
    text: String,
    #[serde(deserialize_with = "heading_locator")]
    locator: PageLocator,
}

fn heading_level<'de, D: Deserializer<'de>>(d: D) -> Result<u8, D::Error> {
    let level = u8::deserialize(d)?;
    if !(1..=6).contains(&level) {
        return Err(D::Error::custom("无效的标题级别"));
    }
    Ok(level)
}

fn heading_locator<'de, D: Deserializer<'de>>(d: D) -> Result<PageLocator, D::Error> {
    let locator = PageLocator::deserialize(d)?;
    if locator.0.css.is_none() {
        return Err(D::Error::custom("标题位置缺少 css"));
    }
    Ok(locator)
}

fn swipe_delta<'de, D: Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    let n = f64::deserialize(d)?;
    if !n.is_finite() || n.abs() > 100_000.0 {
        return Err(D::Error::custom("无效的滑动距离"));
    }
    Ok(n)
}

fn swipe_wheel<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    if !bool::deserialize(d)? {
        return Err(D::Error::custom("wheel 只能为 true 或省略"));
    }
    Ok(Some(true))
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum ResolvedBy {
    Fragment,
    Quote,
    Css,
    Progress,
    None,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum ScrollDirection {
    Up,
    Down,
}

#[derive(Deserialize, Serialize)]
#[serde(
    tag = "type",
    content = "payload",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum FromContent {
    Ready {
        #[serde(deserialize_with = "page_path")]
        path: String,
        #[serde(deserialize_with = "query")]
        query: Option<String>,
        title: String,
        headings: Vec<Heading>,
    },
    ThemeApplied {
        request_id: Serial,
        large: bool,
    },
    Navigate {
        href: String,
        new_tab: bool,
    },
    Position {
        locator: PageLocator,
    },
    Selection {
        text: String,
        #[serde(deserialize_with = "Option::deserialize")]
        locator: Option<PageLocator>,
    },
    RevealResult {
        request_id: Serial,
        found: bool,
        resolved_by: ResolvedBy,
    },
    FindResult {
        request_id: Serial,
        index: u32,
        total: u32,
    },
    Key {
        key: String,
        meta: bool,
        ctrl: bool,
        shift: bool,
        alt: bool,
    },
    Swipe {
        #[serde(deserialize_with = "swipe_delta")]
        delta_x: f64,
        end: bool,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "swipe_wheel"
        )]
        wheel: Option<bool>,
    },
    Scroll {
        at_top: bool,
        at_end: bool,
        #[serde(deserialize_with = "Option::deserialize")]
        direction: Option<ScrollDirection>,
    },
}
