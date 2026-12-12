use std::path::{Path, PathBuf};
use std::sync::Arc;

use chimera_chm::Chm;
use chimera_chm::meta::{read_binary_toc, read_topics};
use chimera_chm::sitemap::SitemapItem;
use chimera_testkit::ChmlibReader;
use chimera_testkit::{ExpectedToc, built_fixtures, fixtures_dir};

fn open(path: &Path) -> Chm {
    let reader = ChmlibReader::open(path).unwrap_or_else(|_| panic!("reference reader failed"));
    Chm::from_container(Arc::new(reader))
}

fn compare_toc(items: &[SitemapItem], expected: &[ExpectedToc], case: &str) {
    assert_eq!(items.len(), expected.len(), "{case}");
    for (item, expected) in items.iter().zip(expected) {
        assert_eq!(item.name, expected.title, "{case}");
        // expected.json uses rooted paths. The sitemap API preserves the original Local.
        let local = item
            .local
            .as_deref()
            .map(|path| format!("/{}", path.trim_start_matches('/')));
        assert_eq!(local, expected.local, "{case}");
        compare_toc(&item.children, &expected.children, case);
    }
}

#[test]
fn compiled_a_fixtures_match_all_system_and_toc_expectations() {
    let fixtures = built_fixtures("chmcmd").unwrap();
    assert!(fixtures.len() >= 9);
    assert!(fixtures.iter().any(|fixture| fixture.case() == "no-hhc"));
    for fixture in &fixtures {
        let case = fixture.case();
        let expected = fixture.expected().unwrap();
        let chm = open(fixture.chm_path());
        let system = chm.system().unwrap();
        assert_eq!(
            system.title.as_deref(),
            Some(expected.system.title.as_str()),
            "{case}"
        );
        assert_eq!(
            system.default_topic.as_deref(),
            Some(expected.system.default_topic.as_str()),
            "{case}"
        );
        assert_eq!(system.lcid, Some(expected.system.lcid), "{case}");
        assert_eq!(
            chm.default_encoding().unwrap(),
            chimera_chm::encoding::encoding_for_lcid(expected.system.lcid)
        );
        compare_toc(&chm.toc().unwrap().items, &expected.toc, case);
        if case == "no-hhc" {
            assert!(system.toc_file.is_none());
            assert!(!system.has_binary_toc);
            assert!(chm.index().unwrap().items.is_empty());
        }
    }
    println!("A chmcmd: {} books, system and TOC matched", fixtures.len());
}

fn item_count(items: &[SitemapItem]) -> usize {
    items
        .iter()
        .map(|item| 1 + item_count(&item.children))
        .sum()
}

fn stats(path: &Path) -> (Chm, usize, usize) {
    let chm = open(path);
    let _ = chm
        .system()
        .unwrap_or_else(|_| panic!("system metadata failed"));
    let toc = item_count(&chm.toc().unwrap_or_else(|_| panic!("TOC failed")).items);
    let index = item_count(&chm.index().unwrap_or_else(|_| panic!("index failed")).items);
    (chm, toc, index)
}

fn corpus_dir(var: &str, fallback: &str) -> PathBuf {
    std::env::var_os(var).map_or_else(|| fixtures_dir().join(fallback), PathBuf::from)
}

#[test]
fn benchmark_metadata_toc_and_index_match_v1_aggregates() {
    let path = std::env::var_os("CHIMERA_BENCHMARK_CHM").map_or_else(
        || corpus_dir("CHIMERA_CORPUS_C", "corpus-c").join("DND.26.09.13.chm"),
        PathBuf::from,
    );
    if !path.is_file() {
        println!("benchmark: skipped, file unavailable");
        return;
    }
    let (chm, toc, index) = stats(&path);
    let system = chm.system().unwrap();
    assert_eq!(system.lcid, Some(0x0804));
    assert!(system.title.as_ref().is_some_and(|title| !title.is_empty()));
    let default_topic = system.default_topic.as_deref().unwrap_or_default();
    assert!(chm.container().entry(default_topic).is_some());
    let unicode_paths = chm
        .container()
        .entries()
        .iter()
        .filter(|entry| {
            !entry.raw_path.is_ascii()
                && std::str::from_utf8(&entry.raw_path).is_ok_and(|raw| raw == entry.path)
        })
        .count();
    assert!(unicode_paths > 0);
    assert!(chm.toc().unwrap().items.len() >= 10);
    assert_eq!((toc, index), (8514, 21));
    println!("benchmark: TOC={toc}, index={index}");
}

fn check_corpus(label: &str, dir: &Path, empty_index_book: Option<&Path>) {
    if !dir.is_dir() {
        println!("{label}: skipped, directory unavailable");
        return;
    }
    let mut books = std::fs::read_dir(dir)
        .unwrap_or_else(|_| panic!("{label}: cannot read corpus directory"))
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.is_file()
                && path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("chm"))
        })
        .collect::<Vec<_>>();
    books.sort();
    let mut totals = (0, 0);
    let mut binary_books = 0;
    for (index, path) in books.iter().enumerate() {
        let number = index + 1;
        println!("{label} #{number}: checking metadata");
        let (chm, toc, index) = stats(path);
        if empty_index_book == Some(path.as_path()) {
            assert!(chm.container().entries().iter().any(|entry| {
                entry
                    .path
                    .rsplit_once('.')
                    .is_some_and(|(_, suffix)| suffix.eq_ignore_ascii_case("hhk"))
            }));
            assert_eq!(index, 0);
        }
        let container = chm.container().as_ref();
        let binary = read_binary_toc(container)
            .unwrap_or_else(|_| panic!("{label} #{number}: binary TOC failed"));
        let topics = read_topics(container)
            .unwrap_or_else(|_| panic!("{label} #{number}: topic tables failed"));
        binary_books += usize::from(binary.is_some());
        let roots = binary.as_ref().map_or(0, Vec::len);
        println!(
            "{label} #{number}: TOC={toc}, index={index}, binary roots={roots}, topics={}",
            topics.len()
        );
        totals.0 += toc;
        totals.1 += index;
    }
    println!(
        "{label}: {} books, TOC={}, index={}, binary TOC={binary_books} books",
        books.len(),
        totals.0,
        totals.1
    );
}

#[test]
fn corpus_b_metadata_toc_and_index() {
    check_corpus("B", &corpus_dir("CHIMERA_CORPUS_B", "corpus-b"), None);
}

#[test]
fn corpus_c_metadata_toc_and_index() {
    let dir = corpus_dir("CHIMERA_CORPUS_C", "corpus-c");
    let empty_index = dir.join("3R手册-玩家手册.chm");
    check_corpus("C", &dir, Some(&empty_index));
}
