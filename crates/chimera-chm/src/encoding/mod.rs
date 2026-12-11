//! 编码：LCID → 编码映射与页面编码检测。
//!
//! **实现归属：WP1.2**。移植 v1 的 `CHMTextDecoder`/`CHMCharset` 行为及其测试
//! （`Sources/ChimeraCore/CHMTextDecoder.swift`），并补充 `docs/CHM_COMPAT.md` C7 的情形。

pub use encoding_rs::Encoding;

/// 由 Windows LCID 推断 CHM 的默认编码（ANSI 代码页）。
///
/// 例：`0x0804`（zh-CN）→ GBK（实际使用 GB18030 作为超集解码）；`0x0404`（zh-TW）→ Big5；
/// `0x0411`（ja-JP）→ Shift_JIS；`0x0409`（en-US）→ windows-1252。未知时返回 windows-1252。
pub fn encoding_for_lcid(lcid: u32) -> &'static Encoding {
    let _ = lcid;
    todo!("WP1.2")
}

/// 检测 HTML 页面的编码。顺序：BOM → `<meta charset>` / `http-equiv` 声明（只扫描前 4KB）
/// → 若字节是合法 UTF-8 且含非 ASCII 字符则判为 UTF-8 → `book_default`。
///
/// 声明与内容明显冲突（例如声明 UTF-8 但不是合法 UTF-8）时，以内容为准。
pub fn detect_page_encoding(bytes: &[u8], book_default: &'static Encoding) -> &'static Encoding {
    let _ = (bytes, book_default);
    todo!("WP1.2")
}

/// 用指定编码解码，去掉 BOM，非法序列做有损替换（U+FFFD）。
pub fn decode(bytes: &[u8], encoding: &'static Encoding) -> String {
    let (text, _, _) = encoding.decode(bytes);
    text.into_owned()
}
