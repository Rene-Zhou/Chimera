use std::ops::Range;

use chimera_locator::{Locator, TextQuote};
use tantivy::collector::TopDocs;
use tantivy::query::{AllQuery, BooleanQuery, BoostQuery, Occur, Query, TermQuery};
use tantivy::schema::{Field, IndexRecordOption, Value};
use tantivy::{DocAddress, TantivyDocument, Term};

use super::analyzer::{Normalized, is_cjk, original_ranges, single_matches};
use super::ranking;
use super::storage::{Fields, corrupt, facet};
use super::{
    BookIndex, IndexError, MAX_PAGE_MATCHES, MatchMode, Scope, SearchHit, SearchMatch, SearchQuery,
    SearchResults, Snippet,
};

// 无重叠时用 memmem 跳过无关正文。需要重试长候选时，用 KMP 的最长相同前后缀
// 继续匹配，前缀长度回到零后再交给 memmem。两条路径都只读游标以后的字节。
struct Candidates<'a> {
    text: &'a [u8],
    finder: memchr::memmem::Finder<'a>,
    cursor: usize,
    prefix: Vec<usize>,
    matched: usize,
}

impl<'a> Candidates<'a> {
    fn new(text: &'a str, term: &'a str) -> Self {
        Self {
            text: text.as_bytes(),
            finder: memchr::memmem::Finder::new(term),
            cursor: 0,
            prefix: Vec::new(),
            matched: 0,
        }
    }

    fn advance(&self, mut len: usize, byte: u8) -> usize {
        let term = self.finder.needle();
        while len != 0 && term[len] != byte {
            len = self.prefix[len - 1];
        }
        len + usize::from(term[len] == byte)
    }

    fn next(&mut self) -> Option<Range<usize>> {
        let len = self.finder.needle().len();
        while self.matched != 0 {
            self.matched = self.advance(self.matched, *self.text.get(self.cursor)?);
            self.cursor += 1;
            if self.matched == len {
                self.matched = 0;
                return Some(self.cursor - len..self.cursor);
            }
        }
        let start = self.cursor + self.finder.find(&self.text[self.cursor..])?;
        self.cursor = start + len;
        Some(start..self.cursor)
    }

    fn retry(&mut self, skip: usize) {
        let term = self.finder.needle();
        if skip == term.len() || self.cursor == self.text.len() {
            return;
        }
        // 短词直接重试，至多回看 15 字节，不分配前缀表。
        if term.len() <= 16 {
            self.cursor -= term.len() - skip;
            return;
        }
        if self.prefix.is_empty() {
            self.prefix.reserve_exact(term.len());
            self.prefix.push(0);
            for (i, &byte) in term.iter().enumerate().skip(1) {
                self.prefix.push(self.advance(self.prefix[i - 1], byte));
            }
        }
        self.matched = self.prefix[term.len() - 1];
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Boundaries {
    Words,
    Initials,
    Exact,
}

#[derive(Clone, Copy)]
struct Body<'a> {
    text: &'a str,
    interior: &'a [u8],
}

impl<'a> Body<'a> {
    fn read(doc: &'a TantivyDocument, fields: &Fields) -> Result<Self, IndexError> {
        Ok(Self {
            text: value(doc, fields.body)?,
            interior: doc
                .get_first(fields.interior)
                .and_then(|v| v.as_bytes())
                .unwrap_or_default(),
        })
    }

    fn normalized(value: &'a Normalized) -> Self {
        Self {
            text: &value.text,
            interior: &value.interior,
        }
    }

    fn boundary(self, pos: usize) -> bool {
        self.interior
            .get(pos / 8)
            .is_none_or(|byte| byte & (1 << (pos % 8)) == 0)
    }

    // 原文校验、计数与高亮共用相同的词界。精确短语允许单词内部的子串。
    fn occurrences(
        self,
        term: &'a str,
        boundaries: Boundaries,
    ) -> impl Iterator<Item = Range<usize>> + 'a {
        self.find(term, boundaries, false)
    }

    fn find(
        self,
        term: &'a str,
        boundaries: Boundaries,
        overlaps: bool,
    ) -> impl Iterator<Item = Range<usize>> + 'a {
        let latin = |c: char| c.is_alphanumeric() && !is_cjk(c);
        let (left, right) = match boundaries {
            Boundaries::Words => (term.starts_with(latin), term.ends_with(latin)),
            Boundaries::Initials => (true, true),
            Boundaries::Exact => (false, false),
        };
        // 词界不合格时，后面的词仍可能是另一处合法起点（XSOS SOS SOS）。
        // 拉丁首词内部没有左词界，可整词跳过，避免长连续串逐字节重试。
        let retry = if left {
            term.find(|c| !latin(c)).unwrap_or(term.len())
        } else {
            1
        };
        let mut candidates = Candidates::new(self.text, term);
        std::iter::from_fn(move || {
            loop {
                let range = candidates.next()?;
                let (i, end) = (range.start, range.end);
                if !self.boundary(i) || !self.boundary(end) {
                    // 例如 sß 中第一个 ss 截断了 ß，仍须检查从第二个 s 开始的匹配。
                    candidates.retry(1);
                    continue;
                }
                let mut before = &self.text[..i];
                let mut after = &self.text[end..];
                // 缩写两侧紧接的字母或数字也是组成部分，隔一个点亦然。
                // 查询已含末点时只看点后紧邻的字符。空白、中文及句末标点仍能断开。
                if boundaries == Boundaries::Initials {
                    before = before.strip_suffix('.').unwrap_or(before);
                    if !term.ends_with('.') {
                        after = after.strip_prefix('.').unwrap_or(after);
                    }
                }
                if left && before.ends_with(latin) || right && after.starts_with(latin) {
                    candidates.retry(retry);
                    continue;
                }
                if overlaps {
                    candidates.retry(1);
                }
                return Some(range);
            }
        })
    }
}

#[derive(Default)]
struct Evidence {
    count: usize,
    both: bool,
    entry: f32,
}

// 一个连续的 CJK 词和一组英文词，允许两种顺序。数字、多个 CJK 词、
// 中西文多次交错仍按普通多词处理，避免把任意查询放宽成 OR。
fn bilingual(parts: &[String]) -> Option<[String; 2]> {
    let (cjk, english) = if parts.first()?.starts_with(is_cjk) {
        parts.split_first()?
    } else {
        parts.split_last()?
    };
    (cjk.starts_with(is_cjk)
        && !english.is_empty()
        && english
            .iter()
            .all(|word| word.chars().all(|c| c.is_ascii_alphabetic())))
    .then(|| [cjk.clone(), english.join(" ")])
}

struct Request {
    phrase: String,
    parts: Vec<String>,
    aliases: Option<[String; 2]>,
    boundaries: Boundaries,
}

impl Request {
    fn parse(query: &SearchQuery, stable: bool) -> Result<Self, IndexError> {
        if query.text.len() > 4096 {
            return Err(IndexError::InvalidQuery("查询超过 4096 字节".into()));
        }
        if query.text.trim().is_empty() {
            return Err(IndexError::InvalidQuery("查询为空".into()));
        }
        let phrase = Normalized::new(&query.text, stable).text;
        Self::from_phrase(phrase, query.mode == MatchMode::ExactPhrase)
    }

    fn from_phrase(phrase: String, exact: bool) -> Result<Self, IndexError> {
        let mut parts = Vec::new();
        // 中西文交界也当作词界。普通模式要求每个连续词在正文中出现。
        for word in phrase.split(|c: char| !c.is_alphanumeric()) {
            let mut rest = word;
            while let Some(first) = rest.chars().next() {
                let end = rest
                    .find(|c| is_cjk(c) != is_cjk(first))
                    .unwrap_or(rest.len());
                let (part, tail) = rest.split_at(end);
                parts.push(part.to_owned());
                rest = tail;
            }
        }
        // 独立输入的带点缩写保留标点和字母次序，倒排仍按各字母召回。
        let boundaries = if exact {
            Boundaries::Exact
        } else if parts.len() > 1
            && phrase
                .strip_suffix('.')
                .unwrap_or(&phrase)
                .split('.')
                .all(|s| s.len() == 1 && s.as_bytes()[0].is_ascii_alphabetic())
        {
            Boundaries::Initials
        } else {
            Boundaries::Words
        };
        let aliases = if exact { None } else { bilingual(&parts) };
        parts.sort();
        parts.dedup();
        if parts.iter().map(|s| s.chars().count()).sum::<usize>() > 512 {
            return Err(IndexError::InvalidQuery(
                "需要 1 到 512 个可检索字符".into(),
            ));
        }
        Ok(Self {
            phrase,
            parts,
            aliases,
            boundaries,
        })
    }

    fn recall(&self, fields: &Fields, alternate: bool) -> BooleanQuery {
        if self.aliases.is_some() {
            return BooleanQuery::union(vec![
                Box::new(self.recall_group(fields, alternate, Some(true))),
                Box::new(self.recall_group(fields, alternate, Some(false))),
            ]);
        }
        self.recall_group(fields, alternate, None)
    }

    fn recall_group(
        &self,
        fields: &Fields,
        alternate: bool,
        cjk_group: Option<bool>,
    ) -> BooleanQuery {
        let mut clauses: Vec<(Occur, Box<dyn Query>)> = Vec::new();
        let mut terms = Vec::new();
        for word in &self.parts {
            let mut chars = word.char_indices();
            let Some((_, first)) = chars.next() else {
                continue;
            };
            if cjk_group.is_some_and(|cjk| cjk != is_cjk(first)) {
                continue;
            }
            if !is_cjk(first) {
                terms.push((word.as_str(), false, false));
            } else if word.len() == first.len_utf8() {
                terms.push((word.as_str(), true, true));
            } else {
                let mut from = 0;
                for (i, c) in chars {
                    terms.push((&word[from..i + c.len_utf8()], false, true));
                    from = i;
                }
            }
        }
        terms.sort_unstable();
        terms.dedup();
        for (text, single, cjk) in terms {
            let primary = if alternate {
                fields.stable
            } else if single {
                fields.singles
            } else {
                fields.body
            };
            let term = |field| {
                Box::new(TermQuery::new(
                    Term::from_field_text(field, text),
                    IndexRecordOption::WithFreqs,
                ))
            };
            // 短语的拉丁首尾可能落在一个更长的词中，最终由子串验证判定。
            let occur = if self.boundaries == Boundaries::Exact && !cjk {
                Occur::Should
            } else {
                Occur::Must
            };
            clauses.push((occur, term(primary)));
            // 短语的部分二元组出现在标题中并不能说明短语命中标题。
            // 精确模式只在下方按完整短语加权。
            if self.boundaries == Boundaries::Exact || alternate {
                continue;
            }
            for (field, weight) in [
                (fields.title, ranking::TITLE_TERM),
                (fields.headings, ranking::HEADING_TERM),
                (fields.section, ranking::SECTION_TERM),
            ] {
                clauses.push((
                    Occur::Should,
                    Box::new(BoostQuery::new(term(field), weight)),
                ));
            }
        }
        if !clauses.iter().any(|(occur, _)| *occur == Occur::Must) {
            clauses.push((Occur::Must, Box::new(AllQuery)));
        }
        BooleanQuery::new(clauses)
    }

    fn terms(&self) -> &[String] {
        if self.boundaries != Boundaries::Words {
            std::slice::from_ref(&self.phrase)
        } else if let Some(names) = &self.aliases {
            names
        } else {
            &self.parts
        }
    }

    // 识别未使用标题标签的双语条目。空白或段首的独立词加外文名是弱信号，
    // 名称后另起说明文字且前面不是连续的列表项，才更像定义。只检查局部上下文。
    fn entry_score(&self, text: &str, range: Range<usize>) -> f32 {
        let before = &text[..range.start];
        if !before.is_empty() && !before.ends_with(' ') {
            return 0.0;
        }
        let rest = &text[range.end..];
        let name = rest.trim_start_matches([' ', '(', '（']);
        if name.len() == rest.len() || !name.starts_with(|c: char| c.is_ascii_alphabetic()) {
            return 0.0;
        }
        let after = if let Some([_, english]) = &self.aliases {
            let Some(suffix) = name.strip_prefix(english) else {
                return 0.0;
            };
            suffix
        } else {
            name.trim_start_matches(|c: char| {
                c.is_ascii_alphabetic() || matches!(c, ' ' | '-' | '’' | '\'')
            })
        };
        let explanation = after.strip_prefix([')', '）']).unwrap_or(after);
        if explanation.trim_start().starts_with(is_cjk) && !before.trim_end().ends_with([')', '）'])
        {
            ranking::ENTRY
        } else {
            ranking::TRANSLATION
        }
    }

    fn verify(&self, body: Body<'_>) -> Option<Evidence> {
        let mut evidence = Evidence::default();
        let mut matched = 0;
        for term in self.terms() {
            let before = evidence.count;
            let cjk = term.starts_with(is_cjk);
            for range in body.occurrences(term, self.boundaries) {
                evidence.count += 1;
                if cjk && evidence.entry < ranking::ENTRY {
                    evidence.entry = evidence.entry.max(self.entry_score(body.text, range));
                }
            }
            if evidence.count > before {
                matched += 1;
            } else if self.aliases.is_none() {
                return None;
            }
        }
        evidence.both = self.aliases.is_some() && matched == 2;
        (matched != 0).then_some(evidence)
    }

    fn score(
        &self,
        doc: &TantivyDocument,
        f: &Fields,
        body: Body<'_>,
        bm25: f32,
        evidence: Evidence,
    ) -> Result<f32, IndexError> {
        let quality = |original: &str| {
            let normalized = Normalized::new(original, false);
            let field = Body::normalized(&normalized);
            let quality_of = |term: &str| {
                let s = field.text;
                if s == term {
                    ranking::WHOLE
                } else if let Some(first) = field.occurrences(term, self.boundaries).next() {
                    if (term.starts_with(is_cjk)
                        && !s[..first.start].ends_with(is_cjk)
                        && !s[first.end..].starts_with(is_cjk))
                        || (first.start == 0 && !s[first.end..].starts_with(char::is_alphanumeric))
                    {
                        ranking::PREFIX_BOUNDARY
                    } else if first.start == 0 {
                        ranking::PREFIX
                    } else {
                        ranking::SUBSTRING
                    }
                } else {
                    0.0
                }
            };
            let mut best = quality_of(&self.phrase);
            if let Some(names) = &self.aliases {
                for name in names {
                    best = best.max(quality_of(name));
                }
            }
            best
        };
        let title = quality(value(doc, f.display)?);
        let heading = doc
            .get_all(f.display_headings)
            .filter_map(|v| v.as_str())
            .map(quality)
            .fold(0.0, f32::max);
        let depth = doc.get_all(f.trail).count();
        let parent = if title > 0.0 && depth > 1 {
            // 上级目录的整词命中和整条目录路径的主题覆盖率取较高者。
            // 目录层数本身不应给深层条目带来更多分数。
            let mut best = 0.0_f32;
            let mut matched = 0;
            for section in doc
                .get_all(f.trail)
                .take(depth - 1)
                .filter_map(|v| v.as_str())
            {
                let q = quality(section);
                best = best.max(q);
                matched += usize::from(q > 0.0);
            }
            best.max(matched as f32 / (depth - 1) as f32)
        } else {
            0.0
        };
        // BM25 对高频词很快饱和。用对数词频区分同名条目，目录较浅的主题页优先于细目。
        let overview = if depth > 0 && title > 0.0 {
            ranking::OVERVIEW / depth.saturating_sub(1).max(1) as f32
        } else {
            0.0
        };
        let phrase = if self.aliases.is_none()
            && self.parts.len() > 1
            && body
                .occurrences(&self.phrase, self.boundaries)
                .next()
                .is_some()
        {
            ranking::PHRASE
        } else {
            1.0
        };
        // 单字很容易碰巧是小标题的首字，降低这种前缀命中的影响。
        let heading_weight = if self.phrase.chars().count() == 1 {
            ranking::SINGLE_HEADING
        } else {
            ranking::HEADING
        };
        // 防止大型附录仅凭篇幅霸占前列；对超长页的额外词频奖励做长度归一。
        let frequency = (evidence.count as f32
            / (1.0 + body.text.len() as f32 / ranking::LENGTH_BYTES))
            .ln_1p();
        let score = bm25.sqrt() * ranking::BM25
            + title * ranking::TITLE
            + heading * heading_weight
            + overview
            + parent * ranking::PARENT
            + frequency * ranking::FREQUENCY;
        // 短标题重名率高，长名称完全相等才给额外的专名奖励。
        let title_bonus =
            if title == ranking::WHOLE && self.phrase.chars().count() >= ranking::NAME_LENGTH {
                ranking::EXACT_TITLE
            } else {
                0.0
            };
        // 标题或小标题已有命中时不重复计算正文同名条目的奖励。
        let entry = if title > 0.0 || heading > 0.0 {
            0.0
        } else {
            evidence.entry
        };
        let bilingual = if evidence.both { ranking::BOTH } else { 0.0 };
        let confidence = if self.aliases.is_some() && !evidence.both {
            ranking::ONE_NAME
        } else {
            1.0
        };
        Ok((score + title_bonus + entry + bilingual) * phrase * confidence)
    }

    fn locations(&self, body: Body<'_>) -> (u32, Vec<Range<usize>>) {
        // 短语优先。多词散布在正文中时分别高亮，引用只截取实际存在的连续文本。
        let parts = if self.boundaries != Boundaries::Words
            || (self.parts.len() > 1
                && body
                    .occurrences(&self.phrase, self.boundaries)
                    .next()
                    .is_some())
        {
            std::slice::from_ref(&self.phrase)
        } else {
            self.terms()
        };
        let mut count = 0u32;
        let mut ranges = Vec::new();
        for part in parts {
            for (i, range) in body.occurrences(part, self.boundaries).enumerate() {
                count = count.saturating_add(1);
                if i < 128 {
                    ranges.push(range);
                }
            }
        }
        ranges.sort_unstable_by_key(|r| r.start);
        ranges.truncate(128);
        ranges.dedup_by(|next, prev| {
            if next.start < prev.end {
                prev.end = prev.end.max(next.end);
                true
            } else {
                false
            }
        });
        (count, ranges)
    }

    fn page_matches(&self, body: Body<'_>) -> (u32, Vec<Range<usize>>) {
        let mut count = 0u32;
        let mut ranges = Vec::new();
        for term in self.terms() {
            for (i, range) in body.find(term, self.boundaries, true).enumerate() {
                count = count.saturating_add(1);
                if i < MAX_PAGE_MATCHES {
                    ranges.push(range);
                }
            }
        }
        ranges.sort_unstable_by_key(|r| (r.start, r.end));
        ranges.truncate(MAX_PAGE_MATCHES);
        (count, ranges)
    }
}

fn value(doc: &TantivyDocument, field: Field) -> Result<&str, IndexError> {
    doc.get_first(field)
        .and_then(|v| v.as_str())
        .ok_or_else(|| corrupt("缺少文档字段"))
}

fn before(s: &str, end: usize, n: usize) -> usize {
    s[..end].char_indices().rev().nth(n - 1).map_or(0, |p| p.0)
}

fn after(s: &str, start: usize, n: usize) -> usize {
    s[start..]
        .char_indices()
        .nth(n)
        .map_or(s.len(), |p| start + p.0)
}

fn capped_end(s: &str, focus: &Range<usize>, cap: usize) -> Result<usize, IndexError> {
    let text = s
        .get(focus.clone())
        .ok_or_else(|| corrupt("原文偏移无效"))?;
    Ok(if text.len() <= cap {
        focus.end
    } else {
        focus.start + after(text, 0, cap)
    })
}

fn quote(s: &str, focus: &Range<usize>, context: usize) -> Result<TextQuote, IndexError> {
    // 引用与其相邻上下文均来自原文。截短后仍保留定位起点，progress 可兜底。
    let end = capped_end(s, focus, 512)?;
    Ok(TextQuote {
        prefix: s[before(s, focus.start, context)..focus.start].into(),
        exact: s[focus.start..end].into(),
        suffix: s[end..after(s, end, context)].into(),
    })
}

fn snippet_bounds(
    original: &str,
    focus: &Range<usize>,
    before_chars: usize,
    after_chars: usize,
    match_chars: usize,
) -> Result<Range<usize>, IndexError> {
    let start = before(original, focus.start, before_chars);
    let mut end = capped_end(original, focus, match_chars)?;
    if end == focus.end {
        end = after(original, end, after_chars);
    }
    Ok(start..end)
}

fn page_matches(
    original: &str,
    locator: &Locator,
    ranges: Vec<Range<usize>>,
    chars: usize,
) -> Result<Vec<SearchMatch>, IndexError> {
    let mut cursor = 0;
    let mut offset = 0;
    ranges
        .into_iter()
        .map(|range| {
            offset += original
                .get(cursor..range.start)
                .ok_or_else(|| corrupt("原文偏移无效"))?
                .chars()
                .count();
            cursor = range.start;
            let item = Locator {
                // bridge 在去除空白后比较至多 128 个 UTF-16 单元的上下文。
                quote: Some(quote(original, &range, 128)?),
                progress: Some(offset as f32 / chars as f32),
                ..locator.clone()
            };
            let bounds = snippet_bounds(original, &range, 24, 36, 100)?;
            let start = bounds.start;
            let end = bounds.end;
            Ok(SearchMatch {
                snippet: Snippet {
                    text: original[bounds].into(),
                    highlights: vec![(range.start - start, range.end.min(end) - start)],
                },
                locator: item,
            })
        })
        .collect()
}

fn hit(
    index: &BookIndex,
    request: &Request,
    stable: bool,
    single: Option<char>,
    score: f32,
    addr: DocAddress,
) -> Result<SearchHit, IndexError> {
    let doc = index
        .searcher
        .doc::<TantivyDocument>(addr)
        .map_err(corrupt)?;
    let f = &index.fields;
    let path = value(&doc, f.path)?.to_owned();

    let original = doc
        .get_first(f.original)
        .and_then(|v| v.as_str())
        .unwrap_or(value(&doc, f.body)?);
    let folded = stable.then(|| Normalized::new(original, true));
    let (body, aligned) = if let Some(folded) = &folded {
        (Body::normalized(folded), folded.aligned)
    } else {
        let body = Body::read(&doc, f)?;
        (body, original == body.text && body.interior.is_empty())
    };
    let (match_count, mut ranges) = request.locations(body);
    // 单字的词级命中可能只覆盖同一页中的部分字形（如「乾坤 干」）。
    // 只对保存了字级差异的返回页补齐逐处定位，旧摘要、计数及打分仍用首选词形。
    let supplement = single.filter(|_| !stable && doc.get_first(f.stable_expanded).is_some());
    let (matches_total, detailed_ranges) = if let Some(single) = supplement {
        if !aligned {
            original_ranges(original, false, &mut ranges);
        }
        single_matches(original, single, MAX_PAGE_MATCHES)
    } else {
        let (count, details) = request.page_matches(body);
        let legacy_len = ranges.len();
        ranges.extend(details);
        if !aligned {
            original_ranges(original, stable, &mut ranges);
        }
        (count, ranges.split_off(legacy_len))
    };
    if !aligned {
        ranges.dedup();
    }
    let focus = ranges.first().ok_or_else(|| corrupt("找不到命中位置"))?;
    let chars = original.chars().count();
    let mut locator = Locator::page(index.book.clone(), &path);
    let matches = page_matches(original, &locator, detailed_ranges, chars)?;
    locator.quote = Some(quote(original, focus, 32)?);
    locator.progress = Some(original[..focus.start].chars().count() as f32 / chars as f32);
    locator.validate().map_err(corrupt)?;
    let bounds = snippet_bounds(original, focus, 40, 72, 144)?;
    let start = bounds.start;
    let end = bounds.end;
    let snippet = Snippet {
        text: original[bounds].into(),
        highlights: ranges
            .iter()
            .filter(|r| r.start >= start && r.start < end)
            .map(|r| (r.start - start, r.end.min(end) - start))
            .collect(),
    };
    Ok(SearchHit {
        book: index.book.clone(),
        path,
        title: value(&doc, f.display)?.to_owned(),
        section_path: doc
            .get_all(f.trail)
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect(),
        snippet,
        locator,
        match_count,
        matches,
        matches_total,
        score,
    })
}

pub(super) fn search(index: &BookIndex, query: &SearchQuery) -> Result<SearchResults, IndexError> {
    let request = Request::parse(query, false)?;
    if request.parts.is_empty() {
        return Ok(SearchResults {
            total_pages: 0,
            hits: vec![],
        });
    }
    let stable = Request::parse(query, true)?;
    let fields = &index.fields;
    let single_cjk = |s: &str| {
        let mut chars = s.chars();
        chars
            .next()
            .filter(|&c| is_cjk(c) && chars.next().is_none())
    };
    // 单查原字可能被简化，而它在一个有上下文的词中会保留原形。
    let raw = query.text.trim();
    let literal = (single_cjk(raw).is_some() && raw != request.phrase)
        .then(|| Request::from_phrase(raw.to_owned(), request.boundaries == Boundaries::Exact))
        .transpose()?;
    let different = request.phrase != stable.phrase;
    let mut alternatives: Vec<Box<dyn Query>> = vec![Box::new(request.recall(fields, false))];
    if let Some(raw) = &literal {
        alternatives.push(Box::new(raw.recall(fields, false)));
    }
    let can_fallback = stable.phrase.chars().any(is_cjk);
    let single = single_cjk(&stable.phrase);
    if can_fallback {
        alternatives.push(Box::new(BoostQuery::new(
            Box::new(stable.recall(fields, true)),
            ranking::STABLE_RECALL,
        )));
        if different {
            // 没有字级补充倒排的页面，两种正文相同。
            alternatives.push(Box::new(BoostQuery::new(
                Box::new(stable.recall(fields, false)),
                ranking::STABLE_RECALL,
            )));
        }
    }
    let mut clauses: Vec<(Occur, Box<dyn Query>)> =
        vec![(Occur::Must, Box::new(BooleanQuery::union(alternatives)))];
    if let Scope::TocSubtree(node) = query.scope {
        let term = Term::from_facet(fields.ancestors, &facet(node));
        clauses.push((
            Occur::Must,
            Box::new(TermQuery::new(term, IndexRecordOption::Basic)),
        ));
    }
    let recall = BooleanQuery::new(clauses);
    let searcher = &index.searcher;
    let limit = (searcher.num_docs() as usize).max(1);
    let mut candidates = searcher
        .search(&recall, &TopDocs::with_limit(limit).order_by_score())
        .map_err(corrupt)?;
    // 按段内物理顺序读取，复用文档块。先校验全部候选，再截取前 k 条。
    candidates.sort_unstable_by_key(|p| p.1);
    let mut total_pages = 0;
    let mut ranked = Vec::new();
    for (bm25, addr) in candidates {
        let doc = searcher.doc::<TantivyDocument>(addr).map_err(corrupt)?;
        let body = Body::read(&doc, fields)?;
        let direct = literal
            .iter()
            .chain([&request])
            .find_map(|req| req.verify(body).map(|evidence| (req, evidence)));
        if direct.is_none() {
            if !can_fallback {
                continue;
            }
            // 字级正文与词级相同的页面无需重做归一。其余页面的单字倒排已保证
            // 命中（展开边界除外），只为实际返回的几页计算原文区间。
            if let Some(expanded) = doc
                .get_first(fields.stable_expanded)
                .and_then(|v| v.as_bool())
            {
                if single.is_none() || expanded || !body.interior.is_empty() {
                    let original = doc
                        .get_first(fields.original)
                        .and_then(|v| v.as_str())
                        .unwrap_or(body.text);
                    let folded = Normalized::new(original, true);
                    if stable.verify(Body::normalized(&folded)).is_none() {
                        continue;
                    }
                }
            } else if !different || stable.verify(body).is_none() {
                continue;
            }
        }
        total_pages += 1;
        // 零页请求仍要完成原文校验，但无需读取标题、计算权重或保存待排序的页面。
        if query.limit == 0 {
            continue;
        }
        let (score, matched, by_char) = if let Some((matched, evidence)) = direct {
            (
                matched.score(&doc, fields, body, bm25, evidence)?,
                matched,
                false,
            )
        } else {
            (ranking::STABLE_RECALL, &stable, true)
        };
        ranked.push((
            score,
            addr,
            value(&doc, fields.path)?.to_owned(),
            matched,
            by_char,
        ));
    }
    ranked.sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.2.cmp(&b.2)));
    let hits = ranked
        .into_iter()
        .take(query.limit)
        .map(|(score, addr, _, req, by_char)| hit(index, req, by_char, single, score, addr))
        .collect::<Result<_, _>>()?;
    Ok(SearchResults { total_pages, hits })
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use chimera_locator::BookId;

    use super::*;
    use crate::PageInput;

    #[test]
    fn overlapping_candidates_do_not_rescan_long_matches() {
        for repeats in [66, 660] {
            let term = format!("a{}", " aa".repeat(repeats));
            let text = format!("求救 {}a", "aa ".repeat(10_000));
            let body = Body {
                text: &text,
                interior: &[],
            };
            for overlaps in [false, true] {
                assert_eq!(body.find(&term, Boundaries::Words, overlaps).count(), 0);
            }
            // 每一处候选都被左词界拒绝。累计从重试游标到下一个候选末尾的字节数，
            // 即便查询变长，仍应只扫一遍正文。
            let mut candidates = Candidates::new(&text, &term);
            let mut bytes = 0;
            let mut count = 0;
            loop {
                let start = candidates.cursor;
                let Some(range) = candidates.next() else {
                    break;
                };
                bytes += range.end - start;
                count += 1;
                candidates.retry(1);
            }
            assert_eq!(count, 10_000 - repeats);
            assert!(bytes <= text.len(), "{bytes} bytes in {} bytes", text.len());
        }
    }

    #[test]
    fn long_overlaps_preserve_expansion_boundaries_and_nonoverlapping_counts() {
        // 开头的 s + 63 个 s 会切开 ß，第二个 s 才是合法起点。
        let normalized =
            Normalized::new(&format!("🎲s{}中{}", "ß".repeat(40), "s".repeat(65)), false);
        let body = Body::normalized(&normalized);
        let term = "s".repeat(64);
        assert_eq!(
            body.occurrences(&term, Boundaries::Exact)
                .collect::<Vec<_>>(),
            [5..69, 88..152]
        );
        let mut expected = (5..=21).step_by(2).map(|i| i..i + 64).collect::<Vec<_>>();
        expected.extend([88..152, 89..153]);
        assert_eq!(
            body.find(&term, Boundaries::Exact, true)
                .collect::<Vec<_>>(),
            expected
        );

        // 多字节字符中间不能成为下一处命中的起点。
        let normalized = Normalized::new(&"星图".repeat(30), false);
        let body = Body::normalized(&normalized);
        let term = "星图".repeat(15);
        assert_eq!(body.occurrences(&term, Boundaries::Words).count(), 2);
        assert_eq!(body.find(&term, Boundaries::Words, true).count(), 16);
    }

    #[test]
    fn a_long_rejected_name_can_overlap_the_only_valid_name() {
        let term = format!("{}sos", "sos ".repeat(12));
        let text = format!("🎲xsos {term}");
        let body = Body {
            text: &text,
            interior: &[],
        };
        for overlaps in [false, true] {
            let mut hits = body.find(&term, Boundaries::Words, overlaps);
            assert_eq!(hits.next(), Some("🎲xsos ".len()..text.len()));
            assert_eq!(hits.next(), None);
        }
    }

    #[test]
    #[ignore = "合成单页基准，使用 --release --ignored --nocapture"]
    fn repeated_phrase_benchmark() {
        fn median(mut run: impl FnMut()) -> Duration {
            run();
            let mut times = [Duration::ZERO; 5];
            for elapsed in &mut times {
                let start = Instant::now();
                run();
                *elapsed = start.elapsed();
            }
            times.sort_unstable();
            times[2]
        }

        for size in [100_000, 1_000_000] {
            let text = format!("求救 {}A", "AA ".repeat(size));
            let normalized = Normalized::new(&text, false);
            let body = Body::normalized(&normalized);
            let dir = tempfile::tempdir().unwrap();
            let page = PageInput {
                path: "/test.htm".into(),
                text,
                ..PageInput::default()
            };
            let index = BookIndex::create(
                &dir.path().join("index"),
                BookId::from_content(b"synthetic"),
                [Ok(page)],
                1,
                &|_, _| {},
            )
            .unwrap();
            for repeats in [0, 66, 660] {
                let query = SearchQuery {
                    text: if repeats == 0 {
                        "求救".into()
                    } else {
                        format!("求救 A{}", " AA".repeat(repeats))
                    },
                    mode: MatchMode::Relevance,
                    scope: Scope::Book,
                    limit: 20,
                };
                let request = Request::parse(&query, false).unwrap();
                let term = request.terms().last().unwrap();
                let scan = median(|| {
                    assert_eq!(
                        body.occurrences(term, request.boundaries).count(),
                        usize::from(repeats == 0)
                    );
                });
                let search = median(|| {
                    let result = index.search(&query).unwrap();
                    assert_eq!(result.total_pages, 1);
                    let hit = &result.hits[0];
                    assert_eq!((hit.match_count, hit.matches_total), (1, 1));
                    assert_eq!(hit.locator.quote.as_ref().unwrap().exact, "求救");
                });
                eprintln!(
                    "text={} query={} term={} scan={scan:?} search={search:?}",
                    body.text.len(),
                    query.text.len(),
                    term.len()
                );
            }
        }
    }
}
