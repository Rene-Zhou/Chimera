//! 按 SDK 的 SSE 分帧和正文顺序检查回显。只用解码值做判断，交付原始字节。
use super::{ApiError, ApiResult, EchoFilter, Endpoint};
use serde_json::Value;
use std::collections::{HashMap, VecDeque};

// 限制参数状态和关联标识数量，不能按上游提供的 index 分配数组。
const MAX_PENDING_TOOLS: usize = 256;

#[derive(Default)]
pub(super) struct Decoded {
    event: Vec<u8>,
    in_line: bool,
    after_cr: bool,
    started: bool,
    deltas: Deltas,
    // 仅保留仍可能含有密钥前缀的正文事件。插入的非正文事件附在前一个事件后。
    // 每项至少对应一个正文字符，项数不超过密钥字节数，总字节数受 RESPONSE 限制。
    held: VecDeque<(usize, Vec<u8>)>,
}

impl Decoded {
    pub(super) fn push(
        &mut self,
        filter: &EchoFilter<'_>,
        endpoint: Endpoint,
        bytes: &[u8],
        eof: bool,
    ) -> ApiResult<Vec<u8>> {
        let mut ready = Vec::new();
        for &byte in bytes {
            if self.after_cr && byte == b'\n' {
                self.after_cr = false;
                // CR 已经结束一行，分块到达的 LF 仍属于原事件。
                if !self.event.is_empty() {
                    self.event.push(byte);
                } else if let Some((_, held)) = self.held.back_mut() {
                    held.push(byte);
                } else {
                    ready.push(byte);
                }
                continue;
            }
            self.event.push(byte);
            self.after_cr = byte == b'\r';
            if matches!(byte, b'\r' | b'\n') {
                if !self.in_line {
                    self.dispatch(filter, endpoint, &mut ready)?;
                }
                self.in_line = false;
            } else {
                self.in_line = true;
            }
        }
        if eof {
            // 非 SSE 的 JSON 错误体和没有最后一个空行的事件也必须先检查。
            if !self.event.is_empty() {
                self.dispatch(filter, endpoint, &mut ready)?;
            }
            // 未收到名称的索引增量会在 SDK flush 时重新关联，不能交付正常 EOF。
            if self.deltas.chat.has_pending_name() {
                return Err(ApiError::StreamError);
            }
            for (_, mut bytes) in self.held.drain(..) {
                ready.append(&mut bytes);
            }
        }
        Ok(ready)
    }

    fn dispatch(
        &mut self,
        filter: &EchoFilter<'_>,
        endpoint: Endpoint,
        ready: &mut Vec<u8>,
    ) -> ApiResult<()> {
        let event = String::from_utf8_lossy(&self.event);
        let event = if self.started {
            event.as_ref()
        } else {
            self.started = true;
            // TextDecoderStream 消耗 UTF-8 BOM，eventsource-parser 还识别转码后的 BOM。
            let first = event.strip_prefix('\u{feff}').unwrap_or(&event);
            first.strip_prefix("ï»¿").unwrap_or(first)
        };
        let mut data = String::new();
        let mut kind = "";
        for line in event.split(['\r', '\n']) {
            // JSON 字符串不能跨物理行。逐个检查也覆盖多行错误体、字段名和重名字段。
            if line.contains('\\') {
                JsonStrings::default().check(filter, line)?;
            }
            if let Some(value) = line.strip_prefix("data:") {
                data.push_str(value.strip_prefix(' ').unwrap_or(value));
                data.push('\n');
            } else if line == "data" {
                data.push('\n');
            } else if let Some(value) = line.strip_prefix("event:") {
                kind = value.strip_prefix(' ').unwrap_or(value);
            }
        }
        let before = self.deltas.written;
        if data.trim_start().starts_with('{') {
            let value: Value = serde_json::from_str(&data).map_err(|_| ApiError::StreamError)?;
            let kind = value["type"].as_str().unwrap_or(kind);
            self.deltas.check(filter, endpoint, kind, &value)?;
        }

        // 重叠前缀回退时，过去的部分事件可能已排除命中，立即按原顺序放行。
        let stable = self.deltas.written - self.deltas.matched;
        while let Some((_, mut bytes)) = self.held.pop_front_if(|(end, _)| *end <= stable) {
            ready.append(&mut bytes);
        }
        if self.deltas.matched == 0 {
            ready.append(&mut self.event);
        } else if self.deltas.written == before
            && let Some((_, held)) = self.held.back_mut()
        {
            held.append(&mut self.event);
        } else {
            self.held
                .push_back((self.deltas.written, std::mem::take(&mut self.event)));
        }
        Ok(())
    }
}

// 工具的 arguments / partial_json 还会被 SDK 再解析一次。只拼未闭合的
// 单个字符串，跨增量保留反斜杠状态，转义规则交给 serde_json。
#[derive(Default)]
struct JsonStrings {
    token: Vec<u8>,
    escaped: bool,
}

impl JsonStrings {
    fn check(&mut self, filter: &EchoFilter<'_>, fragment: &str) -> ApiResult<()> {
        fragment.bytes().try_for_each(|b| self.byte(filter, b))
    }

    fn byte(&mut self, filter: &EchoFilter<'_>, byte: u8) -> ApiResult<()> {
        if self.token.is_empty() {
            if byte == b'"' {
                self.token.push(byte);
            }
            return Ok(());
        }
        self.token.push(byte);
        if self.escaped {
            self.escaped = false;
        } else if byte == b'\\' {
            self.escaped = true;
        } else if byte == b'"' {
            if self.token.contains(&b'\\') {
                let text: String =
                    serde_json::from_slice(&self.token).map_err(|_| ApiError::StreamError)?;
                filter.scan(0, text.as_bytes())?;
            }
            self.token.clear();
        }
        Ok(())
    }
}

// OpenAI Compatible 先按 index 暂存尚未命名的调用，再交给 SDK 按 ID 或
// index 关联。已命名的调用必须保留到本次请求结束，即使当前没有部分匹配。
#[derive(Default)]
struct ChatTools {
    calls: Vec<ChatCall>,
    ids: HashMap<String, usize>,
}

#[derive(Default)]
struct ChatCall {
    index: Option<u64>,
    name: Option<String>,
    matched: usize,
    strings: JsonStrings,
    closing: Vec<u8>,
    complete: bool,
}

impl ChatCall {
    fn append(&mut self, filter: &EchoFilter<'_>, text: &str) -> ApiResult<()> {
        self.matched = filter.scan(self.matched, text.as_bytes())?;
        for byte in text.bytes() {
            // 与 SDK 一样只看结构是否闭合。字符串里的括号不结束调用。
            if !self.complete && self.strings.token.is_empty() {
                match byte {
                    b'{' => self.closing.push(b'}'),
                    b'[' => self.closing.push(b']'),
                    b'}' | b']' => {
                        if self.closing.pop() != Some(byte) {
                            return Err(ApiError::StreamError);
                        }
                        self.complete = self.closing.is_empty();
                    }
                    _ => {}
                }
            }
            self.strings.byte(filter, byte)?;
        }
        Ok(())
    }
}

impl ChatTools {
    fn has_pending_name(&self) -> bool {
        self.calls.iter().any(|c| c.name.is_none())
    }

    fn unlabelled(&self) -> ApiResult<usize> {
        // SDK 在 flush 时才最终关闭调用。只有一项时仍可接收尾部空白；
        // 并行时则必须恰好有一份尚未闭合的结构化参数。
        let active = self
            .calls
            .iter()
            .enumerate()
            .filter(|(_, c)| c.name.is_some());
        let only = active.clone().take(2).count() == 1;
        let mut candidates = active.filter(|(_, c)| only || !c.complete);
        match (candidates.next(), candidates.next()) {
            (Some((slot, _)), None) => Ok(slot),
            _ => Err(ApiError::StreamError),
        }
    }

    fn check(&mut self, filter: &EchoFilter<'_>, call: &Value) -> ApiResult<()> {
        let index = match &call["index"] {
            Value::Null => None,
            n => Some(
                n.as_u64()
                    .filter(|&i| i < 1 << 53)
                    .ok_or(ApiError::StreamError)?,
            ),
        };
        let id = call["id"].as_str().filter(|s| !s.trim().is_empty());
        let function = &call["function"];
        let name = function["name"].as_str().filter(|s| !s.trim().is_empty());
        let text = function["arguments"].as_str().unwrap_or_default();
        let by_id = id.and_then(|id| self.ids.get(id).copied());
        let by_index = index.and_then(|i| self.calls.iter().position(|c| c.index == Some(i)));
        let slot = match (by_id, by_index) {
            (Some(i), _) if index.is_some() && by_index != Some(i) => {
                return Err(ApiError::StreamError);
            }
            (Some(i), _) | (_, Some(i)) => i,
            _ if index.is_none() && id.is_none() && name.is_none() => self.unlabelled()?,
            _ => {
                if self.calls.len() >= MAX_PENDING_TOOLS || (index.is_none() && name.is_none()) {
                    return Err(ApiError::StreamError);
                }
                self.calls.push(ChatCall {
                    index,
                    ..Default::default()
                });
                self.calls.len() - 1
            }
        };
        let target = &mut self.calls[slot];
        let new_id = id.is_some() && by_id.is_none();
        if let Some(previous) = &target.name {
            // 索引复用时，SDK 可能新建调用。不能把新调用的参数拼到旧前缀上。
            let structured = text.trim_start().starts_with(['{', '[']);
            if name.is_some_and(|n| {
                n != previous
                    || (structured && (target.complete || new_id))
                    || (target.complete && new_id && text.trim().is_empty())
            }) {
                return Err(ApiError::StreamError);
            }
        } else {
            // 暂存阶段 SDK 只保留第一个 ID，不能把后来冲突的 ID 登记成别名。
            if (function["name"].is_string() && name.is_none())
                || (by_id.is_some() && index.is_none())
                || (new_id && self.ids.values().any(|&i| i == slot))
            {
                return Err(ApiError::StreamError);
            }
            target.name = name.map(str::to_owned);
        }
        if let Some(id) = id
            && by_id.is_none()
        {
            if self.ids.len() >= MAX_PENDING_TOOLS {
                return Err(ApiError::StreamError);
            }
            self.ids.insert(id.to_owned(), slot);
        }
        target.append(filter, text)
    }
}

#[derive(Default)]
struct Deltas {
    written: usize,
    matched: usize,
    reasoning: usize,
    chat: ChatTools,
    tools: HashMap<u64, (usize, JsonStrings)>,
}

impl Deltas {
    fn text(&mut self, filter: &EchoFilter<'_>, value: &Value) -> ApiResult<()> {
        if let Some(text) = value.as_str() {
            self.matched = filter.scan(self.matched, text.as_bytes())?;
            self.written += text.len();
        }
        Ok(())
    }

    fn reasoning(&mut self, filter: &EchoFilter<'_>, value: &Value) -> ApiResult<()> {
        if let Some(text) = value.as_str() {
            self.reasoning = filter.scan(self.reasoning, text.as_bytes())?;
        }
        Ok(())
    }

    fn tool(&mut self, filter: &EchoFilter<'_>, index: &Value, value: &Value) -> ApiResult<()> {
        if let Some(text) = value.as_str() {
            let index = index.as_u64().unwrap_or_default();
            let (matched, mut strings) = self.tools.remove(&index).unwrap_or_default();
            let matched = filter.scan(matched, text.as_bytes())?;
            strings.check(filter, text)?;
            if matched != 0 || !strings.token.is_empty() {
                if self.tools.len() >= MAX_PENDING_TOOLS {
                    return Err(ApiError::StreamError);
                }
                self.tools.insert(index, (matched, strings));
            }
        }
        Ok(())
    }

    fn check(
        &mut self,
        filter: &EchoFilter<'_>,
        endpoint: Endpoint,
        kind: &str,
        value: &Value,
    ) -> ApiResult<()> {
        // sdk.ts 把本步所有 text-delta 依次追加到同一正文，跨 item 和 block。
        // 思考、工具参数与元数据不得打断正文的前缀匹配。
        match endpoint {
            Endpoint::Chat => {
                let delta = &value["choices"][0]["delta"];
                self.reasoning(
                    filter,
                    if delta["reasoning_content"].is_null() {
                        &delta["reasoning"]
                    } else {
                        &delta["reasoning_content"]
                    },
                )?;
                if let Some(parts) = delta["content"].as_array() {
                    for part in parts {
                        if part["type"] == "text" {
                            self.text(filter, &part["text"])?;
                        } else if part["type"] == "thinking"
                            && let Some(chunks) = part["thinking"].as_array()
                        {
                            for chunk in chunks {
                                if chunk["type"] == "text" {
                                    self.reasoning(filter, &chunk["text"])?;
                                }
                            }
                        }
                    }
                } else {
                    self.text(filter, &delta["content"])?;
                }
                self.text(filter, &delta["refusal"])?;
                if let Some(calls) = delta["tool_calls"].as_array() {
                    for call in calls {
                        self.chat.check(filter, call)?;
                    }
                }
            }
            Endpoint::Responses => match kind {
                "response.output_text.delta" | "response.refusal.delta" => {
                    self.text(filter, &value["delta"])?
                }
                "response.reasoning_summary_text.delta" => {
                    self.reasoning(filter, &value["delta"])?
                }
                "response.function_call_arguments.delta"
                | "response.custom_tool_call_input.delta" => {
                    self.tool(filter, &value["output_index"], &value["delta"])?
                }
                "response.output_item.done" => {
                    if let Some(args) = value["item"]["arguments"].as_str() {
                        JsonStrings::default().check(filter, args)?;
                    }
                }
                _ => {}
            },
            Endpoint::Messages if kind == "content_block_delta" => {
                let delta = &value["delta"];
                match delta["type"].as_str() {
                    Some("text_delta") => self.text(filter, &delta["text"])?,
                    Some("compaction_delta") => self.text(filter, &delta["content"])?,
                    Some("thinking_delta") => self.reasoning(filter, &delta["thinking"])?,
                    Some("input_json_delta") => {
                        self.tool(filter, &value["index"], &delta["partial_json"])?
                    }
                    _ => {}
                }
            }
            Endpoint::Messages => {
                let block = &value["content_block"];
                if kind == "content_block_start"
                    && block["type"] == "compaction"
                    && !block["signature"].is_null()
                {
                    self.text(filter, &block["content"])?;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::agent::Secret;
    use serde_json::json;

    #[test]
    fn chat_tool_correlations_fail_closed_on_conflict_ambiguity_or_overflow() {
        let secret = Secret::new("sk-demo".into());
        let filter = EchoFilter::new(Some(&secret));
        let mut tools = ChatTools::default();
        for index in 0..MAX_PENDING_TOOLS {
            let call = json!({"index":index,"id":index.to_string(),"function":{"name":"search","arguments":"{"}});
            tools.check(&filter, &call).unwrap();
        }
        for delta in [
            json!({"function":{"arguments":"}"}}),
            json!({"index":1,"id":"0","function":{"arguments":"}"}}),
            json!({"index":MAX_PENDING_TOOLS,"function":{"name":"search"}}),
            json!({"index":1,"id":"another","function":{"arguments":"}"}}),
        ] {
            assert_eq!(tools.check(&filter, &delta), Err(ApiError::StreamError));
        }
    }

    #[test]
    fn chat_unresolved_index_cannot_be_reassigned_during_sdk_flush() {
        let secret = Secret::new("sk-demo".into());
        let filter = EchoFilter::new(Some(&secret));
        let mut stream = Decoded::default();
        for call in [
            json!({"index":7,"function":{"name":"search","arguments":r#"{"query":"sk-"#}}),
            json!({"index":9,"function":{"arguments":r#"demo"}"#}}),
        ] {
            let frame = json!({"choices":[{"delta":{"tool_calls":[call]}}]});
            stream
                .push(
                    &filter,
                    Endpoint::Chat,
                    format!("data: {frame}\n\n").as_bytes(),
                    false,
                )
                .unwrap();
        }
        assert_eq!(
            stream.push(&filter, Endpoint::Chat, &[], true),
            Err(ApiError::StreamError)
        );
    }

    #[test]
    fn chat_tool_late_id_tracks_an_existing_index_through_a_split_escape() {
        let secret = Secret::new("sk-demo".into());
        let filter = EchoFilter::new(Some(&secret));
        let mut tools = ChatTools::default();
        for call in [
            json!({"index":5,"function":{"name":"search","arguments":r#"{"query":"sk-\u"#}}),
            json!({"index":5,"id":"later","function":{"arguments":"00"}}),
            json!({"index":0,"function":{"name":"search","arguments":"{}"}}),
        ] {
            tools.check(&filter, &call).unwrap();
        }
        let end = json!({"id":"later","function":{"arguments":r#"64emo"}"#}});
        assert_eq!(tools.check(&filter, &end), Err(ApiError::StreamError));
    }

    #[test]
    fn every_split_preserves_multiline_sse_and_blocks_overlap() {
        let secret = Secret::new("abaabc".into());
        let filter = EchoFilter::new(Some(&secret));
        for newline in ["\r\n", "\n", "\r"] {
            let event = [
                "\u{feff}data: {\"choices\":[",
                r#"data: {"delta":{"content":"前文aba"}}]}"#,
                "",
                ": ping",
                "",
                r#"data: {"choices":[{"delta":{"content":"\u0061ba"}}]}"#,
                "",
                "",
            ]
            .join(newline);
            let end = "data: {\"choices\":[{\"delta\":{\"content\":\"abc\"}}]}\n\n";
            let good = end.replace("abc", "abd");
            let wire = format!("{event}{good}");
            for split in 0..=wire.len() {
                let (a, b) = wire.as_bytes().split_at(split);
                let mut stream = Decoded::default();
                let mut bytes = stream.push(&filter, Endpoint::Chat, a, false).unwrap();
                bytes.extend(stream.push(&filter, Endpoint::Chat, b, true).unwrap());
                assert_eq!(bytes, wire.as_bytes());
            }
            let mut stream = Decoded::default();
            for byte in event.as_bytes().chunks(1) {
                stream.push(&filter, Endpoint::Chat, byte, false).unwrap();
            }
            assert_eq!(
                stream.push(&filter, Endpoint::Chat, end.as_bytes(), false),
                Err(ApiError::StreamError)
            );
        }
    }

    #[test]
    fn tool_arguments_are_independent_and_checked_after_json_decoding() {
        let secret = Secret::new("sk-demo".into());
        let filter = EchoFilter::new(Some(&secret));
        for (endpoint, event) in [
            (Endpoint::Chat, "chat"),
            (
                Endpoint::Responses,
                "response.function_call_arguments.delta",
            ),
            (Endpoint::Messages, "content_block_delta"),
        ] {
            let mut stream = Decoded::default();
            let mut send = |index: u64, text: &str| {
                let value = match endpoint {
                    Endpoint::Chat => {
                        serde_json::json!({"choices":[{"delta":{"tool_calls":[{"index":index,"function":{"arguments":text}}]}}]})
                    }
                    Endpoint::Responses => {
                        serde_json::json!({"type":event,"output_index":index,"delta":text})
                    }
                    Endpoint::Messages => {
                        serde_json::json!({"type":event,"index":index,"delta":{"type":"input_json_delta","partial_json":text}})
                    }
                };
                stream.push(
                    &filter,
                    endpoint,
                    format!("data: {value}\n\n").as_bytes(),
                    false,
                )
            };
            send(0, r#"{"query":"sk-\u00"#).unwrap();
            send(1, r#"{"query":"demo"}"#).unwrap();
            assert_eq!(send(0, r#"64emo"}"#), Err(ApiError::StreamError));
        }
    }
}
