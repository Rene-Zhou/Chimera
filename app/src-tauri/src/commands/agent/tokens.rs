//! 扫描原始文本与每一层解码结果，覆盖重复的 JSON 键和嵌套的工具结果。
//! 会话凭证与转义语法都只含 ASCII，不解释其余字节，也不改写用户原文。
use super::{ApiError, ApiResult, AppState};
use memchr::{memchr3, memmem};

const LAYERS: usize = 6;
// 最多 6 次解码和一次终态检查。每次替换严格缩短输入，无递归或分支展开。
const SCAN_BUDGET: usize = (LAYERS + 1) * 2 * 1024 * 1024;

pub(super) fn reject_token(state: &AppState, text: &str) -> ApiResult<()> {
    let tokens = state.sessions.active_tokens()?;
    let mut budget = SCAN_BUDGET;
    let mut bytes = text.as_bytes();
    let mut decoded;
    for depth in 0..=LAYERS {
        budget = budget
            .checked_sub(bytes.len())
            .ok_or(ApiError::InvalidInput)?;
        if tokens
            .iter()
            .any(|key| memmem::find(bytes, key.as_bytes()).is_some())
        {
            return Err(ApiError::InvalidInput);
        }
        let Some(next) = decode_layer(bytes, depth == LAYERS)? else {
            return Ok(());
        };
        decoded = next;
        bytes = &decoded;
    }
    Err(ApiError::InvalidInput)
}

fn decode_layer(bytes: &[u8], exhausted: bool) -> ApiResult<Option<Vec<u8>>> {
    let mut output = Vec::new();
    let mut copied = 0;
    let mut pos = 0;
    while let Some(offset) = memchr3(b'%', b'\\', b'&', &bytes[pos..]) {
        pos += offset;
        if let Some((value, len)) = escape(&bytes[pos..]) {
            if exhausted {
                return Err(ApiError::InvalidInput);
            }
            if copied == 0 {
                output.reserve(bytes.len());
            }
            output.extend_from_slice(&bytes[copied..pos]);
            output.push(value);
            pos += len;
            copied = pos;
        } else {
            pos += 1;
        }
    }
    if copied == 0 {
        return Ok(None);
    }
    output.extend_from_slice(&bytes[copied..]);
    Ok(Some(output))
}

fn ascii(high: u8, low: u8) -> Option<u8> {
    let high = (high as char).to_digit(16)?;
    let low = (low as char).to_digit(16)?;
    (high < 8).then_some((high * 16 + low) as u8)
}

fn escape(input: &[u8]) -> Option<(u8, usize)> {
    match *input {
        [b'%', a, b, ..] => Some((ascii(a, b)?, 3)),
        [b'\\', b'u', b'0', b'0', a, b, ..] => Some((ascii(a, b)?, 6)),
        [b'\\', b'\\', ..] => Some((b'\\', 2)),
        [b'&', b'#', ..] => numeric(input),
        [b'&', ..] => {
            // 只需还原能组成凭证或下一层转义的命名实体。
            let names: &[(&[u8], u8)] = &[
                (b"&amp;", b'&'),
                (b"&AMP;", b'&'),
                (b"&num;", b'#'),
                (b"&bsol;", b'\\'),
                (b"&percnt;", b'%'),
                (b"&semi;", b';'),
                (b"&lowbar;", b'_'),
                (b"&UnderBar;", b'_'),
            ];
            names
                .iter()
                .find(|(name, _)| input.starts_with(name))
                .map(|(name, byte)| (*byte, name.len()))
        }
        _ => None,
    }
}

fn numeric(input: &[u8]) -> Option<(u8, usize)> {
    let (start, radix) = if matches!(input.get(2), Some(b'x' | b'X')) {
        (3, 16)
    } else {
        (2, 10)
    };
    let mut value = 0;
    let mut end = start;
    for &byte in &input[start..] {
        let Some(digit) = (byte as char).to_digit(radix) else {
            break;
        };
        value = value * radix + digit;
        if value > 127 {
            return None;
        }
        end += 1;
    }
    let len = end + usize::from(input.get(end) == Some(&b';'));
    (end > start).then_some((value as u8, len))
}
