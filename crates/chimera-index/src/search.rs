use std::ops::Range;

use chimera_locator::{Locator, TextQuote};
use tantivy::collector::TopDocs;
use tantivy::query::{AllQuery, BooleanQuery, BoostQuery, Occur, Query, TermQuery};
use tantivy::schema::{Field, IndexRecordOption, Value};
use tantivy::{DocAddress, TantivyDocument, Term};

use super::analyzer::{is_cjk, normalize, original_ranges};
use super::storage::{Fields, corrupt, facet};
use super::{
    BookIndex, IndexError, MatchMode, Scope, SearchHit, SearchQuery, SearchResults, Snippet,
};

// 正文校验、计数与高亮共用相同的词界。精确短语还允许单词内部的子串。
fn occurrences<'a>(
    text: &'a str,
    term: &'a str,
    exact: bool,
) -> impl Iterator<Item = Range<usize>> + 'a {
    let latin = |c: char| c.is_alphanumeric() && !is_cjk(c);
    let left = !exact && term.starts_with(latin);
    let right = !exact && term.ends_with(latin);
    memchr::memmem::find_iter(text.as_bytes(), term).filter_map(move |i| {
        let end = i + term.len();
        if (left && text[..i].ends_with(latin)) || (right && text[end..].starts_with(latin)) {
            None
        } else {
            Some(i..end)
        }
    })
}

struct Request {
    phrase: String,
    parts: Vec<String>,
    exact: bool,
}

impl Request {
    fn parse(query: &SearchQuery) -> Result<Self, IndexError> {
        let input = query.text.trim();
        if input.len() > 4096 {
            return Err(IndexError::InvalidQuery("查询超过 4096 字节".into()));
        }
        let phrase = normalize(input);
        let mut parts = Vec::new();
        // 中西文交界也当作词界。普通模式要求每个连续词在正文中出现。
        for word in phrase.split(|c: char| !c.is_alphanumeric() && !is_cjk(c)) {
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
        parts.sort();
        parts.dedup();
        if parts.is_empty() || parts.iter().map(|s| s.chars().count()).sum::<usize>() > 512 {
            return Err(IndexError::InvalidQuery(
                "需要 1 到 512 个可检索字符".into(),
            ));
        }
        Ok(Self {
            phrase,
            parts,
            exact: query.mode == MatchMode::ExactPhrase,
        })
    }

    fn recall(&self, fields: &Fields, scope: &Scope) -> BooleanQuery {
        let mut clauses: Vec<(Occur, Box<dyn Query>)> = Vec::new();
        let mut terms = Vec::new();
        for word in &self.parts {
            let mut chars = word.char_indices();
            let Some((_, first)) = chars.next() else {
                continue;
            };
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
            let primary = if single { fields.singles } else { fields.body };
            let term = |field| {
                Box::new(TermQuery::new(
                    Term::from_field_text(field, text),
                    IndexRecordOption::WithFreqs,
                ))
            };
            // 短语的拉丁首尾可能落在一个更长的词中，最终由子串验证判定。
            let occur = if self.exact && !cjk {
                Occur::Should
            } else {
                Occur::Must
            };
            clauses.push((occur, term(primary)));
            // 短语的部分二元组出现在标题中并不能说明短语命中标题。
            // 精确模式只在下方按完整短语加权。
            if self.exact {
                continue;
            }
            for (field, weight) in [
                (fields.title, 2.0),
                (fields.headings, 1.5),
                (fields.section, 0.65),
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
        if let Scope::TocSubtree(node) = scope {
            let term = Term::from_facet(fields.ancestors, &facet(*node));
            clauses.push((
                Occur::Must,
                Box::new(TermQuery::new(term, IndexRecordOption::Basic)),
            ));
        }
        BooleanQuery::new(clauses)
    }

    fn score(
        &self,
        doc: &TantivyDocument,
        f: &Fields,
        body: &str,
        bm25: f32,
    ) -> Result<Option<f32>, IndexError> {
        let mut count = 0;
        if self.exact {
            count = occurrences(body, &self.phrase, true).count();
            if count == 0 {
                return Ok(None);
            }
        } else {
            for part in &self.parts {
                let n = occurrences(body, part, false).count();
                if n == 0 {
                    return Ok(None);
                }
                count += n;
            }
        }
        let quality = |s: &str| {
            if s == self.phrase {
                1.0
            } else if let Some(found) = s.find(&self.phrase) {
                if found == 0 && !s[self.phrase.len()..].starts_with(char::is_alphanumeric) {
                    0.95
                } else if found == 0 {
                    0.65
                } else {
                    0.4
                }
            } else {
                0.0
            }
        };
        let title = quality(value(doc, f.title)?);
        let heading = doc
            .get_all(f.headings)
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
                let q = quality(&normalize(section));
                best = best.max(q);
                matched += usize::from(q > 0.0);
            }
            best.max(matched as f32 / (depth - 1) as f32)
        } else {
            0.0
        };
        // BM25 对高频词很快饱和。用对数词频区分同名条目，目录较浅的主题页优先于细目。
        let overview = if depth > 0 && title > 0.0 {
            24.0 / depth.saturating_sub(1).max(1) as f32
        } else {
            0.0
        };
        let phrase = if self.parts.len() > 1
            && occurrences(body, &self.phrase, self.exact).next().is_some()
        {
            1.5
        } else {
            1.0
        };
        // 单字很容易碰巧是小标题的首字，降低这种前缀命中的影响。
        let heading_weight = if self.phrase.chars().count() == 1 {
            8.0
        } else {
            22.0
        };
        // 防止大型附录仅凭篇幅霸占前列；对超长页的额外词频奖励做长度归一。
        let frequency = (count as f32 / (1.0 + body.len() as f32 / 65536.0)).ln_1p();
        let score = bm25.sqrt() * 2.0
            + title * 16.0
            + heading * heading_weight
            + overview
            + parent * 12.0
            + frequency * 2.0;
        Ok(Some(score * phrase))
    }

    fn locations(&self, body: &str) -> (u32, Vec<Range<usize>>) {
        // 短语优先。多词散布在正文中时分别高亮，引用只截取实际存在的连续文本。
        let parts = if self.exact
            || (self.parts.len() > 1 && occurrences(body, &self.phrase, false).next().is_some())
        {
            std::slice::from_ref(&self.phrase)
        } else {
            &self.parts
        };
        let mut count = 0u32;
        let mut ranges = Vec::new();
        for part in parts {
            for (i, range) in occurrences(body, part, self.exact).enumerate() {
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

fn hit(
    index: &BookIndex,
    request: &Request,
    score: f32,
    addr: DocAddress,
) -> Result<SearchHit, IndexError> {
    let doc = index
        .searcher
        .doc::<TantivyDocument>(addr)
        .map_err(corrupt)?;
    let f = &index.fields;
    let path = value(&doc, f.path)?.to_owned();
    let body = value(&doc, f.body)?;
    let (match_count, mut ranges) = request.locations(body);
    let original = doc
        .get_first(f.original)
        .and_then(|v| v.as_str())
        .unwrap_or(body);
    if original != body {
        original_ranges(original, &mut ranges);
    }
    let focus = ranges.first().ok_or_else(|| corrupt("找不到命中位置"))?;
    let exact = original
        .get(focus.clone())
        .ok_or_else(|| corrupt("原文偏移无效"))?;
    let mut locator = Locator::page(index.book.clone(), &path);
    locator.quote = Some(TextQuote {
        prefix: original[before(original, focus.start, 32)..focus.start].into(),
        exact: exact.into(),
        suffix: original[focus.end..after(original, focus.end, 32)].into(),
    });
    locator.progress =
        Some(original[..focus.start].chars().count() as f32 / original.chars().count() as f32);
    locator.validate().map_err(corrupt)?;
    let start = before(original, focus.start, 40);
    let end = after(original, focus.end, 72);
    let snippet = Snippet {
        text: original[start..end].into(),
        highlights: ranges
            .iter()
            .filter(|r| r.start >= start && r.end <= end)
            .map(|r| (r.start - start, r.end - start))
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
        score,
    })
}

pub(super) fn search(index: &BookIndex, query: &SearchQuery) -> Result<SearchResults, IndexError> {
    let request = Request::parse(query)?;
    let recall = request.recall(&index.fields, &query.scope);
    let searcher = &index.searcher;
    let limit = (searcher.num_docs() as usize).max(1);
    let mut candidates = searcher
        .search(&recall, &TopDocs::with_limit(limit).order_by_score())
        .map_err(corrupt)?;
    // 按段内物理顺序读取，复用文档块。先校验全部候选，再截取前 k 条。
    candidates.sort_unstable_by_key(|p| p.1);
    let mut ranked = Vec::new();
    for (bm25, addr) in candidates {
        let doc = searcher.doc::<TantivyDocument>(addr).map_err(corrupt)?;
        let body = value(&doc, index.fields.body)?;
        if let Some(score) = request.score(&doc, &index.fields, body, bm25)? {
            ranked.push((score, addr, value(&doc, index.fields.path)?.to_owned()));
        }
    }
    ranked.sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.2.cmp(&b.2)));
    let total_pages = ranked.len();
    let hits = ranked
        .into_iter()
        .take(query.limit)
        .map(|(score, addr, _)| hit(index, &request, score, addr))
        .collect::<Result<_, _>>()?;
    Ok(SearchResults { total_pages, hits })
}
