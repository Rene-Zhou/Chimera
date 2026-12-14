//! 书库开发评测。每个查询发给快照中所有书，只在各自前 3 页判分。

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::Path;

use anyhow::{Result, ensure};
use chimera_index::{MatchMode, Scope, SearchQuery};
use chimera_locator::BookId;
use serde::Deserialize;

use super::{Relevant, build};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    schema_version: u32,
    books: BTreeMap<String, BookId>,
    queries: Vec<Query>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Query {
    q: String,
    #[serde(default)]
    mode: MatchMode,
    relevant: BTreeMap<String, Vec<Relevant>>,
}

#[derive(Default)]
pub(super) struct Report {
    pub queries: usize,
    pub searches: usize,
    pub any: usize,
    pub all: usize,
    pub pairs: usize,
    pub found: usize,
    pub per_book: BTreeMap<BookId, (usize, usize)>,
}

impl Report {
    pub fn print(&self) {
        let rate = |name: &str, hits: usize, n: usize| {
            if n > 0 {
                println!("{name} {hits}/{n} {:.2}%", hits as f64 * 100.0 / n as f64);
            } else {
                println!("{name} 无标注");
            }
        };
        println!(
            "书库开发评测 {} 本，共 {} 次逐书检索",
            self.per_book.len(),
            self.searches
        );
        for (book, &(hits, n)) in &self.per_book {
            rate(&format!("书 {} Top-3", &book.as_str()[..12]), hits, n);
        }
        rate("查询与目标书配对 Top-3", self.found, self.pairs);
        rate("至少一本目标书 Top-3", self.any, self.queries);
        rate("所有目标书 Top-3", self.all, self.queries);
    }
}

pub(super) fn development() -> Result<Report> {
    evaluate(
        &chimera_testkit::fixtures_dir().join("chm-built/chmcmd"),
        include_bytes!("../library-dev.json"),
    )
}

pub(super) fn evaluate(root: &Path, json: &[u8]) -> Result<Report> {
    let manifest: Manifest =
        serde_json::from_slice(json).map_err(|_| anyhow::anyhow!("跨书金标 JSON 无效"))?;
    ensure!(
        manifest.schema_version == 1 && manifest.books.len() > 1 && !manifest.queries.is_empty(),
        "跨书清单格式错误"
    );
    let dir = tempfile::tempdir()?;
    let mut indexes = BTreeMap::new();
    for (name, book) in &manifest.books {
        ensure!(
            Path::new(name).file_name().and_then(|s| s.to_str()) == Some(name)
                && name.to_ascii_lowercase().ends_with(".chm"),
            "需要 CHM 文件名"
        );
        let path = root.join(name);
        ensure!(!indexes.contains_key(book), "跨书清单中 BookId 重复");
        ensure!(
            BookId::from_content(&fs::read(&path)?) == *book,
            "书与金标的 SHA-256 不符"
        );
        let (index, _) = build(&path, &dir.path().join(book.as_str()), book.clone())?;
        indexes.insert(book.clone(), index);
    }

    let mut report = Report::default();
    let mut seen = HashSet::new();
    for case in manifest.queries {
        let text = case.q.trim();
        ensure!(
            !text.is_empty() && seen.insert((text.to_owned(), case.mode == MatchMode::ExactPhrase)),
            "跨书查询为空或重复"
        );
        ensure!(!case.relevant.is_empty(), "跨书查询缺少目标书");
        let mut targets = BTreeMap::new();
        for (name, pages) in &case.relevant {
            let book = manifest
                .books
                .get(name)
                .ok_or_else(|| anyhow::anyhow!("目标书未登记"))?;
            ensure!(pages.iter().any(|p| p.grade == 2), "每本目标书须有权威页");
            let paths = targets.entry(book).or_insert_with(HashSet::new);
            for page in pages {
                ensure!(
                    matches!(page.grade, 1 | 2)
                        && page.path.starts_with('/')
                        && paths.insert(page.path.to_lowercase()),
                    "跨书金标页面重复或无效"
                );
            }
        }
        let query = SearchQuery {
            text: case.q,
            mode: case.mode,
            scope: Scope::Book,
            limit: 3,
        };
        let mut found = 0;
        for (book, index) in &indexes {
            let results = index
                .search(&query)
                .map_err(|_| anyhow::anyhow!("跨书检索失败"))?;
            report.searches += 1;
            ensure!(
                results
                    .hits
                    .iter()
                    .all(|hit| &hit.book == book && &hit.locator.book == book),
                "命中书籍不符"
            );
            let (hits, n) = report.per_book.entry(book.clone()).or_default();
            let Some(paths) = targets.get(book) else {
                continue;
            };
            *n += 1;
            if results
                .hits
                .iter()
                .any(|hit| paths.contains(&hit.path.to_lowercase()))
            {
                *hits += 1;
                found += 1;
            }
        }
        report.queries += 1;
        report.pairs += case.relevant.len();
        report.found += found;
        report.any += usize::from(found > 0);
        report.all += usize::from(found == case.relevant.len());
    }
    Ok(report)
}
