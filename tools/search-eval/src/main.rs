//! 检索评测工具：用搜索金标（`docs/CHM_COMPAT.md` §5）评测 `chimera-index`。
//! 只输出标识符和统计量，不打印原文、查询词、目录或路径。

#[cfg(test)]
mod tests;
mod toc;

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use chimera_chm::ContainerRead;
use chimera_chm::encoding::{decode, detect_page_encoding, encoding_for_lcid};
use chimera_content::text::extract_text;
use chimera_index::{BookIndex, MatchMode, PageInput, PageSourceError, Scope, SearchQuery};
use chimera_locator::BookId;
use chimera_testkit::ChmlibReader;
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

// WP1.2 合入后使用 Chm 的元数据。部分编译器把 ITSF 头语言固定为英语。
fn system_lcid(reader: &dyn ContainerRead) -> Option<u32> {
    let bytes = reader.read_path("/#SYSTEM").ok()?;
    let mut records = bytes.get(4..)?;
    while let [a, b, c, d, rest @ ..] = records {
        let (value, tail) = rest.split_at_checked(u16::from_le_bytes([*c, *d]) as usize)?;
        if u16::from_le_bytes([*a, *b]) == 4 {
            return Some(u32::from_le_bytes(value.get(..4)?.try_into().ok()?));
        }
        records = tail;
    }
    None
}

fn build(path: &Path, dir: &Path, book: BookId) -> Result<(BookIndex, Toc)> {
    let reader = ChmlibReader::open(path).map_err(|_| anyhow::anyhow!("打开 CHM 失败"))?;
    let encoding = encoding_for_lcid(system_lcid(&reader).unwrap_or(reader.header_lcid()));
    let toc = Toc::read(&reader, encoding)?;
    let mut entries = reader
        .entries()
        .iter()
        .filter(|e| {
            let path = e.path.to_ascii_lowercase();
            path.ends_with(".htm") || path.ends_with(".html")
        })
        .collect::<Vec<_>>();
    entries.sort_by_key(|e| e.offset);
    let total = entries.len();
    let pages = entries.into_iter().map(|entry| {
        let bytes = reader.read(entry).map_err(|_| PageSourceError {
            path: entry.path.clone(),
            message: "读取失败".into(),
        })?;
        let html = decode(&bytes, detect_page_encoding(&bytes, encoding));
        let page = extract_text(&html);
        let section = toc.pages.get(&entry.path.to_lowercase());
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

#[derive(Default)]
struct Report {
    acceptance: Stats,
    questions: Stats,
    kinds: BTreeMap<String, Stats>,
    books: usize,
    build: Duration,
    missed: Vec<(String, String)>,
}

impl Report {
    fn evaluate(&mut self, book_path: &Path, gold: Gold) -> Result<()> {
        ensure!(
            gold.schema_version == 1 && !gold.queries.is_empty(),
            "金标格式错误"
        );
        for case in &gold.queries {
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
        let (index, toc) = build(book_path, &tmp.path().join("index"), book)?;
        let duration = start.elapsed();
        self.books += 1;
        self.build += duration;
        let label = gold.queries[0].id.split('-').next().unwrap_or_default();
        println!("{label} 建索引 {:.3} s", duration.as_secs_f64());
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
            let relevant = case
                .relevant
                .iter()
                .map(|r| (r.path.to_lowercase(), r.grade))
                .collect::<HashMap<_, _>>();
            ensure!(
                relevant.values().any(|g| *g == 2) && relevant.values().all(|g| matches!(g, 1 | 2)),
                "{} 等级错误",
                case.id
            );
            let ideal = relevant.values().copied().collect::<Vec<_>>();
            let start = Instant::now();
            let hits = index
                .search(&query)
                .map_err(|_| anyhow::anyhow!("{} 检索失败", case.id))?;
            let time = start.elapsed();
            let grades = hits
                .hits
                .iter()
                .map(|h| relevant.get(&h.path.to_lowercase()).copied().unwrap_or(0))
                .collect::<Vec<_>>();
            if grades.iter().take(3).all(|g| *g == 0) {
                self.missed.push((case.id.clone(), case.kind.clone()));
            }
            if case.kind == "question" {
                questions.add(&grades, &ideal, time);
                self.questions.add(&grades, &ideal, time);
            } else {
                normal.add(&grades, &ideal, time);
                self.acceptance.add(&grades, &ideal, time);
                self.kinds
                    .entry(case.kind.clone())
                    .or_default()
                    .add(&grades, &ideal, time);
            }
        }
        normal.print(label);
        questions.print(&format!("{label}/question"));
        Ok(())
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
    println!("组别 n Top-1 Top-3 Top-10 grade2@3 nDCG@10 p50(ms) p95(ms)");
    for gold in books {
        let book = root.join(&gold.book);
        if !book.try_exists()? {
            println!("SKIPPED（缺少 {}）", gold.book);
            continue;
        }
        report.evaluate(&book, gold)?;
    }
    Ok(report)
}

fn run(root: &Path, gold_dir: Option<&Path>) -> Result<Report> {
    let default = root.join("gold");
    let dir = gold_dir.unwrap_or(&default);
    if gold_dir.is_none() && !dir.try_exists()? {
        println!("SKIPPED（缺少 C 层金标目录）");
        return Ok(Report::default());
    }
    let books = read_gold(dir)?;
    ensure!(!books.is_empty(), "目录中没有金标");
    if gold_dir.is_some() {
        println!("独立评测（不参与门控）");
    }
    evaluate(root, books)
}

fn main() -> Result<()> {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    let gold_dir = match args.as_slice() {
        [] => None,
        [flag, path] if flag == "--gold-dir" => Some(Path::new(path)),
        _ => anyhow::bail!("用法 chimera-search-eval [--gold-dir <目录>]"),
    };
    let report = run(&corpus_root(), gold_dir)?;
    if report.books == 0 {
        println!("没有可评测的书");
        return Ok(());
    }
    println!(
        "共 {} 本，建索引合计 {:.3} s",
        report.books,
        report.build.as_secs_f64()
    );
    report.acceptance.print("非question");
    for (kind, stats) in report.kinds {
        stats.print(&kind);
    }
    report.questions.print("question");
    println!("Top-3 未命中");
    for (id, kind) in report.missed {
        println!("{id} {kind}");
    }
    Ok(())
}
