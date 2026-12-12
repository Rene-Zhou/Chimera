use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde::Serialize;

use crate::measure::Reader;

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
    pub(crate) items: usize,
    pub(crate) errors: usize,
    pub(crate) without_target: usize,
    pub(crate) external: usize,
    #[serde(flatten)]
    pub(crate) locals: Rate,
}

#[derive(Default, Serialize)]
pub(crate) struct External {
    pub(crate) http_https: usize,
    pub(crate) data: usize,
    pub(crate) mailto: usize,
    pub(crate) javascript: usize,
}

#[derive(Default, Serialize)]
pub(crate) struct RemovedLinks {
    pub(crate) local: usize,
    pub(crate) external: usize,
    pub(crate) subtree: usize,
    pub(crate) control_items_without_target: usize,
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
    UnreadableHtml,
    ReplacementChars,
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
            Self::UnreadableHtml => "HTML 读取或解析失败",
            Self::ReplacementChars => "替换字符占比超过 1%",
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
    pub(crate) removed: RemovedLinks,
    pub(crate) anchors: Rate,
    pub(crate) encoding: EncodingStats,
    pub(crate) failures: BTreeMap<Failure, usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    examples: Option<Vec<Example>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(crate) expected_failures: Vec<String>,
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
            removed: RemovedLinks::default(),
            anchors: Rate::default(),
            encoding: EncodingStats::default(),
            failures: BTreeMap::new(),
            examples: tier.is_public().then(Vec::new),
            expected_failures: Vec::new(),
        }
    }

    pub(crate) fn sitemap_mut(&mut self, kind: ReferenceSource) -> &mut Sitemap {
        match kind {
            ReferenceSource::Toc => &mut self.toc,
            ReferenceSource::Index => &mut self.index,
            _ => unreachable!("需要目录或索引来源"),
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
        if examples.iter().any(|item| {
            item.kind == kind && item.from == from && item.href == href && item.reason == reason
        }) {
            return;
        }
        if self.tier == Tier::B && examples.len() == 20 {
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

impl Sitemap {
    fn merge(&mut self, other: &Self) {
        self.items += other.items;
        self.errors += other.errors;
        self.without_target += other.without_target;
        self.external += other.external;
        self.locals.merge(&other.locals);
    }
}

#[derive(Default, Serialize)]
struct Totals {
    books: usize,
    opened: usize,
    system_readable: usize,
    system_absent: usize,
    system_invalid: usize,
    entries: usize,
    html_pages: usize,
    html_errors: usize,
    toc: Sitemap,
    index: Sitemap,
    links: Rate,
    anchors: Rate,
    external: External,
    removed: RemovedLinks,
    cross_book: CrossBook,
    encoding: EncodingStats,
    failures: BTreeMap<Failure, usize>,
    expected_failures: usize,
}

impl Totals {
    fn add(&mut self, book: &BookReport) {
        self.books += 1;
        self.opened += usize::from(book.opened);
        self.system_readable += usize::from(matches!(book.system, SystemStatus::Readable));
        self.system_absent += usize::from(matches!(book.system, SystemStatus::Absent));
        self.system_invalid += usize::from(matches!(book.system, SystemStatus::Invalid));
        self.entries += book.entries;
        self.html_pages += book.html_pages;
        self.html_errors += book.html_errors;
        self.toc.merge(&book.toc);
        self.index.merge(&book.index);
        self.links.merge(&book.links);
        self.anchors.merge(&book.anchors);
        self.external.http_https += book.external.http_https;
        self.external.mailto += book.external.mailto;
        self.external.javascript += book.external.javascript;
        self.external.data += book.external.data;
        self.removed.local += book.removed.local;
        self.removed.external += book.removed.external;
        self.removed.subtree += book.removed.subtree;
        self.removed.control_items_without_target += book.removed.control_items_without_target;
        self.cross_book.total += book.cross_book.total;
        self.cross_book.book_found += book.cross_book.book_found;
        self.cross_book.book_opened += book.cross_book.book_opened;
        self.cross_book.book_only += book.cross_book.book_only;
        self.cross_book.page_found += book.cross_book.page_found;
        self.encoding.replacement_pages += book.encoding.replacement_pages;
        self.encoding.gb2312_extension_pages += book.encoding.gb2312_extension_pages;
        for (&encoding, count) in &book.encoding.distribution {
            *self.encoding.distribution.entry(encoding).or_default() += count;
        }
        for (&reason, count) in &book.failures {
            *self.failures.entry(reason).or_default() += count;
        }
        self.expected_failures += book.expected_failures.len();
    }

    fn passes_a(&self) -> bool {
        self.opened == self.books
            && self.system_readable == self.books
            && self.html_errors == 0
            && self.toc.errors == 0
            && self.index.errors == 0
            && self.toc.locals.failed == 0
            && self.index.locals.failed == 0
            && self.links.failed == 0
            && self.anchors.failed == 0
            && self.encoding.replacement_pages == 0
            && self.expected_failures == 0
    }

    fn passes_b(&self) -> bool {
        self.links.total > 0 && self.links.failed <= self.links.total / 100
    }
}

#[derive(Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Gate {
    Passed,
    Failed,
    Skipped,
    Partial,
    NotSelected,
    ReportOnly,
}

impl Gate {
    fn label(self) -> &'static str {
        match self {
            Self::Passed => "通过",
            Self::Failed => "未通过",
            Self::Skipped => "SKIPPED",
            Self::Partial => "SKIPPED（B 层语料不全）",
            Self::NotSelected => "未选",
            Self::ReportOnly => "仅报告",
        }
    }
}

const METHODOLOGY: &[&str] = &[
    "打开与 #SYSTEM 分开计数。目录和索引来自 Chm::toc()/index()（含生产回退）。每条目优先取 Local，其次取 URL，以实际采用的 .hhc/.hhk 所在目录为基准解析（二进制目录与 #TOPICS 回退以书根为基准）。分组、Merge、See Also 等无直接目标条目单列，站外目标也单列。WP0.4b 扫描所有 .hhc/.hhk 的 Local，以各文件所在目录为基准。",
    "HTML 链接按生产策略分类，仅统计 href、src、Related Topics 和 Splash 的降级目标。站外、脚本、内嵌数据和管线删除的引用单列。旧基线把部分删除项和疑似路径的 OBJECT 参数计入分母。两版按引用次数计数，大小写回退现在使用生产 Unicode 路径索引。路径命中表示有实际文件条目。",
    "同目录跨书链接按文件名查找；仅打开书的链接以目标书可打开为成功。锚点分母为保留的书内或跨书非空 fragment（含未解析路径），含目录与索引的引用。锚点检查 id 和 a[name]，跳过被删除的子树。",
    "乱码页指生产编码检测解码后 U+FFFD 占 Unicode 字符数超过 1% 的页面。GB2312 扩展字节另计。零分母显示为 —，A 层门槛检查所有有样本的比例及读取/解析错误。B 层门槛用实测链接率，未扣除未经 hh.exe 核实的源书坏链。",
];

#[derive(Serialize)]
struct Comparison {
    tier: Tier,
    metric: &'static str,
    baseline: f64,
    current: Option<f64>,
    difference: Option<f64>,
    unit: &'static str,
}

fn comparisons(totals: &BTreeMap<Tier, Totals>) -> Vec<Comparison> {
    fn percent(rate: &Rate) -> Option<f64> {
        (rate.total > 0).then(|| rate.resolved as f64 * 100.0 / rate.total as f64)
    }
    let b = totals.get(&Tier::B);
    let c = totals.get(&Tier::C);
    [
        (
            Tier::B,
            "链接",
            99.78,
            b.and_then(|r| percent(&r.links)),
            "百分点",
        ),
        (
            Tier::B,
            "锚点",
            93.88,
            b.and_then(|r| percent(&r.anchors)),
            "百分点",
        ),
        (
            Tier::C,
            "链接",
            97.41,
            c.and_then(|r| percent(&r.links)),
            "百分点",
        ),
        (
            Tier::C,
            "锚点",
            99.27,
            c.and_then(|r| percent(&r.anchors)),
            "百分点",
        ),
        (
            Tier::C,
            "目录",
            91.39,
            c.and_then(|r| percent(&r.toc.locals)),
            "百分点",
        ),
        (
            Tier::C,
            "链接大小写回退",
            341.0,
            c.map(|r| r.links.case_folded as f64),
            "次",
        ),
        (
            Tier::C,
            "乱码页",
            0.0,
            c.map(|r| r.encoding.replacement_pages as f64),
            "页",
        ),
    ]
    .into_iter()
    .map(|(tier, metric, baseline, current, unit)| Comparison {
        tier,
        metric,
        baseline,
        current,
        difference: current.map(|current| current - baseline),
        unit,
    })
    .collect()
}

#[derive(Serialize)]
pub(crate) struct Report {
    schema_version: u8,
    reader: Reader,
    replacement_threshold: f64,
    skipped_corpora: Vec<Tier>,
    missing_b: Vec<String>,
    gates: BTreeMap<Tier, Gate>,
    methodology: &'static [&'static str],
    baseline_wp04b: Vec<Comparison>,
    totals: BTreeMap<Tier, Totals>,
    books: Vec<BookReport>,
}

impl Report {
    pub(crate) fn new(
        books: Vec<BookReport>,
        skipped_corpora: Vec<Tier>,
        missing_b: Vec<String>,
        reader: Reader,
    ) -> Self {
        let mut totals: BTreeMap<Tier, Totals> = BTreeMap::new();
        for book in &books {
            totals.entry(book.tier).or_default().add(book);
        }
        let gates = [Tier::A, Tier::B, Tier::C]
            .into_iter()
            .map(|tier| {
                let gate = match totals.get(&tier) {
                    Some(_) if tier == Tier::C => Gate::ReportOnly,
                    Some(row) if tier == Tier::A && row.passes_a() => Gate::Passed,
                    Some(_) if tier == Tier::B && !missing_b.is_empty() => Gate::Partial,
                    Some(row) if tier == Tier::B && row.passes_b() => Gate::Passed,
                    Some(_) => Gate::Failed,
                    None if skipped_corpora.contains(&tier) => Gate::Skipped,
                    None => Gate::NotSelected,
                };
                (tier, gate)
            })
            .collect();
        Self {
            schema_version: 2,
            reader,
            replacement_threshold: 0.01,
            skipped_corpora,
            missing_b,
            gates,
            methodology: METHODOLOGY,
            baseline_wp04b: comparisons(&totals),
            totals,
            books: books
                .into_iter()
                .filter(|book| book.tier.is_public())
                .collect(),
        }
    }

    pub(crate) fn passes_a(&self) -> bool {
        self.gates[&Tier::A] == Gate::Passed
    }

    pub(crate) fn markdown(&self) -> String {
        let mut md = String::from(
            "# CHM 兼容性报告

",
        );
        let reader = match self.reader {
            Reader::Rust => "chimera-chm",
            Reader::Chmlib => "chmlib",
        };
        let _ = writeln!(
            md,
            "容器读取器为 {reader}。A 层门槛 {}，B 层门槛 {}，C 层 {}。
",
            self.gates[&Tier::A].label(),
            self.gates[&Tier::B].label(),
            self.gates[&Tier::C].label()
        );
        if !self.missing_b.is_empty() {
            let _ = writeln!(md, "SKIPPED B 层清单缺失 {} 本。\n", self.missing_b.len());
        }
        md.push_str(
            "| 层 | 打开 | #SYSTEM 可读 | 条目 | HTML 页 | HTML 错误 | 目录 | 索引 | 链接 | 大小写回退 | 锚点 | 乱码页 |
             | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
",
        );
        for (tier, row) in &self.totals {
            let _ = writeln!(
                md,
                "| {} | {}/{} | {}/{} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
                tier.label(),
                row.opened,
                row.books,
                row.system_readable,
                row.books,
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
        md.push_str("
| 层 | HTTP(S) | mailto | JavaScript | data | 管线删除的本地或无效引用 | 管线删除的站外引用 | 移除子树中的引用 | 无直接目标的 HHCtrl Item | GB2312 扩展页 |
");
        md.push_str(
            "| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
",
        );
        for (tier, row) in &self.totals {
            let _ = writeln!(
                md,
                "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
                tier.label(),
                row.external.http_https,
                row.external.mailto,
                row.external.javascript,
                row.external.data,
                row.removed.local,
                row.removed.external,
                row.removed.subtree,
                row.removed.control_items_without_target,
                row.encoding.gb2312_extension_pages
            );
        }
        md.push_str("
| 层 | #SYSTEM 缺失 / 失败 | 目录无目标 / 站外 / 解析失败 | 索引无目标 / 站外 / 解析失败 | HTML 跨书总数 / 找到书 / 打开书 / 仅打开书 / 找到页面 |
");
        md.push_str(
            "| --- | --- | --- | --- | --- |
",
        );
        for (tier, row) in &self.totals {
            let _ = writeln!(
                md,
                "| {} | {} / {} | {} / {} / {} | {} / {} / {} | {} / {} / {} / {} / {} |",
                tier.label(),
                row.system_absent,
                row.system_invalid,
                row.toc.without_target,
                row.toc.external,
                row.toc.errors,
                row.index.without_target,
                row.index.external,
                row.index.errors,
                row.cross_book.total,
                row.cross_book.book_found,
                row.cross_book.book_opened,
                row.cross_book.book_only,
                row.cross_book.page_found
            );
        }
        for (tier, row) in &self.totals {
            if !row.failures.is_empty() {
                let failures = row
                    .failures
                    .iter()
                    .map(|(reason, count)| format!("{} {count}", reason.label()))
                    .collect::<Vec<_>>()
                    .join("，");
                let _ = writeln!(
                    md,
                    "
{} 层失败汇总为 {failures}。",
                    tier.label()
                );
            }
        }
        md.push_str(
            "
## 与 WP0.4b 对比

| 层 | 指标 | 基线 | 本次 | 差值 |
| --- | --- | --- | --- | --- |
",
        );
        for row in &self.baseline_wp04b {
            let percent = row.unit == "百分点";
            let value = |n: f64| {
                if percent {
                    format!("{n:.2}%")
                } else {
                    format!("{n:.0}")
                }
            };
            let _ = writeln!(
                md,
                "| {} | {} | {} | {} | {} |",
                row.tier.label(),
                row.metric,
                value(row.baseline),
                row.current.map_or_else(|| "—".into(), value),
                row.difference.map_or_else(
                    || "—".into(),
                    |n| {
                        if percent {
                            format!("{n:+.2} {}", row.unit)
                        } else {
                            format!("{n:+.0} {}", row.unit)
                        }
                    }
                )
            );
        }
        md.push_str(
            "
WP0.4b 无 A 层汇总基线。

",
        );
        for note in self.methodology {
            let _ = writeln!(md, "- {note}");
        }
        md.push_str(
            "
## A/B 逐书结果

",
        );
        md.push_str(
            "| 层 | 书 | 打开 | #SYSTEM | HTML 错误 | 目录 | 索引 | 链接 | 锚点 | 乱码页 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
",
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
                "| {} | {} | {} | {} | {} | {} | {} | {} | {} | {} |",
                row.tier.label(),
                escape(&row.book),
                if row.opened { "成功" } else { "失败" },
                system,
                row.html_errors,
                rate(&row.toc.locals),
                rate(&row.index.locals),
                rate(&row.links),
                rate(&row.anchors),
                row.encoding.replacement_pages,
            );
        }
        for row in &self.books {
            let examples = row.examples.as_deref().unwrap_or_default();
            if examples.is_empty() && row.expected_failures.is_empty() {
                continue;
            }
            let _ = writeln!(
                md,
                "
### {}
",
                escape(&row.book)
            );
            for failure in &row.expected_failures {
                let _ = writeln!(md, "- {}", escape(failure));
            }
            if !examples.is_empty() {
                md.push_str(
                    "
| 来源 | 页面 | 引用 | 结果 |
| --- | --- | --- | --- |
",
                );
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
