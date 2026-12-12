use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chimera_chm::Chm;
use chimera_chm::meta::{TocNode, Topic, read_binary_toc, read_topics};
use chimera_chm::sitemap::{SitemapItem, parse_sitemap};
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

#[derive(Default, Debug)]
struct TreeStats {
    nodes: usize,
    targets: usize,
    depth: usize,
}

fn tree_stats<T>(items: &[T], fields: fn(&T) -> (bool, &[T])) -> TreeStats {
    let mut stats = TreeStats::default();
    for item in items {
        let (has_target, children) = fields(item);
        let child = tree_stats(children, fields);
        stats.nodes += 1 + child.nodes;
        stats.targets += usize::from(has_target) + child.targets;
        stats.depth = stats.depth.max(1 + child.depth);
    }
    stats
}

fn sitemap_stats(items: &[SitemapItem]) -> TreeStats {
    tree_stats(items, |item| {
        (
            item.local.as_ref().is_some_and(|path| !path.is_empty()),
            &item.children,
        )
    })
}

fn binary_stats(items: &[TocNode]) -> TreeStats {
    tree_stats(items, |item| (item.local.is_some(), &item.children))
}

fn stats(path: &Path) -> (Chm, usize, usize) {
    let chm = open(path);
    let _ = chm
        .system()
        .unwrap_or_else(|_| panic!("system metadata failed"));
    let toc = sitemap_stats(&chm.toc().unwrap_or_else(|_| panic!("TOC failed")).items).nodes;
    let index = sitemap_stats(&chm.index().unwrap_or_else(|_| panic!("index failed")).items).nodes;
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
    let toc_stats = sitemap_stats(&chm.toc().unwrap().items);
    let index_items = &chm.index().unwrap().items;
    let index_stats = sitemap_stats(index_items);
    let double_names = index_items
        .iter()
        .filter(|item| item.names.len() == 2)
        .count();
    assert_eq!((toc_stats.depth, toc_stats.targets), (7, 8033));
    assert_eq!((index_stats.targets, double_names), (21, 21));
    println!(
        "benchmark: TOC={toc}, depth={}, targets={}, index={index}, index targets={}, double Name={double_names}",
        toc_stats.depth, toc_stats.targets, index_stats.targets
    );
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
        if label == "B"
            && let Some(binary) = &binary
        {
            check_binary_toc(&chm, binary, &topics, number);
        }
        let roots = binary.as_ref().map_or(0, Vec::len);
        println!(
            "{label} #{number}: TOC={toc}, index={index}, binary roots={roots}, topics={}",
            topics.len()
        );
        totals.0 += toc;
        totals.1 += index;
    }
    if label == "B" {
        assert_eq!(binary_books, 3);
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

fn check_binary_toc(chm: &Chm, binary: &[TocNode], topics: &[Topic], number: usize) {
    let container = chm.container();
    let stats = binary_stats(binary);
    let contents = container
        .entries()
        .iter()
        .filter(|entry| {
            entry
                .path
                .rsplit_once('.')
                .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("hhc"))
        })
        .collect::<Vec<_>>();
    if contents.is_empty() {
        let targets: HashSet<_> = topics
            .iter()
            .map(|topic| {
                (
                    topic.title.as_deref().unwrap_or(&topic.local),
                    topic.local.as_str(),
                )
            })
            .collect();
        fn unmatched(items: &[TocNode], targets: &HashSet<(&str, &str)>) -> usize {
            items
                .iter()
                .map(|node| {
                    usize::from(
                        node.local
                            .as_deref()
                            .is_some_and(|path| !targets.contains(&(node.title.as_str(), path))),
                    ) + unmatched(&node.children, targets)
                })
                .sum()
        }
        let mismatches = unmatched(binary, &targets);
        println!(
            "B #{number}: binary nodes={}, depth={}, targets={}, topic mismatches={mismatches}, no .hhc",
            stats.nodes, stats.depth, stats.targets
        );
        assert!(stats.nodes > 0 && stats.targets > 0 && stats.depth > 0);
        assert_eq!(mismatches, 0, "B #{number}");
        return;
    }
    let configured = chm.system().unwrap().toc_file.as_deref();
    let entry = contents
        .iter()
        .copied()
        .find(|entry| configured.is_some_and(|path| entry.path.eq_ignore_ascii_case(path)))
        .unwrap_or(contents[0]);
    let text = container
        .read(entry)
        .unwrap_or_else(|_| panic!("B #{number}: cannot read .hhc"));
    let text = parse_sitemap(&text, chm.default_encoding().unwrap());
    let text_stats = sitemap_stats(&text.items);
    let mut comparison = Comparison::default();
    compare_binary_nodes(binary, &text.items, &mut comparison);
    println!(
        "B #{number}: binary nodes={}, depth={}, targets={}; text nodes={}, depth={}, targets={}; raw mismatches={}, normalized mismatches={}, unmatched={}",
        stats.nodes,
        stats.depth,
        stats.targets,
        text_stats.nodes,
        text_stats.depth,
        text_stats.targets,
        comparison.raw,
        comparison.normalized,
        comparison.unmatched
    );
    assert_eq!(
        (comparison.normalized, comparison.unmatched),
        (0, 0),
        "B #{number}"
    );
}

#[derive(Default)]
struct Comparison {
    raw: usize,
    normalized: usize,
    unmatched: usize,
}

fn compare_binary_nodes(binary: &[TocNode], text: &[SitemapItem], result: &mut Comparison) {
    // PHP 样本中，.hhc 有保留换行的标题和空 Name；后者在二进制树中以 Local
    // 为标题。同一本书的两种目录还使用了不同的路径斜杠。仅在比对时规范化。
    for (binary, text) in binary.iter().zip(text) {
        let binary_path = binary.local.as_deref();
        let text_path = text.local.as_deref();
        let same_title = binary.title == text.name;
        let same_path = binary_path == text_path;
        if !same_title || !same_path {
            result.raw += 1;
            let same_path = same_path || binary_path.map(slash_path) == text_path.map(slash_path);
            let same_title = same_title
                || (text.name.is_empty() && binary_path == Some(binary.title.as_str()))
                || without_line_breaks(&binary.title).eq(without_line_breaks(&text.name));
            result.normalized += usize::from(!same_title || !same_path);
        }
        compare_binary_nodes(&binary.children, &text.children, result);
    }
    let common = binary.len().min(text.len());
    result.unmatched +=
        binary_stats(&binary[common..]).nodes + sitemap_stats(&text[common..]).nodes;
}

fn without_line_breaks(text: &str) -> impl Iterator<Item = char> + '_ {
    text.chars().filter(|c| !matches!(c, '\r' | '\n'))
}

fn slash_path(path: &str) -> String {
    path.replace('\\', "/")
}

#[test]
fn sitemap_source_reports_the_selected_text_sitemap() {
    let fixtures = built_fixtures("chmcmd").expect("A fixtures");
    let mut checked = 0;
    for fixture in fixtures {
        let chm = open(fixture.chm_path());
        let toc = chm.toc().expect("toc");
        let has_hhc = chm.container().entries().iter().any(|entry| {
            entry
                .path
                .rsplit_once('.')
                .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("hhc"))
        });
        if fixture.case() == "no-hhc" {
            // 回退到 #TOPICS 时路径相对书根，没有来源文件。
            assert_eq!(toc.source, None, "{}", fixture.case());
        } else if has_hhc && !toc.items.is_empty() {
            let source = toc.source.as_deref().expect("text sitemap source");
            assert!(source.starts_with('/'), "{}", fixture.case());
            assert!(
                source.to_ascii_lowercase().ends_with(".hhc"),
                "{}",
                fixture.case()
            );
            assert!(
                chm.container().entry(source).is_some(),
                "{}",
                fixture.case()
            );
            checked += 1;
        }
        let index = chm.index().expect("index");
        if let Some(source) = index.source.as_deref() {
            assert!(source.to_ascii_lowercase().ends_with(".hhk"));
        }
    }
    assert!(checked > 0);
    // parse_sitemap 本身不知道来源。
    assert_eq!(parse_sitemap(b"<ul></ul>", encoding_rs::UTF_8).source, None);
}
