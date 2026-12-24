//! 规范化只影响检索。命中后用同一套变换把规范化字符串的区间映射回原文。

use std::iter::Peekable;
use std::ops::Range;
use std::str::CharIndices;

use tantivy::tokenizer::{Token, TokenStream, Tokenizer};
use unicode_normalization::char::{compose, decompose_compatible, is_combining_mark};
use zhconv::{Variant, get_builtin_converter};

pub(super) fn is_cjk(c: char) -> bool {
    c.is_alphanumeric()
        && matches!(c as u32,
            0x3040..=0x30ff | 0x3100..=0x312f | 0x31a0..=0x31bf | 0x31f0..=0x31ff |
            0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xac00..=0xd7af | 0xf900..=0xfaff |
            0x20000..=0x323af
        )
}

pub(super) fn normalize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    fold(text, false, |c, _| out.push(c));
    out
}

// 标记一个原字符展开后不可切开的 UTF-8 字节边界。通常没有展开，不分配位图。
#[derive(Default)]
pub(super) struct Normalized {
    pub text: String,
    pub interior: Vec<u8>,
    pub aligned: bool,
}

impl Normalized {
    pub fn new(text: &str, by_char: bool) -> Self {
        let mut result = Self {
            text: String::with_capacity(text.len()),
            aligned: true,
            ..Self::default()
        };
        let mut previous = None;
        fold(text, by_char, |c, span| {
            // 等字节的繁简转换可直接使用命中区间，避免再次遍历原文。
            result.aligned &= result.text.len() == span.start && span.len() == c.len_utf8();
            if previous == Some(span.start) {
                let pos = result.text.len();
                result.interior.resize(pos / 8 + 1, 0);
                result.interior[pos / 8] |= 1 << (pos % 8);
            }
            previous = Some(span.start);
            result.text.push(c);
        });
        result.aligned &= result.text.len() == text.trim_end().len();
        result
    }
}

// 简繁转换按最长词命中。字数相等的词逐字对齐，缩写/展开时引用完整原词。
// ASCII 不变长，变音符和连字在此处折叠，避免分词和原文校验的口径不同。
fn fold(text: &str, by_char: bool, output: impl FnMut(char, Range<usize>)) {
    fold_with(text, by_char, None, output);
}

// 逐处单字定位时保留词级已命中的字，其余位置按字转换。两种形式
// 同时命中时只发出一次，避免为高频字合并两份无界的命中列表。
fn fold_with(
    text: &str,
    by_char: bool,
    keep: Option<char>,
    mut output: impl FnMut(char, Range<usize>),
) {
    // 与正文抽取使用相同的 Unicode 空白规则。保留整段空白的原文范围。
    let mut space: Option<Range<usize>> = None;
    let mut started = false;
    let mut emit = |c: char, span: Range<usize>| {
        if c.is_whitespace() {
            if started {
                space.get_or_insert(span.clone()).end = span.end;
            }
            return;
        }
        if let Some(range) = space.take() {
            output(' ', range);
        }
        started = true;
        output(c, span);
    };
    let mut push = |c: char, span: Range<usize>| {
        if c.is_ascii() {
            emit(c.to_ascii_lowercase(), span);
        } else if is_cjk(c) {
            emit(c, span);
        } else {
            decompose_compatible(c, |base| {
                if !is_combining_mark(base) {
                    for lower in base.to_lowercase() {
                        match lower {
                            'æ' => {
                                emit('a', span.clone());
                                emit('e', span.clone());
                            }
                            'œ' => {
                                emit('o', span.clone());
                                emit('e', span.clone());
                            }
                            'ß' => {
                                emit('s', span.clone());
                                emit('s', span.clone());
                            }
                            'ø' => emit('o', span.clone()),
                            'ł' => emit('l', span.clone()),
                            _ => emit(lower, span.clone()),
                        }
                    }
                }
            });
        }
    };
    // 纯 ASCII 不含简繁词条，复用大小写和空白处理，免去首次加载转换表。
    if text.is_ascii() {
        for (i, byte) in text.bytes().enumerate() {
            push(char::from(byte), i..i + 1);
        }
        return;
    }
    // 假名浊点和半浊点是有语义的组合符。在通用的重音折叠之前按 NFC
    // 合成，并让合成后的字覆盖原文中的两个码点。
    let mut kana: Option<(char, Range<usize>)> = None;
    let mut push_kana = |c: char, span: Range<usize>| {
        if let Some((base, range)) = kana.take() {
            if matches!(c, '\u{3099}' | '\u{309a}')
                && let Some(composed) = compose(base, c)
            {
                push(composed, range.start..span.end);
                return;
            }
            push(base, range);
        }
        if matches!(c, '\u{3040}'..='\u{30ff}') {
            kana = Some((c, span));
        } else {
            push(c, span);
        }
    };
    let mut last = 0;
    let converter = get_builtin_converter(Variant::ZhHans);
    for (from, to, replacement) in converter.search(text) {
        for (i, c) in text[last..from].char_indices() {
            push_kana(c, last + i..last + i + c.len_utf8());
        }
        let source = &text[from..to];
        if by_char && source.chars().nth(1).is_some() {
            // 只需拆开多字词条，例如「乾坤」中的「乾」必须和单查时一致。
            if let Some(ch) = keep
                && replacement.starts_with(ch)
                && replacement.len() == ch.len_utf8()
            {
                push_kana(ch, from..to);
                last = to;
                continue;
            }
            let mut contextual = keep
                .filter(|_| source.chars().count() == replacement.chars().count())
                .map(|_| replacement.chars());
            for (i, c) in source.char_indices() {
                if let Some(ch) = contextual.as_mut().and_then(Iterator::next)
                    && Some(ch) == keep
                {
                    push_kana(ch, from + i..from + i + c.len_utf8());
                    continue;
                }
                let single = &source[i..i + c.len_utf8()];
                let mapped = converter
                    .search(single)
                    .next()
                    .map_or(single, |(_, _, v)| v);
                for new in mapped.chars() {
                    push_kana(new, from + i..from + i + c.len_utf8());
                }
            }
        } else if source.chars().count() == replacement.chars().count() {
            for ((i, c), new) in source.char_indices().zip(replacement.chars()) {
                push_kana(new, from + i..from + i + c.len_utf8());
            }
        } else {
            for c in replacement.chars() {
                push_kana(c, from..to);
            }
        }
        last = to;
    }
    for (i, c) in text[last..].char_indices() {
        push_kana(c, last + i..last + i + c.len_utf8());
    }
    if let Some((base, span)) = kana {
        push(base, span);
    }
}

/// 只映射需要显示的几个区间，不为整本书存储逐字节偏移表。
pub(super) fn original_ranges(text: &str, by_char: bool, ranges: &mut [Range<usize>]) {
    let mut starts: Vec<_> = ranges
        .iter()
        .enumerate()
        .map(|(i, r)| (r.start, i))
        .collect();
    let mut ends: Vec<_> = ranges.iter().enumerate().map(|(i, r)| (r.end, i)).collect();
    starts.sort_unstable();
    ends.sort_unstable();
    let mut starts = starts.into_iter().peekable();
    let mut ends = ends.into_iter().peekable();
    let mut offset = 0;
    fold(text, by_char, |c, span| {
        while let Some((_, i)) = starts.next_if(|&(start, _)| start == offset) {
            ranges[i].start = span.start;
        }
        offset += c.len_utf8();
        while let Some((_, i)) = ends.next_if(|&(end, _)| end == offset) {
            ranges[i].end = span.end;
        }
    });
    extend_marks(text, ranges);
}

// 单个原字符展开成多个规范化字符时，不能只取展开的一部分。
// 延迟到下一个原文区间再确认本处，保留正文顺序和原文偏移。
pub(super) fn single_matches(text: &str, needle: char, limit: usize) -> (u32, Vec<Range<usize>>) {
    let mut count = 0u32;
    let mut ranges = Vec::new();
    let mut record = |range| {
        count = count.saturating_add(1);
        if ranges.len() < limit {
            ranges.push(range);
        }
    };
    let mut previous = None;
    let mut pending = None;
    fold_with(text, true, Some(needle), |c, span| {
        if previous == Some(span.start) {
            pending = None;
            return;
        }
        if let Some(range) = pending.take() {
            record(range);
        }
        previous = Some(span.start);
        pending = (c == needle).then_some(span);
    });
    if let Some(range) = pending {
        record(range);
    }
    extend_marks(text, &mut ranges);
    (count, ranges)
}

fn extend_marks(text: &str, ranges: &mut [Range<usize>]) {
    // 分解形式的重音随基字符一起高亮（例如 e + U+0301）。
    let mut extended = std::collections::HashMap::new();
    for range in ranges {
        if let Some(rest) = text
            .get(range.end..)
            .filter(|rest| rest.chars().next().is_some_and(is_combining_mark))
        {
            range.end += *extended.entry(range.end).or_insert_with(|| {
                rest.chars()
                    .take_while(|&c| is_combining_mark(c))
                    .map(char::len_utf8)
                    .sum::<usize>()
            });
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Analyzer {
    Words,
    Singles,
    // 短字段同时存二元组和单字，单字查询也能按标题加权。
    Both,
}

pub(super) struct Stream<'a> {
    text: &'a str,
    chars: Peekable<CharIndices<'a>>,
    mode: Analyzer,
    pending: Option<Range<usize>>,
    token: Token,
}

impl Tokenizer for Analyzer {
    type TokenStream<'a> = Stream<'a>;

    fn token_stream<'a>(&'a mut self, text: &'a str) -> Stream<'a> {
        Stream {
            text,
            chars: text.char_indices().peekable(),
            mode: *self,
            pending: None,
            token: Token::default(),
        }
    }
}

impl Stream<'_> {
    fn next_range(&mut self) -> Option<Range<usize>> {
        if let Some(range) = self.pending.take() {
            return Some(range);
        }
        while let Some((i, c)) = self.chars.next() {
            if is_cjk(c) {
                let end = i + c.len_utf8();
                if !matches!(self.mode, Analyzer::Singles)
                    && let Some(&(_, next)) = self.chars.peek()
                    && is_cjk(next)
                {
                    if matches!(self.mode, Analyzer::Both) {
                        self.pending = Some(i..end);
                    }
                    return Some(i..end + next.len_utf8());
                }
                if !matches!(self.mode, Analyzer::Words) {
                    return Some(i..end);
                }
            } else if c.is_alphanumeric() && !matches!(self.mode, Analyzer::Singles) {
                while self
                    .chars
                    .next_if(|&(_, ch)| !is_cjk(ch) && ch.is_alphanumeric())
                    .is_some()
                {}
                let end = self.chars.peek().map_or(self.text.len(), |p| p.0);
                // Tantivy 有词长限制，跳过异常连续串（例如嵌入文本的 base64）。
                if end - i <= tantivy::tokenizer::MAX_TOKEN_LEN {
                    return Some(i..end);
                }
            }
        }
        None
    }
}

impl TokenStream for Stream<'_> {
    fn advance(&mut self) -> bool {
        let Some(range) = self.next_range() else {
            return false;
        };
        self.token.position = self.token.position.wrapping_add(1);
        self.token.offset_from = range.start;
        self.token.offset_to = range.end;
        self.token.text.clear();
        self.token.text.push_str(&self.text[range]);
        true
    }

    fn token(&self) -> &Token {
        &self.token
    }
    fn token_mut(&mut self) -> &mut Token {
        &mut self.token
    }
}

#[test]
fn ascii_needs_no_hans_rules_and_keeps_original_spans() {
    assert!(
        zhconv::get_builtin_tables(Variant::ZhHans)
            .iter()
            .flat_map(|&table| zhconv::tables::expand_table(table))
            .all(|(from, _)| !from.is_ascii())
    );
    for by_char in [false, true] {
        let mut output = Vec::new();
        fold("  A \r\nB\t", by_char, |ch, range| output.push((ch, range)));
        assert_eq!(output, [('a', 2..3), (' ', 3..6), ('b', 6..7)]);
    }
}
