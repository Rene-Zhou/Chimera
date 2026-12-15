//! 线上只用固定父页的信封。这里不接受调用者提供的下行 JSON。
use super::*;
use serde::{Deserialize, Deserializer};

pub(super) enum Up {
    Attached,
    Parent {
        doc: u32,
        load: Option<u32>,
        event: Parent,
    },
}

#[derive(Deserialize)]
struct Envelope {
    r: u8,
    bind: Token,
    seq: Serial,
    #[serde(flatten)]
    body: Body,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
enum Body {
    Attached {
        bridge: u8,
    },
    Content {
        doc: Serial,
        load: Serial,
        message: MapOnly<FromContent>,
    },
    State(Notice),
}

#[derive(Deserialize)]
struct Notice {
    doc: Serial,
    #[serde(default, deserialize_with = "load")]
    load: Option<Serial>,
    #[serde(flatten)]
    event: State,
}

// 只有省略才代表首个 iframe 尚未加载。显式 null 不是有效的代次。
fn load<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Serial>, D::Error> {
    Serial::deserialize(d).map(Some)
}

#[derive(Deserialize)]
#[serde(untagged)]
enum State {
    Reader(ReaderState),
    Terminal(Terminal),
}

#[derive(Deserialize)]
#[serde(tag = "phase", rename_all = "lowercase", deny_unknown_fields)]
enum Terminal {
    Failed { reason: String },
    Unloaded { position: End },
}

impl Notice {
    fn parent(self) -> Option<Up> {
        let event = match self.event {
            State::Reader(state)
                if self.load.is_some() || matches!(state, ReaderState::Loading {}) =>
            {
                Parent::State(state)
            }
            State::Terminal(Terminal::Unloaded { position }) => Parent::Unloaded(position),
            State::Terminal(Terminal::Failed { reason })
                if matches!(
                    reason.as_str(),
                    "bad-load"
                        | "ready-timeout"
                        | "load-limit"
                        | "no-window"
                        | "theme-timeout"
                        | "confirm-timeout"
                ) =>
            {
                Parent::Failed
            }
            _ => return None,
        };
        Some(Up::Parent {
            doc: self.doc.0,
            load: self.load.map(|n| n.0),
            event,
        })
    }
}

// serde 派生的枚举还会接受数字索引、{"target":null} 这样的外部标签，
// 以及用数组按顺序传入的结构体。先按 JSON 检查这些容器和字符串，跳过
// 其余载荷。下方从同一原文取类型化数据，避免经 Value 丢失重复的键。
#[derive(Deserialize)]
struct Shape {
    #[serde(rename = "kind")]
    _kind: String,
    #[serde(rename = "phase")]
    _phase: Option<String>,
    #[serde(rename = "via")]
    _via: Option<String>,
    #[serde(rename = "reveal")]
    _reveal: Option<String>,
    #[serde(rename = "position")]
    _position: Option<String>,
    #[serde(rename = "message")]
    _message: Option<MapOnly<MessageShape>>,
}

#[derive(Deserialize)]
struct MessageShape {
    #[serde(rename = "type")]
    _kind: String,
    #[serde(rename = "payload")]
    _payload: MapOnly<PayloadShape>,
}

#[derive(Deserialize)]
struct PayloadShape {
    #[serde(rename = "direction")]
    _direction: Option<String>,
    #[serde(rename = "resolvedBy")]
    _resolved_by: Option<String>,
}

pub(super) fn decode(platform: Platform, text: &str) -> Option<(Token, u32, Up)> {
    // Android 先沿用原生端口上限。两端进入 Rust 后再按单批 UTF-8 预算限长，
    // 不为无法交付的长标题列表分配 serde 的内部缓冲。
    if text.len() > 256 << 10
        || (platform == Platform::Android && text.encode_utf16().count() > 65536)
    {
        return None;
    }
    serde_json::from_str::<MapOnly<Shape>>(text).ok()?;
    let MapOnly(Envelope { r, bind, seq, body }) = serde_json::from_str(text).ok()?;
    if r != 1 || seq.0 >= i32::MAX as u32 {
        return None;
    }
    let up = match body {
        Body::Attached { bridge: 1 } if seq.0 == 1 => Up::Attached,
        Body::Attached { .. } => return None,
        Body::Content { doc, load, message } => Up::Parent {
            doc: doc.0,
            load: Some(load.0),
            event: Parent::Content(message.0),
        },
        Body::State(notice) => notice.parent()?,
    };
    Some((bind, seq.0, up))
}

pub(super) fn init(bind: &Token, prefix: &str) -> ApiResult<String> {
    #[derive(Serialize)]
    struct Init<'a> {
        r: u8,
        bind: &'a Token,
        seq: u32,
        kind: &'static str,
        prefix: &'a str,
    }
    serde_json::to_string(&Init {
        r: 1,
        bind,
        seq: 1,
        kind: "init",
        prefix,
    })
    .map_err(|_| UNAVAILABLE)
}

pub(super) fn post(id: &ReaderId, seq: u32, post: &Post<'_>) -> ApiResult<String> {
    #[derive(Serialize)]
    struct Down<'a> {
        r: u8,
        bind: &'a Token,
        seq: u32,
        doc: Serial,
        #[serde(skip_serializing_if = "Option::is_none")]
        load: Option<Serial>,
        #[serde(flatten)]
        post: &'a Post<'a>,
    }
    let load = matches!(post, Post::Confirm {} | Post::Content { .. }).then_some(id.load);
    let text = serde_json::to_string(&Down {
        r: 1,
        bind: &id.bind,
        seq,
        doc: id.doc,
        load,
        post,
    })
    .map_err(|_| UNAVAILABLE)?;
    if text.encode_utf16().count() > 1 << 20 {
        return Err(UNAVAILABLE);
    }
    Ok(text)
}
