//! 跨书评测。每个查询发给快照中所有书，只在各自前 3 页判分。

mod manifest;

use std::collections::{BTreeMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::path::Path;

use anyhow::{Result, bail, ensure};
use chimera_index::{Scope, SearchQuery, SearchResults};
use chimera_locator::BookId;

use manifest::{Freeze, Manifest};

const TOP: usize = 3;

#[derive(Default)]
pub(super) struct Scores {
    pub queries: usize,
    pub any: usize,
    pub all: usize,
    pub pairs: usize,
    pub found: usize,
}

impl Scores {
    fn add(&mut self, found: usize, targets: usize) {
        self.queries += 1;
        self.pairs += targets;
        self.found += found;
        self.any += usize::from(found > 0);
        self.all += usize::from(found == targets);
    }

    fn print(&self, prefix: &str) {
        rate(
            &format!("{prefix}查询与目标书配对 Top-3"),
            self.found,
            self.pairs,
        );
        rate(
            &format!("{prefix}至少一本目标书 Top-3"),
            self.any,
            self.queries,
        );
        rate(&format!("{prefix}所有目标书 Top-3"), self.all, self.queries);
    }
}

fn rate(name: &str, hits: usize, n: usize) {
    if n > 0 {
        println!("{name} {hits}/{n} {:.2}%", hits as f64 * 100.0 / n as f64);
    } else {
        println!("{name} 无标注");
    }
}

#[derive(Default)]
pub(super) struct Report {
    pub scores: Scores,
    multi: Scores,
    pub searches: usize,
    pub per_book: BTreeMap<BookId, (usize, usize)>,
}

impl Report {
    fn check(&self, expected: &Freeze) -> Result<()> {
        ensure!(
            self.per_book.len() == expected.books
                && self.scores.queries == expected.queries
                && self.scores.pairs == expected.pairs
                && expected.books.checked_mul(expected.queries) == Some(self.searches),
            "分母或执行次数不符"
        );
        Ok(())
    }

    fn print_development(&self) {
        println!(
            "书库开发评测 {} 本，共 {} 次逐书检索",
            self.per_book.len(),
            self.searches
        );
        for (book, &(hits, n)) in &self.per_book {
            rate(&format!("书 {} Top-3", &book.as_str()[..12]), hits, n);
        }
        self.scores.print("");
    }

    fn print_summary(&self) {
        println!(
            "跨书验收 {} 本，{} 条查询，{} 对，{} 次逐书检索",
            self.per_book.len(),
            self.scores.queries,
            self.scores.pairs,
            self.searches
        );
        self.scores.print("");
        self.multi.print("多目标子集 ");
    }
}

pub(super) fn command(args: &[OsString]) -> Result<()> {
    let [flag, rest @ ..] = args else {
        bail!("缺少命令")
    };
    let root = super::corpus_root();
    match (flag.to_str(), rest) {
        (Some("--library-dev"), []) => development()?.print_development(),
        (Some("--library-gold"), [path]) => evaluate(&root, &fs::read(path)?)?.print_development(),
        (Some("--library-preflight"), [path] | [path, _])
        | (Some("--library-freeze" | "--library-summary"), [path, _]) => {
            let (mut manifest, freeze) = Manifest::parse(&fs::read(path)?)?;
            if let [_, file] = rest
                && flag != "--library-freeze"
            {
                let expected: Freeze = serde_json::from_slice(&fs::read(file)?)?;
                ensure!(freeze == expected, "清单与冻结记录不符");
            }
            if flag == "--library-summary" {
                search(&root, manifest, &freeze)?.print_summary();
            } else {
                manifest.prepare(&root, None)?;
                if flag == "--library-freeze" {
                    serde_json::to_writer(fs::File::create_new(&rest[1])?, &freeze)?;
                }
                println!(
                    "预检通过 {} 本，{} 条查询，{} 对",
                    freeze.books, freeze.queries, freeze.pairs
                );
            }
        }
        _ => bail!("跨书参数错误"),
    }
    Ok(())
}

pub(super) fn development() -> Result<Report> {
    evaluate(
        &chimera_testkit::fixtures_dir().join("chm-built/chmcmd"),
        include_bytes!("../library-dev.json"),
    )
}

pub(super) fn evaluate(root: &Path, json: &[u8]) -> Result<Report> {
    let (manifest, freeze) = Manifest::parse(json)?;
    search(root, manifest, &freeze)
}

fn check_results(book: &BookId, results: &SearchResults) -> Result<()> {
    let mut paths = HashSet::new();
    ensure!(
        results.hits.len() == results.total_pages.min(TOP)
            && results.hits.iter().all(|hit| {
                &hit.book == book
                    && &hit.locator.book == book
                    && hit.locator.path == hit.path
                    && paths.insert(&hit.path)
            }),
        "检索结果缺项、重复或归属不符"
    );
    Ok(())
}

fn search(root: &Path, mut manifest: Manifest, expected: &Freeze) -> Result<Report> {
    let dir = tempfile::tempdir()?;
    let indexes = manifest.prepare(root, Some(dir.path()))?;
    let mut report = Report::default();
    for case in manifest.queries {
        let query = SearchQuery {
            text: case.q,
            mode: case.mode,
            scope: Scope::Book,
            limit: TOP,
        };
        let mut found = 0;
        let mut targets = 0;
        for (name, book) in &manifest.books {
            let index = indexes
                .get(book)
                .ok_or_else(|| anyhow::anyhow!("缺少书籍索引"))?;
            let results = index.search(&query)?;
            check_results(book, &results)?;
            report.searches += 1;
            let (hits, n) = report.per_book.entry(book.clone()).or_default();
            let Some(pages) = case.relevant.get(name) else {
                continue;
            };
            targets += 1;
            *n += 1;
            if results
                .hits
                .iter()
                .any(|hit| pages.iter().any(|p| p.path == hit.path))
            {
                *hits += 1;
                found += 1;
            }
        }
        report.scores.add(found, targets);
        if targets > 1 {
            report.multi.add(found, targets);
        }
    }
    report.check(expected)?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn incomplete_search_counts_or_missing_hits_are_invalid() -> Result<()> {
        let (manifest, freeze) = Manifest::parse(include_bytes!("../library-dev.json"))?;
        let mut report = Report::default();
        for id in manifest.books.values() {
            report.per_book.insert(id.clone(), (0, 0));
            let mut empty = SearchResults {
                total_pages: 0,
                hits: vec![],
            };
            check_results(id, &empty)?;
            empty.total_pages = 1;
            assert!(check_results(id, &empty).is_err());
        }
        for query in manifest.queries {
            report.scores.add(0, query.relevant.len());
        }
        report.searches = 28;
        report.check(&freeze)?;
        for actual in [0, 27, 29] {
            report.searches = actual;
            assert!(report.check(&freeze).is_err());
        }
        Ok(())
    }
}
