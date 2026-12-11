use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde::Serialize;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Tier {
    A,
    B,
    C,
    Other,
}

impl Tier {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::A => "A",
            Self::B => "B",
            Self::C => "C",
            Self::Other => "未分类",
        }
    }

    pub(crate) fn is_public(self) -> bool {
        matches!(self, Self::A | Self::B)
    }
}

#[derive(Default, Serialize)]
pub(crate) struct Rate {
    pub(crate) total: usize,
    pub(crate) resolved: usize,
    pub(crate) failed: usize,
    pub(crate) case_folded: usize,
}

impl Rate {
    pub(crate) fn record(&mut self, resolved: bool, case_folded: bool) {
        self.total += 1;
        self.resolved += usize::from(resolved);
        self.failed += usize::from(!resolved);
        self.case_folded += usize::from(case_folded);
    }

    fn merge(&mut self, other: &Self) {
        self.total += other.total;
        self.resolved += other.resolved;
        self.failed += other.failed;
        self.case_folded += other.case_folded;
    }
}

fn rate(rate: &Rate) -> String {
    if rate.total == 0 {
        "—".to_owned()
    } else {
        format!(
            "{}/{} ({:.2}%)",
            rate.resolved,
            rate.total,
            rate.resolved as f64 * 100.0 / rate.total as f64
        )
    }
}

#[derive(Default, Serialize)]
pub(crate) struct Sitemap {
    pub(crate) files: usize,
    pub(crate) errors: usize,
    pub(crate) empty_files: usize,
    #[serde(flatten)]
    pub(crate) locals: Rate,
}

#[derive(Default, Serialize)]
pub(crate) struct External {
    pub(crate) http_https_ftp: usize,
    pub(crate) mailto: usize,
    pub(crate) javascript: usize,
}

#[derive(Default, Serialize)]
pub(crate) struct CrossBook {
    pub(crate) total: usize,
    pub(crate) book_found: usize,
    pub(crate) book_opened: usize,
    pub(crate) book_only: usize,
    pub(crate) page_found: usize,
}

#[derive(Default, Serialize)]
pub(crate) struct EncodingStats {
    pub(crate) distribution: BTreeMap<&'static str, usize>,
    pub(crate) replacement_pages: usize,
    pub(crate) gb2312_extension_pages: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Failure {
    MissingPath,
    UnsavedPlaceholder,
    InvalidPath,
    UnsupportedScheme,
    MissingCrossBook,
    UnreadableCrossBook,
    MissingCrossPage,
    MissingAnchor,
}

impl Failure {
    fn label(self) -> &'static str {
        match self {
            Self::MissingPath => "书内条目缺失",
            Self::UnsavedPlaceholder => "缺失的占位页",
            Self::InvalidPath => "路径格式无效",
            Self::UnsupportedScheme => "不支持的协议",
            Self::MissingCrossBook => "同目录未找到目标书",
            Self::UnreadableCrossBook => "目标书无法打开",
            Self::MissingCrossPage => "跨书目标页缺失",
            Self::MissingAnchor => "锚点缺失或无法检查",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ReferenceSource {
    Toc,
    Index,
    Html,
    Object,
}

impl ReferenceSource {
    fn label(self) -> &'static str {
        match self {
            Self::Toc => "目录",
            Self::Index => "索引",
            Self::Html => "HTML",
            Self::Object => "OBJECT",
        }
    }
}

#[derive(Serialize)]
struct Example {
    kind: ReferenceSource,
    from: String,
    href: String,
    reason: Failure,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SystemStatus {
    Unavailable,
    Readable,
    Absent,
    Invalid,
}

#[derive(Serialize)]
pub(crate) struct BookReport {
    pub(crate) tier: Tier,
    pub(crate) book: String,
    pub(crate) opened: bool,
    pub(crate) system: SystemStatus,
    pub(crate) entries: usize,
    pub(crate) html_pages: usize,
    pub(crate) html_errors: usize,
    pub(crate) toc: Sitemap,
    pub(crate) index: Sitemap,
    pub(crate) links: Rate,
    pub(crate) cross_book: CrossBook,
    pub(crate) external: External,
    pub(crate) anchors: Rate,
    pub(crate) encoding: EncodingStats,
    pub(crate) failures: BTreeMap<Failure, usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    examples: Option<Vec<Example>>,
}

impl BookReport {
    pub(crate) fn new(tier: Tier, book: String) -> Self {
        Self {
            tier,
            book,
            opened: false,
            system: SystemStatus::Unavailable,
            entries: 0,
            html_pages: 0,
            html_errors: 0,
            toc: Sitemap::default(),
            index: Sitemap::default(),
            links: Rate::default(),
            cross_book: CrossBook::default(),
            external: External::default(),
            anchors: Rate::default(),
            encoding: EncodingStats::default(),
            failures: BTreeMap::new(),
            examples: tier.is_public().then(Vec::new),
        }
    }

    pub(crate) fn failure(
        &mut self,
        kind: ReferenceSource,
        from: &str,
        href: &str,
        reason: Failure,
    ) {
        *self.failures.entry(reason).or_default() += 1;
        let Some(examples) = &mut self.examples else {
            return;
        };
        if examples
            .iter()
            .any(|item| item.kind == kind && item.href == href && item.reason == reason)
        {
            return;
        }
        if examples.len() == 20 {
            // 优先保留不同来源及原因的示例。
            if examples
                .iter()
                .any(|item| item.kind == kind && item.reason == reason)
            {
                return;
            }
            let Some(index) = examples.iter().enumerate().rposition(|(index, item)| {
                examples[..index]
                    .iter()
                    .any(|earlier| item.kind == earlier.kind && item.reason == earlier.reason)
            }) else {
                return;
            };
            examples.remove(index);
        }
        examples.push(Example {
            kind,
            from: from.to_owned(),
            href: href.to_owned(),
            reason,
        });
    }
}

#[derive(Default, Serialize)]
struct Totals {
    books: usize,
    opened: usize,
    system_readable: usize,
    entries: usize,
    html_pages: usize,
    html_errors: usize,
    toc: Rate,
    index: Rate,
    links: Rate,
    anchors: Rate,
    replacement_pages: usize,
}

impl Totals {
    fn add(&mut self, book: &BookReport) {
        self.books += 1;
        self.opened += usize::from(book.opened);
        self.system_readable += usize::from(matches!(book.system, SystemStatus::Readable));
        self.entries += book.entries;
        self.html_pages += book.html_pages;
        self.html_errors += book.html_errors;
        self.toc.merge(&book.toc.locals);
        self.index.merge(&book.index.locals);
        self.links.merge(&book.links);
        self.anchors.merge(&book.anchors);
        self.replacement_pages += book.encoding.replacement_pages;
    }
}

#[derive(Serialize)]
pub(crate) struct Report {
    schema_version: u8,
    replacement_threshold: f64,
    skipped_corpora: Vec<Tier>,
    totals: BTreeMap<Tier, Totals>,
    books: Vec<BookReport>,
}

impl Report {
    pub(crate) fn new(books: Vec<BookReport>, skipped_corpora: Vec<Tier>) -> Self {
        let mut totals: BTreeMap<Tier, Totals> = BTreeMap::new();
        for book in &books {
            totals.entry(book.tier).or_default().add(book);
        }
        Self {
            schema_version: 1,
            replacement_threshold: 0.01,
            skipped_corpora,
            totals,
            books,
        }
    }

    pub(crate) fn markdown(&self) -> String {
        let mut md = String::from("# CHM 链接兼容性基线\n\n");
        if !self.skipped_corpora.is_empty() {
            let skipped: Vec<_> = self
                .skipped_corpora
                .iter()
                .map(|tier| tier.label())
                .collect();
            let _ = writeln!(md, "未找到的语料层级　{}\n", skipped.join("、"));
        }
        md.push_str(
            "乱码页指解码后 U+FFFD 占 Unicode 字符数超过 1% 的页面。无样本的比率以 — 表示。\n\n\
             | 层 | 打开 | #SYSTEM 可读 | 条目 | HTML 页 | HTML 错误 | 目录 | 索引 | 链接 | 大小写回退 | 锚点 | 乱码页 |\n\
             | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |\n",
        );
        for (tier, row) in &self.totals {
            let _ = writeln!(
                md,
                "| {} | {}/{} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
                tier.label(),
                row.opened,
                row.books,
                row.system_readable,
                row.entries,
                row.html_pages,
                row.html_errors,
                rate(&row.toc),
                rate(&row.index),
                rate(&row.links),
                row.links.case_folded,
                rate(&row.anchors),
                row.replacement_pages,
            );
        }
        md.push_str(
            "\n## 逐书结果\n\n\
             | 层 | 书 | 打开 | #SYSTEM | 条目 | HTML 页 | HTML 错误 | 目录 | 索引 | 链接 | 大小写回退 | 锚点 | 乱码页 |\n\
             | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |\n",
        );
        for row in &self.books {
            let system = match row.system {
                SystemStatus::Unavailable => "—",
                SystemStatus::Readable => "可读",
                SystemStatus::Absent => "缺失",
                SystemStatus::Invalid => "失败",
            };
            let _ = writeln!(
                md,
                "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
                row.tier.label(),
                escape(&row.book),
                if row.opened { "成功" } else { "失败" },
                system,
                row.entries,
                row.html_pages,
                row.html_errors,
                rate(&row.toc.locals),
                rate(&row.index.locals),
                rate(&row.links),
                row.links.case_folded,
                rate(&row.anchors),
                row.encoding.replacement_pages,
            );
        }
        for row in &self.books {
            let _ = writeln!(md, "\n### {}\n", escape(&row.book));
            let _ = writeln!(
                md,
                "- 目录文件 {}，读取或解析失败 {}，无 Local {}。索引文件 {}，读取或解析失败 {}，无 Local {}。",
                row.toc.files,
                row.toc.errors,
                row.toc.empty_files,
                row.index.files,
                row.index.errors,
                row.index.empty_files,
            );
            let cross = &row.cross_book;
            let _ = writeln!(
                md,
                "- HTML 跨书链接 {}，找到同目录书 {}，成功打开 {}，仅指向书 {}，找到目标页 {}。",
                cross.total, cross.book_found, cross.book_opened, cross.book_only, cross.page_found,
            );
            let ext = &row.external;
            let _ = writeln!(
                md,
                "- 站外 HTTP(S)/FTP {}，mailto {}，javascript {}。",
                ext.http_https_ftp, ext.mailto, ext.javascript,
            );
            let encodings = row
                .encoding
                .distribution
                .iter()
                .map(|(encoding, count)| format!("{encoding} {count}"))
                .collect::<Vec<_>>()
                .join("，");
            let _ = writeln!(
                md,
                "- 编码分布 {}。声明 GB2312 且含扩展字节的页面 {}。",
                if encodings.is_empty() {
                    "—"
                } else {
                    &encodings
                },
                row.encoding.gb2312_extension_pages,
            );
            for (failure, count) in &row.failures {
                let _ = writeln!(md, "- {} {}。", failure.label(), count);
            }
            if let Some(examples) = &row.examples
                && !examples.is_empty()
            {
                md.push_str("\n| 来源 | 页面 | 引用 | 结果 |\n| --- | --- | --- | --- |\n");
                for example in examples {
                    let _ = writeln!(
                        md,
                        "| {} | {} | {} | {} |",
                        example.kind.label(),
                        escape(&example.from),
                        escape(&example.href),
                        example.reason.label(),
                    );
                }
            }
        }
        md
    }
}

fn escape(value: &str) -> String {
    let mut escaped = String::new();
    for char in value.chars() {
        match char {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '\r' | '\n' | '\t' => escaped.push(' '),
            char if char.is_control() => {}
            char => {
                if "\\|`*_[]~!".contains(char) {
                    escaped.push('\\');
                }
                escaped.push(char);
            }
        }
    }
    escaped
}
