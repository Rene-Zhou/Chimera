//! CLI 与 MCP 共用的书库查询、检索、阅读及引用操作。

use std::fmt::Write as _;
use std::io::{self, Write as _};
use std::ops::Range;

use anyhow::Context;
use chimera_chm::Entry;
use chimera_content::path::LinkTarget;
use chimera_index::{
    BookIndex, CacheEntry, CacheMiss, IndexError, MatchMode, PageInput, PageSourceError, Scope,
    SearchQuery,
};
use chimera_locator::{DEEP_LINK_PREFIX, Locator, TextQuote};
use clap::Args;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::book::{Book, Toc, index_paths, is_page, open_store};

#[cfg(test)]
mod cache_tests;

pub(crate) const SCHEMA_VERSION: u32 = 1;
const DEFAULT_LIMIT: usize = 20;
const DEFAULT_MAX_CHARS: usize = 4000;
const MAX_LIMIT: usize = 100;
const MAX_READ_CHARS: usize = 20_000;
// extract_text 只扫描前 16 MiB；该上限覆盖可继续分页的正文。
const MAX_OFFSET: usize = 16 * 1024 * 1024;
pub(crate) const MAX_ARG_CHARS: usize = 4096;
const MAX_LOCATOR_CHARS: usize = 40_000;
const MAX_QUOTE_CHARS: usize = 500;
const QUOTE_CONTEXT_CHARS: usize = 32;
const MAX_RANGE_CHARS: usize = 32;

#[derive(Debug, thiserror::Error)]
pub(crate) enum Failure {
    #[error("{0}")]
    Usage(String),
    #[error("{0:#}")]
    Book(anyhow::Error),
    #[error("{0}")]
    Missing(String),
    #[error("{0}")]
    MissingBook(String),
    #[error("{0:#}")]
    Index(anyhow::Error),
    #[error("{0:#}")]
    Other(#[from] anyhow::Error),
}

impl Failure {
    pub(crate) fn code(&self) -> u8 {
        match self {
            Self::Other(_) => 1,
            Self::Usage(_) => 2,
            Self::Book(_) => 3,
            Self::Missing(_) | Self::MissingBook(_) => 4,
            Self::Index(_) => 5,
        }
    }

    pub(crate) fn category(&self) -> &'static str {
        match self {
            Self::Other(_) => "internal_error",
            Self::Usage(_) => "invalid_argument",
            Self::Book(_) => "book_open_error",
            Self::Missing(_) => "not_found",
            Self::MissingBook(_) => "book_not_found",
            Self::Index(_) => "index_error",
        }
    }
}

pub(crate) type Result<T> = std::result::Result<T, Failure>;

pub(crate) struct Report {
    pub(crate) data: Value,
    pub(crate) human: String,
}

impl Report {
    pub(crate) fn new(mut data: Value, human: String) -> Self {
        data["schema_version"] = SCHEMA_VERSION.into();
        Self { data, human }
    }
}

#[derive(Args, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct BookArgs {
    /// CHM file path, library BookId, or exact library title (at most 4096 characters).
    #[schemars(length(max = MAX_ARG_CHARS))]
    book: String,
}

#[derive(Args, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct SearchArgs {
    /// CHM file path, library BookId, or exact library title (at most 4096 characters).
    #[schemars(length(max = MAX_ARG_CHARS))]
    book: String,
    /// Nonempty text to find in the book (at most 4096 UTF-8 bytes).
    #[schemars(length(min = 1, max = MAX_ARG_CHARS))]
    query: String,
    /// TOC node ID, title, or /Parent/Child breadcrumb (at most 4096 characters).
    #[arg(long, value_name = "NODE")]
    #[schemars(length(max = MAX_ARG_CHARS))]
    scope: Option<String>,
    /// Require a contiguous phrase, ignoring case and simplified/traditional differences.
    #[arg(long)]
    #[serde(default)]
    exact: bool,
    /// Maximum hits to return, from 0 to 100 (0 counts matching pages only).
    #[arg(long, default_value_t = DEFAULT_LIMIT)]
    #[serde(default = "default_limit")]
    #[schemars(range(min = 0, max = MAX_LIMIT))]
    limit: usize,
}

fn default_limit() -> usize {
    DEFAULT_LIMIT
}

#[derive(Args, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReadArgs {
    /// Book selector (at most 4096 characters). May be omitted for a registered Locator.
    #[schemars(length(max = MAX_ARG_CHARS))]
    book: Option<String>,
    /// Internal page path with optional #fragment (at most 4096 characters).
    #[schemars(length(max = MAX_ARG_CHARS))]
    target: Option<String>,
    /// Locator JSON or chimera://open deep link (at most 40000 characters). Replaces the page path.
    ///
    /// Decoded path, fragment, CSS and each quote field may contain up to 4096 characters.
    #[arg(long, conflicts_with = "target")]
    #[schemars(length(max = MAX_LOCATOR_CHARS))]
    locator: Option<String>,
    /// Maximum Unicode characters to return, from 1 to 20000.
    #[arg(long, default_value_t = DEFAULT_MAX_CHARS)]
    #[serde(default = "default_max_chars")]
    #[schemars(range(min = 1, max = MAX_READ_CHARS))]
    max_chars: usize,
    /// Page offset from 0 to 16777216 characters. Defaults to the Locator position or page start.
    #[arg(long)]
    #[schemars(range(min = 0, max = MAX_OFFSET))]
    offset: Option<usize>,
}

fn default_max_chars() -> usize {
    DEFAULT_MAX_CHARS
}

#[derive(Args, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ResolveArgs {
    /// CHM file path, library BookId, or exact library title (at most 4096 characters).
    #[schemars(length(max = MAX_ARG_CHARS))]
    book: String,
    /// Href or internal path to resolve (at most 4096 characters).
    #[schemars(length(max = MAX_ARG_CHARS))]
    href: String,
    /// Containing page for a relative href (at most 4096 characters).
    #[arg(long)]
    #[schemars(length(max = MAX_ARG_CHARS))]
    base: Option<String>,
}

#[derive(Args, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct CiteArgs {
    /// CHM file path, library BookId, or exact library title (at most 4096 characters).
    #[schemars(length(max = MAX_ARG_CHARS))]
    book: String,
    /// Internal page path with optional #fragment (at most 4096 characters).
    #[schemars(length(max = MAX_ARG_CHARS))]
    target: String,
    /// Verbatim text from read (1 to 500 characters). Use --range for repeated passages.
    #[arg(long, required_unless_present = "range", conflicts_with = "range")]
    #[schemars(length(min = 1, max = MAX_QUOTE_CHARS))]
    quote: Option<String>,
    /// START:END from read (end exclusive, max offset 16777216, max span 500, max length 32).
    #[arg(long, value_name = "START:END")]
    #[schemars(length(max = MAX_RANGE_CHARS))]
    range: Option<String>,
}

pub(crate) fn check_length(name: &str, value: &str, max: usize) -> Result<()> {
    if value.chars().nth(max).is_some() {
        return Err(Failure::Usage(format!(
            "{name} must be at most {max} characters"
        )));
    }
    Ok(())
}

pub(crate) fn info(args: BookArgs) -> Result<Report> {
    let book = Book::open(&args.book)?;
    let system = book.chm.system().map_err(|e| Failure::Book(e.into()))?;
    let keyword_count = book
        .chm
        .index()
        .map_err(|e| Failure::Book(e.into()))?
        .items
        .len();
    let title = system
        .title
        .as_deref()
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| {
            book.file
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or("Untitled")
        });
    let default_topic = system.default_topic.as_deref().map(|raw| {
        book.local("/", raw).map_or_else(
            || raw.to_owned(),
            |(entry, fragment)| address(&entry.path, fragment.as_deref()),
        )
    });
    let human = format!(
        "{title}\nBookId: {}\nFile: {}\nDefault page: {}",
        book.id,
        book.file.display(),
        default_topic.as_deref().unwrap_or("—")
    );
    Ok(Report::new(
        json!({
            "book": book.id,
            "file": book.file.to_string_lossy(),
            "title": title,
            "default_topic": default_topic,
            "lcid": system.lcid,
            "entry_count": book.chm.container().entries().len(),
            "keyword_count": keyword_count,
            "encoding": book.chm.default_encoding().map_err(|e| Failure::Book(e.into()))?.name(),
        }),
        human,
    ))
}

pub(crate) fn toc(args: BookArgs) -> Result<Report> {
    let book = Book::open(&args.book)?;
    let toc = Toc::load(&book)?;
    let mut human = String::new();
    for node in &toc.nodes {
        let target = node
            .path
            .as_deref()
            .map(|path| address(path, node.fragment.as_deref()));
        let _ = write!(
            human,
            "{}[{}] {}",
            "  ".repeat(node.depth),
            node.id,
            node.title
        );
        if let Some(target) = target {
            let _ = write!(human, "  {target}");
        }
        human.push('\n');
    }
    if human.is_empty() {
        human.push_str("No table of contents.");
    }
    Ok(Report::new(
        json!({"book": book.id, "nodes": toc.nodes}),
        human.trim_end_matches('\n').into(),
    ))
}

pub(crate) fn search(args: SearchArgs) -> Result<Report> {
    if args.query.len() > MAX_ARG_CHARS || args.query.trim().is_empty() {
        return Err(Failure::Usage(format!(
            "query must be nonempty and at most {MAX_ARG_CHARS} UTF-8 bytes"
        )));
    }
    if args.limit > MAX_LIMIT {
        return Err(Failure::Usage(format!(
            "limit must be between 0 and {MAX_LIMIT}"
        )));
    }
    check_length(
        "scope",
        args.scope.as_deref().unwrap_or_default(),
        MAX_ARG_CHARS,
    )?;
    let book = Book::open(&args.book)?;
    let (root, directory) = index_paths(&book.id).map_err(Failure::Index)?;
    let cache = BookIndex::lookup_cached(&directory, book.id.clone())
        .map_err(|e| Failure::Index(e.into()))?;
    #[cfg(test)]
    if matches!(cache, CacheEntry::Miss(_)) {
        cache_tests::pause_after_miss();
    }
    let id = book.id.clone();
    let (index, scope) = match cache {
        CacheEntry::Hit(index) => {
            let scope = match args.scope.as_deref() {
                Some(scope) => Scope::TocSubtree(Toc::load(&book)?.scope(scope)?),
                None => Scope::Book,
            };
            (index, scope)
        }
        CacheEntry::Miss(miss) => {
            let (book, toc) = book.into_index_snapshot(&root)?;
            let scope = match args.scope.as_deref() {
                Some(scope) => Scope::TocSubtree(toc.scope(scope)?),
                None => Scope::Book,
            };
            (build_index(&book, &toc, miss)?, scope)
        }
    };
    let mode = if args.exact {
        MatchMode::ExactPhrase
    } else {
        MatchMode::Relevance
    };
    let results = index
        .search(&SearchQuery {
            text: args.query,
            mode,
            scope,
            limit: args.limit,
        })
        .map_err(|error| match error {
            IndexError::InvalidQuery(message) => Failure::Usage(message),
            error => Failure::Index(error.into()),
        })?;
    let mut human = format!("{} matching pages", results.total_pages);
    for hit in &results.hits {
        let _ = write!(
            human,
            "\n{}  {}\n  {}",
            hit.title, hit.path, hit.snippet.text
        );
    }
    Ok(Report::new(
        json!({"book": id, "total_pages": results.total_pages, "hits": results.hits}),
        human,
    ))
}

fn build_index(book: &Book, toc: &Toc, miss: CacheMiss) -> Result<BookIndex> {
    let mut entries: Vec<_> = book
        .chm
        .container()
        .entries()
        .iter()
        .filter(|entry| is_page(entry))
        .collect();
    entries.sort_unstable_by_key(|entry| (entry.offset, &entry.path));
    let count = entries.len();
    let _ = writeln!(io::stderr().lock(), "Building index (0/{count} pages)");
    let pages = entries.into_iter().map(|entry| {
        let page = book.page_text(entry).map_err(|error| PageSourceError {
            path: entry.path.clone(),
            message: error.to_string(),
        })?;
        let section_path = toc.section_path(&entry.path, None);
        let title = section_path
            .last()
            .filter(|title| !title.is_empty())
            .cloned()
            .unwrap_or_else(|| display_title(page.title, &entry.path));
        Ok(PageInput {
            path: entry.path.clone(),
            title,
            headings: page.headings,
            text: page.text,
            toc_ancestors: toc.ancestors(&entry.path),
            section_path,
        })
    });
    // 末尾只产出错误，不增加页面计数。复核失败时仍处于临时目录，不能发布。
    let verify = std::iter::once_with(|| {
        book.verify_source().err().map(|error| {
            Err(PageSourceError {
                path: String::new(),
                message: format!("{error:#}"),
            })
        })
    });
    miss.create(pages.chain(verify.flatten()), count, &|done, total| {
        #[cfg(test)]
        cache_tests::after_page(done, total);
        if done != 0 && (done == total || done.is_multiple_of(250)) {
            let _ = writeln!(io::stderr().lock(), "Index: {done}/{total} pages");
        }
    })
    .map_err(|error| Failure::Index(error.into()))
}

fn display_title(title: Option<String>, path: &str) -> String {
    title
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| path.rsplit('/').next().unwrap_or(path).to_owned())
}

fn address(path: &str, fragment: Option<&str>) -> String {
    fragment.map_or_else(|| path.into(), |fragment| format!("{path}#{fragment}"))
}

fn parse_locator(input: &str) -> Result<Locator> {
    let deep_link = input.starts_with(DEEP_LINK_PREFIX);
    let name = if deep_link { "deep link" } else { "locator" };
    check_length(name, input, MAX_LOCATOR_CHARS)?;
    let locator = if deep_link {
        Locator::from_deep_link(input).map_err(|error| Failure::Usage(error.to_string()))?
    } else {
        serde_json::from_str(input)
            .map_err(|error| Failure::Usage(format!("Invalid Locator JSON: {error}")))?
    };
    check_locator_lengths(&locator)?;
    Ok(locator)
}

fn check_locator_lengths(locator: &Locator) -> Result<()> {
    check_length("locator.path", &locator.path, MAX_ARG_CHARS)?;
    check_length(
        "locator.fragment",
        locator.fragment.as_deref().unwrap_or_default(),
        MAX_ARG_CHARS,
    )?;
    check_length(
        "locator.css",
        locator.css.as_deref().unwrap_or_default(),
        MAX_ARG_CHARS,
    )?;
    if let Some(quote) = &locator.quote {
        check_length("locator.quote.exact", &quote.exact, MAX_ARG_CHARS)?;
        check_length("locator.quote.prefix", &quote.prefix, MAX_ARG_CHARS)?;
        check_length("locator.quote.suffix", &quote.suffix, MAX_ARG_CHARS)?;
    }
    Ok(())
}

pub(crate) fn read(args: ReadArgs) -> Result<Report> {
    if !(1..=MAX_READ_CHARS).contains(&args.max_chars) {
        return Err(Failure::Usage(format!(
            "max_chars must be between 1 and {MAX_READ_CHARS}"
        )));
    }
    if args.offset.is_some_and(|offset| offset > MAX_OFFSET) {
        return Err(Failure::Usage(format!(
            "offset must be between 0 and {MAX_OFFSET}"
        )));
    }
    check_length(
        "target",
        args.target.as_deref().unwrap_or_default(),
        MAX_ARG_CHARS,
    )?;
    let locator = args.locator.as_deref().map(parse_locator).transpose()?;
    let (book, entry, fragment) = match (
        args.book.as_deref(),
        args.target.as_deref(),
        locator.as_ref(),
    ) {
        (Some(selector), Some(href), None) => {
            let book = Book::open(selector)?;
            let (entry, fragment) = book.target(href)?;
            let path = entry.path.clone();
            (book, path, fragment)
        }
        (selector, None, Some(locator)) => {
            let book = selector.map_or_else(|| Book::open_registered(&locator.book), Book::open)?;
            if book.id != locator.book {
                return Err(Failure::Missing(
                    "The Locator belongs to a different book".into(),
                ));
            }
            (book, locator.path.clone(), locator.fragment.clone())
        }
        _ => {
            return Err(Failure::Usage(
                "Supply BOOK TARGET or [BOOK] --locator LOCATOR".into(),
            ));
        }
    };
    let entry = book
        .entry(&entry)
        .ok_or_else(|| Failure::Missing(format!("No page matches {entry:?}")))?;
    let page = read_page(&book, entry)?;
    let title = display_title(page.title, &entry.path);
    let text = page.text;
    let total_chars = text.chars().count();
    let offset = args.offset.unwrap_or_else(|| {
        locator
            .as_ref()
            .map_or(0, |loc| locator_offset(&text, total_chars, loc))
    });
    if offset > total_chars {
        return Err(Failure::Usage(format!(
            "Offset exceeds the page length ({total_chars} characters)"
        )));
    }
    let end = total_chars.min(offset.saturating_add(args.max_chars));
    let excerpt = &text[char_byte(&text, offset)..char_byte(&text, end)];
    let next_offset = (end < total_chars).then_some(end);
    let section = Toc::load(&book)?.section_path(&entry.path, fragment.as_deref());
    let mut page_locator = Locator::page(book.id.clone(), &entry.path);
    page_locator.fragment = fragment;
    check_locator_lengths(&page_locator)?;
    page_locator
        .validate()
        .map_err(|error| Failure::Other(error.into()))?;

    let mut human = format!(
        "{title}\n{}",
        address(&entry.path, page_locator.fragment.as_deref())
    );
    if !section.is_empty() {
        let _ = write!(human, "\n{}", section.join(" › "));
    }
    let _ = write!(human, "\n\n{excerpt}");
    if let Some(next) = next_offset {
        let _ = write!(
            human,
            "\n\nContinued at --offset {next} ({total_chars} characters total)"
        );
    }
    Ok(Report::new(
        json!({
            "locator": page_locator, "title": title, "section_path": section, "text": excerpt,
            "offset": offset, "next_offset": next_offset, "total_chars": total_chars,
        }),
        human,
    ))
}

fn read_page(book: &Book, entry: &Entry) -> Result<chimera_content::text::PageText> {
    if !is_page(entry) {
        return Err(Failure::Missing("The target is not an HTML page".into()));
    }
    book.page_text(entry).map_err(Failure::Book)
}

fn locator_offset(text: &str, total_chars: usize, locator: &Locator) -> usize {
    let approximate = locator
        .progress
        .map_or(0, |p| (p as f64 * total_chars as f64).round() as usize);
    let Some(quote) = &locator.quote else {
        return approximate;
    };
    let expected = char_byte(text, approximate);
    let matches_context = |start: usize| {
        text[..start].ends_with(&quote.prefix)
            && text[start + quote.exact.len()..].starts_with(&quote.suffix)
    };
    if text[expected..].starts_with(&quote.exact) && matches_context(expected) {
        return approximate;
    }
    text.match_indices(&quote.exact)
        .min_by_key(|(start, _)| (!matches_context(*start), start.abs_diff(expected)))
        .map_or(approximate, |(start, _)| text[..start].chars().count())
}

fn char_byte(text: &str, offset: usize) -> usize {
    text.char_indices()
        .nth(offset)
        .map_or(text.len(), |(byte, _)| byte)
}

pub(crate) fn cite(args: CiteArgs) -> Result<Report> {
    check_length("target", &args.target, MAX_ARG_CHARS)?;
    check_length(
        "quote",
        args.quote.as_deref().unwrap_or_default(),
        MAX_QUOTE_CHARS,
    )?;
    let selection = match (args.quote.as_deref(), args.range.as_deref()) {
        (Some(quote), None) if !quote.trim().is_empty() => Selection::Quote(quote),
        (None, Some(range)) => Selection::Range(parse_range(range)?),
        _ => {
            return Err(Failure::Usage(
                "Supply either a nonempty quote or a character range".into(),
            ));
        }
    };
    let book = Book::open(&args.book)?;
    let (entry, fragment) = book.target(&args.target)?;
    let page = read_page(&book, entry)?;
    let title = display_title(page.title, &entry.path);
    let total = page.text.chars().count();
    let (first, last, start, end) = match selection {
        Selection::Quote(quote) => {
            let first = page
                .text
                .find(quote)
                .ok_or_else(|| Failure::Missing("The exact quote is not on this page".into()))?;
            let start = page.text[..first].chars().count();
            (
                first,
                first + quote.len(),
                start,
                start + quote.chars().count(),
            )
        }
        Selection::Range(range) if range.end <= total => (
            char_byte(&page.text, range.start),
            char_byte(&page.text, range.end),
            range.start,
            range.end,
        ),
        Selection::Range(_) => {
            return Err(Failure::Usage(format!(
                "Range exceeds the page length ({total} characters)"
            )));
        }
    };
    let exact = &page.text[first..last];
    if exact.trim().is_empty() {
        return Err(Failure::Usage(
            "The citation range must contain text".into(),
        ));
    }
    let prefix = page.text[..first]
        .char_indices()
        .rev()
        .nth(QUOTE_CONTEXT_CHARS - 1)
        .map_or(0, |(byte, _)| byte);
    let suffix = last + char_byte(&page.text[last..], QUOTE_CONTEXT_CHARS);
    let section = Toc::load(&book)?.section_path(&entry.path, fragment.as_deref());
    let mut locator = Locator::page(book.id.clone(), &entry.path);
    // extract_text 不提供锚点位置。保留 fragment 会让 App 跳过文本引文匹配。
    locator.progress = Some(start as f32 / total as f32);
    locator.quote = Some(TextQuote {
        prefix: page.text[prefix..first].to_owned(),
        exact: exact.to_owned(),
        suffix: page.text[last..suffix].to_owned(),
    });
    check_locator_lengths(&locator)?;
    let deep_link = locator
        .to_deep_link()
        .map_err(|e| Failure::Other(e.into()))?;
    check_length("deep link", &deep_link, MAX_LOCATOR_CHARS)?;
    // 使用与深链接相同的序列化，避免将 progress 从 f32 提升为 f64 后输出不同的十进制值。
    let locator_json: Value = serde_json::from_slice(
        &serde_json::to_vec(&locator).context("Cannot serialize citation Locator")?,
    )
    .context("Cannot read serialized citation Locator")?;
    let human = format!("{title}  {}\n“{exact}”\n{deep_link}", entry.path);
    Ok(Report::new(
        json!({
            "locator": locator_json, "deep_link": deep_link, "title": title, "section_path": section,
            "start": start, "end": end,
        }),
        human,
    ))
}

enum Selection<'a> {
    Quote(&'a str),
    Range(Range<usize>),
}

fn parse_range(raw: &str) -> Result<Range<usize>> {
    check_length("range", raw, MAX_RANGE_CHARS)?;
    let parse = || {
        let (start, end) = raw.split_once(':')?;
        let start = start.parse::<usize>().ok()?;
        let end = end.parse::<usize>().ok()?;
        (start < end).then_some(start..end)
    };
    let range =
        parse().ok_or_else(|| Failure::Usage("Range must be START:END with START < END".into()))?;
    if range.end > MAX_OFFSET {
        return Err(Failure::Usage(format!(
            "Range end must be at most {MAX_OFFSET}"
        )));
    }
    if range.len() > MAX_QUOTE_CHARS {
        return Err(Failure::Usage(format!(
            "Range must span at most {MAX_QUOTE_CHARS} characters"
        )));
    }
    Ok(range)
}

pub(crate) fn resolve(args: ResolveArgs) -> Result<Report> {
    check_length("href", &args.href, MAX_ARG_CHARS)?;
    check_length(
        "base",
        args.base.as_deref().unwrap_or_default(),
        MAX_ARG_CHARS,
    )?;
    let book = Book::open(&args.book)?;
    let base = match args.base.as_deref() {
        Some(path) => book.target(path)?.0.path.as_str(),
        None => book.link_base(&args.href)?,
    };
    let (mut data, human) = match book.link(base, &args.href) {
        LinkTarget::Internal { path, fragment } => {
            let entry = book
                .entry(&path)
                .ok_or_else(|| Failure::Missing(format!("No entry matches {path:?}")))?;
            (
                json!({"kind":"internal", "path": entry.path, "fragment":fragment}),
                address(&entry.path, fragment.as_deref()),
            )
        }
        LinkTarget::OtherBook {
            file,
            raw_path,
            raw_fragment,
        } => {
            let human = format!("{file}::{}", address(&raw_path, raw_fragment.as_deref()));
            (
                json!({"kind":"other-book", "target_file":file, "raw_path":raw_path, "raw_fragment":raw_fragment}),
                human,
            )
        }
        LinkTarget::External(url) => (json!({"kind":"external", "url":url}), url),
        LinkTarget::Mailto(url) => (json!({"kind":"mailto", "url":url}), url),
        LinkTarget::Script => (json!({"kind":"script"}), "Script link".into()),
        LinkTarget::Unsupported(_) => {
            return Err(Failure::Missing("Unsupported or invalid href".into()));
        }
    };
    data["book"] = json!(book.id);
    Ok(Report::new(data, human))
}

pub(crate) fn library() -> Result<Report> {
    let books = open_store()?.books().context("Cannot list library books")?;
    let mut human = String::new();
    let books: Vec<_> = books
        .into_iter()
        .map(|book| {
            let _ = writeln!(
                human,
                "{}  {}  {}",
                book.id,
                book.title,
                book.path.display()
            );
            json!({
                "book":book.id, "file":book.path.to_string_lossy(), "title":book.title,
                "size":book.size, "mtime":book.mtime, "added_at":book.added_at,
                "last_opened_at":book.last_opened_at,
            })
        })
        .collect();
    if human.is_empty() {
        human.push_str("The library is empty.");
    }
    Ok(Report::new(
        json!({"books": books}),
        human.trim_end_matches('\n').into(),
    ))
}
