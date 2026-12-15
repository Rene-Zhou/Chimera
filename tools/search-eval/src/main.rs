//! 检索评测工具：用搜索金标（`docs/CHM_COMPAT.md` §5）评测 `chimera-index`。
//! 只输出标识符和统计量，不打印原文、查询词、目录或路径。

mod library;
#[cfg(test)]
mod tests;
mod toc;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use chimera_chm::encoding::{decode, detect_page_encoding};
use chimera_chm::{Chm, Entry};
use chimera_content::path::PathIndex;
use chimera_content::text::extract_text;
use chimera_index::{BookIndex, MatchMode, PageInput, PageSourceError, Scope, SearchQuery};
use chimera_locator::BookId;
use serde::Deserialize;

use toc::Toc;

#[derive(Deserialize)]
struct Gold {
    schema_version: u32,
    book: String,
    book_sha256: BookId,
    queries: Vec<Case>,
}

#[derive(Deserialize)]
struct Case {
    #[serde(skip)]
    subset: usize,
    id: String,
    q: String,
    kind: String,
    scope: Option<String>,
    relevant: Vec<Relevant>,
}

#[derive(Deserialize)]
struct Relevant {
    path: String,
    grade: u8,
}

fn html_entry(e: &Entry) -> bool {
    !e.is_system()
        && !e.is_dir()
        && e.path.rsplit_once('.').is_some_and(|(_, ext)| {
            ["htm", "html", "xhtml", "shtml", "xht"]
                .iter()
                .any(|html| ext.eq_ignore_ascii_case(html))
        })
}

fn read_page(chm: &Chm, entry: &Entry) -> Result<Vec<u8>, PageSourceError> {
    chm.container()
        .read_range(entry, 0..entry.length.min(16 * 1024 * 1024))
        .map_err(|_| PageSourceError {
            path: entry.path.clone(),
            message: "读取失败".into(),
        })
}

fn build_chm(chm: &Chm, paths: &PathIndex, dir: &Path, book: BookId) -> Result<(BookIndex, Toc)> {
    let encoding = chm
        .default_encoding()
        .map_err(|_| anyhow::anyhow!("读取编码失败"))?;
    let toc = Toc::read(chm, paths)?;
    let reader = chm.container();
    // 与桌面宿主使用相同的页面范围、读取上限和目录来源。
    let mut entries = reader
        .entries()
        .iter()
        .filter(|e| html_entry(e))
        .collect::<Vec<_>>();
    entries.sort_unstable_by_key(|e| (e.offset, &e.path));
    let total = entries.len();
    let pages = entries.into_iter().map(|entry| {
        let bytes = read_page(chm, entry)?;
        let html = decode(&bytes, detect_page_encoding(&bytes, encoding));
        let page = extract_text(&html);
        let section = toc.pages.get(&entry.path);
        let title = section
            .and_then(|s| s.titles.last())
            .filter(|s| !s.is_empty())
            .cloned()
            .or(page.title)
            .unwrap_or_else(|| entry.path.rsplit('/').next().unwrap_or_default().into());
        Ok(PageInput {
            path: entry.path.clone(),
            title,
            headings: page.headings,
            text: page.text,
            toc_ancestors: section.map(|s| s.ids.clone()).unwrap_or_default(),
            section_path: section.map(|s| s.titles.clone()).unwrap_or_default(),
        })
    });
    let index = BookIndex::create(dir, book, pages, total, &|_, _| {})
        .map_err(|_| anyhow::anyhow!("页面读取或索引构建失败"))?;
    Ok((index, toc))
}

#[derive(Default)]
struct Stats {
    top: [usize; 4],
    ndcg: f64,
    times: Vec<Duration>,
}

fn dcg(grades: &[u8]) -> f64 {
    grades
        .iter()
        .take(10)
        .enumerate()
        .map(|(i, g)| (2f64.powi(*g as i32) - 1.0) / ((i + 2) as f64).log2())
        .sum()
}

impl Stats {
    fn add(&mut self, grades: &[u8], relevant: &[u8], time: Duration) {
        for (i, (k, min)) in [(1, 1), (3, 1), (10, 1), (3, 2)].into_iter().enumerate() {
            self.top[i] += usize::from(grades.iter().take(k).any(|g| *g >= min));
        }
        let mut ideal = relevant.to_vec();
        ideal.sort_unstable_by(|a, b| b.cmp(a));
        self.ndcg += dcg(grades) / dcg(&ideal);
        self.times.push(time);
    }

    fn percentile(&self, p: usize) -> f64 {
        let mut times = self.times.clone();
        times.sort_unstable();
        times[(times.len() * p).div_ceil(100) - 1].as_secs_f64() * 1000.0
    }

    fn print(&self, label: &str) {
        let n = self.times.len();
        if n == 0 {
            return;
        }
        let [a, b, c, d] = self.top.map(|count| count as f64 * 100.0 / n as f64);
        println!(
            "{label} {n} {a:.2}% {b:.2}% {c:.2}% {d:.2}% {:.4} {:.3} {:.3}",
            self.ndcg / n as f64,
            self.percentile(50),
            self.percentile(95)
        );
    }
}

struct BookStats {
    label: String,
    build: Duration,
    normal: Stats,
    questions: Stats,
}

#[derive(Default)]
struct Report {
    acceptance: Stats,
    questions: Stats,
    kinds: BTreeMap<String, Stats>,
    subsets: BTreeMap<usize, Stats>,
    books: usize,
    build: Duration,
    missed: Vec<(String, String)>,
    variant_checks: usize,
    variant_differences: Vec<String>,
}

impl Report {
    fn evaluate(&mut self, book_path: &Path, gold: Gold) -> Result<BookStats> {
        let mut ids = HashSet::new();
        let mut queries = HashSet::new();
        for case in &gold.queries {
            ensure!(ids.insert(&case.id), "书内金标 id 重复");
            // 同一词分别限定在全书和目录内，检索意图不同。
            ensure!(
                !case.q.trim().is_empty() && queries.insert((case.q.trim(), &case.scope)),
                "书内同一范围的查询为空或重复"
            );
            ensure!(
                !case.id.is_empty()
                    && case
                        .id
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')),
                "金标 id 无效"
            );
            ensure!(
                matches!(
                    case.kind.as_str(),
                    "term-cjk2"
                        | "term-cjk1"
                        | "term-long"
                        | "phrase"
                        | "latin"
                        | "mixed"
                        | "variant"
                        | "question"
                        | "scoped"
                ),
                "{} 类别无效",
                case.id
            );
        }
        let book = BookId::from_content(&fs::read(book_path)?);
        ensure!(gold.book_sha256 == book, "书与金标的 SHA-256 不符");
        let tmp = tempfile::tempdir()?;
        let start = Instant::now();
        let chm = Chm::open_path(book_path).map_err(|_| anyhow::anyhow!("打开 CHM 失败"))?;
        let reader = chm.container();
        let paths = PathIndex::build(reader.as_ref());
        let (index, toc) = build_chm(&chm, &paths, &tmp.path().join("index"), book)?;
        let duration = start.elapsed();
        self.books += 1;
        self.build += duration;
        let label = gold.queries[0].id.split('-').next().unwrap_or_default();
        let mut normal = Stats::default();
        let mut questions = Stats::default();
        for case in &gold.queries {
            let scope = match &case.scope {
                Some(path) => Scope::TocSubtree(toc.scope(path).with_context(|| case.id.clone())?),
                None => Scope::Book,
            };
            ensure!(
                (case.kind == "scoped") == case.scope.is_some(),
                "{} 范围错误",
                case.id
            );
            let mode = if case.kind == "phrase" {
                MatchMode::ExactPhrase
            } else {
                MatchMode::Relevance
            };
            let query = SearchQuery {
                text: case.q.clone(),
                mode,
                scope,
                limit: 10,
            };
            let mut relevant = HashMap::new();
            let mut has_grade_two = false;
            for page in &case.relevant {
                ensure!(matches!(page.grade, 1 | 2), "{} 等级错误", case.id);
                has_grade_two |= page.grade == 2;
                let path = match paths.lookup_unique(&page.path) {
                    Some(id) => &reader.entries()[id].path,
                    None => {
                        // 逐书开发集仍将缺页计作未命中，但不能按条目顺序消歧。
                        ensure!(
                            paths.lookup(&page.path).is_none(),
                            "{} 目标页有歧义",
                            case.id
                        );
                        &page.path
                    }
                };
                ensure!(
                    relevant.insert(path, page.grade).is_none(),
                    "{} 目标页重复",
                    case.id
                );
            }
            ensure!(has_grade_two, "{} 等级错误", case.id);
            let ideal = relevant.values().copied().collect::<Vec<_>>();
            let start = Instant::now();
            let hits = index
                .search(&query)
                .map_err(|_| anyhow::anyhow!("{} 检索失败", case.id))?;
            let time = start.elapsed();
            let grades = hits
                .hits
                .iter()
                .map(|h| relevant.get(&h.path).copied().unwrap_or(0))
                .collect::<Vec<_>>();
            if case.kind == "variant" {
                let simplified = zhconv::zhconv(&case.q, zhconv::Variant::ZhHans);
                let check = index
                    .search(&SearchQuery {
                        text: simplified,
                        ..query.clone()
                    })
                    .map_err(|_| anyhow::anyhow!("{} 繁简自检失败", case.id))?;
                self.variant_checks += 1;
                if !hits
                    .hits
                    .iter()
                    .map(|h| &h.path)
                    .eq(check.hits.iter().map(|h| &h.path))
                {
                    self.variant_differences.push(case.id.clone());
                }
            }
            if grades.iter().take(3).all(|g| *g == 0) {
                self.missed.push((case.id.clone(), case.kind.clone()));
            }
            if case.kind == "question" {
                questions.add(&grades, &ideal, time);
                self.questions.add(&grades, &ideal, time);
            } else {
                normal.add(&grades, &ideal, time);
                self.subsets
                    .entry(case.subset)
                    .or_default()
                    .add(&grades, &ideal, time);
                self.acceptance.add(&grades, &ideal, time);
                self.kinds
                    .entry(case.kind.clone())
                    .or_default()
                    .add(&grades, &ideal, time);
            }
        }
        Ok(BookStats {
            label: label.to_owned(),
            build: duration,
            normal,
            questions,
        })
    }
}

fn corpus_root() -> PathBuf {
    std::env::var_os("CHIMERA_CORPUS_C")
        .map(PathBuf::from)
        .unwrap_or_else(|| chimera_testkit::fixtures_dir().join("corpus-c"))
}

fn read_gold(dir: &Path) -> Result<Vec<Gold>> {
    let mut paths = fs::read_dir(dir)?
        .map(|entry| entry.map(|e| e.path()))
        .collect::<std::io::Result<Vec<_>>>()?;
    paths.retain(|p| p.to_string_lossy().ends_with(".gold.json"));
    paths.sort();
    let mut books = Vec::new();
    for path in paths {
        let gold: Gold = serde_json::from_slice(&fs::read(&path)?)
            .map_err(|_| anyhow::anyhow!("金标 JSON 无效"))?;
        ensure!(
            path.file_name().and_then(|s| s.to_str()) == Some(&format!("{}.gold.json", gold.book)),
            "金标文件名与书名不符"
        );
        books.push(gold);
    }
    Ok(books)
}

fn evaluate(root: &Path, books: Vec<Gold>) -> Result<Report> {
    let mut report = Report::default();
    let mut results = Vec::new();
    for gold in books {
        let book = root.join(&gold.book);
        if !book.try_exists()? {
            println!("SKIPPED（缺少 {}）", gold.book);
            continue;
        }
        results.push(report.evaluate(&book, gold)?);
    }
    // 后续书籍的标注也可能无效，全部评测成功后再输出逐书成绩。
    println!("组别 n Top-1 Top-3 Top-10 grade2@3 nDCG@10 p50(ms) p95(ms)");
    for result in results {
        let label = result.label;
        println!("{label} 建索引 {:.3} s", result.build.as_secs_f64());
        result.normal.print(&label);
        result.questions.print(&format!("{label}/question"));
    }
    Ok(report)
}

fn development_dirs(root: &Path) -> [PathBuf; 2] {
    let gold = root.join("gold");
    [gold.clone(), gold.join("holdout")]
}

fn merge(sets: Vec<Vec<Gold>>) -> Result<Vec<Gold>> {
    let mut books = BTreeMap::<String, Gold>::new();
    for (subset, set) in sets.into_iter().enumerate() {
        for mut gold in set {
            ensure!(
                gold.schema_version == 1 && !gold.queries.is_empty(),
                "金标格式错误"
            );
            for case in &mut gold.queries {
                case.subset = subset;
            }
            if let Some(book) = books.get_mut(&gold.book) {
                ensure!(
                    book.book_sha256 == gold.book_sha256,
                    "同一本书的金标 SHA-256 不一致"
                );
                book.queries.append(&mut gold.queries);
            } else {
                books.insert(gold.book.clone(), gold);
            }
        }
    }
    Ok(books.into_values().collect())
}

fn run(root: &Path, dirs: &[PathBuf]) -> Result<Report> {
    let defaults = development_dirs(root);
    let mut sets = Vec::new();
    let selected = if dirs.is_empty() { &defaults[..] } else { dirs };
    for dir in selected {
        if dirs.is_empty() && !dir.try_exists()? {
            println!("SKIPPED（缺少 C 层开发集目录）");
            continue;
        }
        let books = read_gold(dir)?;
        ensure!(!books.is_empty(), "目录中没有金标");
        sets.push(books);
    }
    evaluate(root, merge(sets)?)
}

fn main() -> std::process::ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args
        .first()
        .is_some_and(|flag| flag.to_string_lossy().starts_with("--library-"))
    {
        // 独立进程的隐私边界。包括 RUST_BACKTRACE 在内，底层诊断不得进入报告。
        std::panic::set_hook(Box::new(|_| eprintln!("跨书评测无效")));
        if library::command(&args).is_err() {
            eprintln!("跨书评测无效");
            return std::process::ExitCode::FAILURE;
        }
    } else if let Err(error) = single_book(args.into_iter()) {
        eprintln!("Error: {error:#}");
        return std::process::ExitCode::FAILURE;
    }
    std::process::ExitCode::SUCCESS
}

fn single_book(mut args: impl Iterator<Item = std::ffi::OsString>) -> Result<()> {
    let mut dirs = Vec::new();
    while let Some(flag) = args.next() {
        ensure!(
            flag == "--gold-dir",
            "用法 chimera-search-eval [--gold-dir <目录>]... | --library-dev | --library-gold <清单> | --library-preflight <清单> [冻结文件] | --library-freeze <清单> <冻结文件> | --library-summary <清单> <冻结文件>"
        );
        dirs.push(PathBuf::from(args.next().context("--gold-dir 缺少目录")?));
    }
    let report = run(&corpus_root(), &dirs)?;
    if report.books == 0 {
        println!("没有可评测的书");
        return Ok(());
    }
    println!(
        "共 {} 本，建索引合计 {:.3} s",
        report.books,
        report.build.as_secs_f64()
    );
    for (i, stats) in &report.subsets {
        stats.print(&format!("目录{}/非question", i + 1));
    }
    report.acceptance.print("非question");
    for (kind, stats) in report.kinds {
        stats.print(&kind);
    }
    report.questions.print("question");
    if report.variant_checks > 0 {
        println!(
            "繁简前十顺序一致 {}/{}",
            report.variant_checks - report.variant_differences.len(),
            report.variant_checks
        );
        for id in report.variant_differences {
            println!("{id} 繁简前十有差异");
        }
    }
    println!("Top-3 未命中");
    for (id, kind) in report.missed {
        println!("{id} {kind}");
    }
    Ok(())
}
