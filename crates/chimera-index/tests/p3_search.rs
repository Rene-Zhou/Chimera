//! WP3.2 的 A 层检索回归。BookIndex 按书查询，跨书只核对交给调用方的命中与定位。
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use chimera_index::{
    BookIndex, MAX_PAGE_MATCHES, MatchMode, PageInput, Scope, SearchQuery, SearchResults,
};
use chimera_locator::BookId;
use serde::Deserialize;
use tempfile::TempDir;

#[derive(Deserialize)]
struct Fixture {
    files: BTreeMap<String, String>,
    toc: Vec<Node>,
    search: Vec<Expectation>,
}

#[derive(Deserialize)]
struct Node {
    title: String,
    local: String,
    children: Vec<Node>,
}

#[derive(Deserialize)]
struct Expectation {
    q: String,
    expect_paths: Vec<String>,
}

struct Book {
    id: BookId,
    index: BookIndex,
    expected: Vec<Expectation>,
    _dir: TempDir,
}

// 仅供这两个 UTF-8 工程使用，每行一个无嵌套、无实体的正文元素。
// 索引 crate 不依赖 CHM 和 HTML 管线，容器内原始字节与目录另由 A 层测试核对。
fn page(path: &str, html: &str) -> PageInput {
    let body = html
        .split_once("<body>")
        .unwrap()
        .1
        .split_once("</body>")
        .unwrap()
        .0;
    let mut page = PageInput {
        path: path.into(),
        ..Default::default()
    };
    let mut lines = Vec::new();
    for line in body.trim().lines() {
        let (_, rest) = line.split_once('>').unwrap();
        let (text, closing) = rest.split_once("</").unwrap();
        assert!(
            !text.contains(['<', '&']) && !closing.contains('<'),
            "{path}"
        );
        if line.starts_with("<h1>") {
            page.headings.push(text.to_owned());
        }
        lines.push(text);
    }
    page.text = lines.join(" ");
    page
}

// 同页按首个目录位置展示，范围则包含所有引用及其祖先。
fn visit(
    nodes: &[Node],
    pages: &mut BTreeMap<String, PageInput>,
    trail: &mut Vec<(u32, String)>,
    next: &mut u32,
) {
    for node in nodes {
        trail.push((*next, node.title.clone()));
        *next += 1;
        let page = pages.get_mut(&node.local).unwrap();
        if page.section_path.is_empty() {
            page.title = node.title.clone();
            page.section_path = trail.iter().map(|(_, title)| title.clone()).collect();
        }
        for &(id, _) in trail.iter() {
            if !page.toc_ancestors.contains(&id) {
                page.toc_ancestors.push(id);
            }
        }
        visit(&node.children, pages, trail, next);
        trail.pop();
    }
}

impl Book {
    fn load(case: &str) -> Self {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
        let src = root.join("chm-src").join(case);
        let fixture: Fixture =
            serde_json::from_slice(&fs::read(src.join("expected.json")).unwrap()).unwrap();
        let id = BookId::from_content(
            &fs::read(root.join(format!("chm-built/chmcmd/{case}.chm"))).unwrap(),
        );
        let mut pages: BTreeMap<_, _> = fixture
            .files
            .iter()
            .filter(|(path, _)| path.ends_with(".htm"))
            .map(|(path, file)| {
                (
                    path.clone(),
                    page(path, &fs::read_to_string(src.join(file)).unwrap()),
                )
            })
            .collect();
        visit(&fixture.toc, &mut pages, &mut Vec::new(), &mut 0);
        let dir = tempfile::tempdir().unwrap();
        let count = pages.len();
        let index = BookIndex::create(
            &dir.path().join("index"),
            id.clone(),
            pages.into_values().map(Ok),
            count,
            &|_, _| {},
        )
        .unwrap();
        Self {
            id,
            index,
            expected: fixture.search,
            _dir: dir,
        }
    }

    fn search(&self, text: &str, mode: MatchMode, scope: Scope, limit: usize) -> SearchResults {
        self.index
            .search(&SearchQuery {
                text: text.into(),
                mode,
                scope,
                limit,
            })
            .unwrap()
    }

    fn all(&self, text: &str) -> SearchResults {
        self.search(text, MatchMode::Relevance, Scope::Book, 100)
    }
}

fn assert_paths(result: &SearchResults, expected: &[&str]) {
    assert_eq!(result.total_pages, expected.len(), "{expected:?}");
    let mut actual: Vec<_> = result.hits.iter().map(|hit| hit.path.as_str()).collect();
    let mut expected = expected.to_vec();
    actual.sort_unstable();
    expected.sort_unstable();
    assert_eq!(actual, expected);
}

#[test]
fn identical_paths_and_sections_keep_each_books_identity_and_text() {
    let first = Book::load("basic-utf8");
    let second = Book::load("p3-search");
    assert_ne!(first.id, second.id);
    for (book, original) in [(&first, "hilltop"), (&second, "Hilltop")] {
        let result = book.all("hilltop");
        assert_paths(&result, &["/index.htm", "/beacon.htm"]);
        for hit in result.hits {
            let mut section = vec!["Signal Station"];
            if hit.path == "/beacon.htm" {
                section.push("Beacon");
            }
            assert_eq!(hit.section_path, section);
            assert_eq!(hit.book, book.id);
            assert_eq!(hit.matches.len(), 1);
            for locator in [&hit.locator, &hit.matches[0].locator] {
                assert_eq!(locator.book, book.id);
                assert_eq!(locator.path, hit.path);
                assert_eq!(locator.quote.as_ref().unwrap().exact, original);
                locator.validate().unwrap();
            }
        }
    }
    assert_paths(&first.all("SOS"), &[]);
    assert_paths(&second.all("shutter"), &[]);
}

#[test]
fn fixture_queries_match_the_complete_page_sets() {
    let book = Book::load("p3-search");
    let queries: Vec<_> = book.expected.iter().map(|case| case.q.as_str()).collect();
    assert_eq!(queries, ["hilltop", "航标", "SOS", "灯", "星图 SOS"]);
    for case in &book.expected {
        let expected: Vec<_> = case.expect_paths.iter().map(String::as_str).collect();
        assert_paths(&book.all(&case.q), &expected);
    }
}

#[test]
fn repeated_reference_includes_both_branches_without_grafting_children() {
    let book = Book::load("p3-search");
    // 0 Signal Station → 1 Beacon → 2 SOS；0 → 3 Logbook → 4 Relay、5 Lamp。
    // 1 与 4 指向同页，孤页 noise 只在整书中出现。
    for (node, paths) in [
        (
            0,
            &[
                "/index.htm",
                "/beacon.htm",
                "/sos.htm",
                "/log.htm",
                "/lamp.htm",
            ][..],
        ),
        (1, &["/beacon.htm", "/sos.htm"]),
        (2, &["/sos.htm"]),
        (3, &["/log.htm", "/beacon.htm", "/lamp.htm"]),
        (4, &["/beacon.htm"]),
        (5, &["/lamp.htm"]),
        (6, &[]),
    ] {
        let result = book.search("航标", MatchMode::Relevance, Scope::TocSubtree(node), 10);
        assert_paths(&result, paths);
        for hit in result.hits {
            let section = match hit.path.as_str() {
                "/index.htm" => vec!["Signal Station"],
                "/beacon.htm" => vec!["Signal Station", "Beacon"],
                "/sos.htm" => vec!["Signal Station", "Beacon", "SOS"],
                "/log.htm" => vec!["Signal Station", "Logbook"],
                "/lamp.htm" => vec!["Signal Station", "Logbook", "Lamp"],
                _ => unreachable!(),
            };
            assert_eq!(hit.section_path, section);
        }
    }
}

#[test]
fn scoped_exact_phrase_verifies_before_limiting_and_quotes_original_text() {
    let book = Book::load("p3-search");
    // 另有插词、逆序和只有英文的页面，相关性模式可召回。
    let query = |scope, limit| book.search("星图 SOS", MatchMode::ExactPhrase, scope, limit);
    let result = query(Scope::Book, 10);
    assert_paths(&result, &["/beacon.htm", "/lamp.htm"]);
    for hit in &result.hits {
        let original = if hit.path == "/beacon.htm" {
            "星圖 sOs"
        } else {
            "星图 SOS"
        };
        assert_eq!(hit.locator.quote.as_ref().unwrap().exact, original);
        assert_eq!(
            (hit.match_count, hit.matches_total, hit.matches.len()),
            (1, 1, 1)
        );
        let [(start, end)] = hit.snippet.highlights[..] else {
            panic!("短语应连续高亮")
        };
        assert_eq!(&hit.snippet.text[start..end], original);
    }
    assert_paths(&query(Scope::TocSubtree(1), 10), &["/beacon.htm"]);
    assert_paths(&query(Scope::TocSubtree(2), 10), &[]);
    let scoped = query(Scope::TocSubtree(3), 10);
    assert_paths(&scoped, &["/beacon.htm", "/lamp.htm"]);
    for limit in [0, 1] {
        let limited = query(Scope::TocSubtree(3), limit);
        assert_eq!(limited.total_pages, 2);
        assert_eq!(limited.hits, scoped.hits[..limit]);
    }
}

#[test]
fn abbreviations_and_single_characters_rank_topics_above_incidental_mentions() {
    let book = Book::load("p3-search");
    let sos = book.all("sOs");
    assert_eq!(sos.hits[0].path, "/sos.htm");
    let log = sos.hits.iter().find(|hit| hit.path == "/log.htm").unwrap();
    assert_eq!(
        (log.match_count, log.matches_total, log.matches.len()),
        (2, 2, 2)
    );
    assert!(
        log.matches[0]
            .locator
            .quote
            .as_ref()
            .unwrap()
            .prefix
            .ends_with("XSOS ")
    );
    let exact = book.search("SOS", MatchMode::ExactPhrase, Scope::Book, 10);
    assert_paths(
        &exact,
        &[
            "/index.htm",
            "/beacon.htm",
            "/sos.htm",
            "/log.htm",
            "/lamp.htm",
            "/noise.htm",
        ],
    );
    let noise = exact
        .hits
        .iter()
        .find(|hit| hit.path == "/noise.htm")
        .unwrap();
    assert_eq!((noise.match_count, noise.matches_total), (2, 2));

    for term in ["灯", "燈"] {
        let lamps = book.all(term);
        assert_paths(&lamps, &["/beacon.htm", "/lamp.htm", "/noise.htm"]);
        assert_eq!(lamps.hits[0].path, "/lamp.htm");
        let beacon = lamps
            .hits
            .iter()
            .find(|hit| hit.path == "/beacon.htm")
            .unwrap();
        assert_eq!(beacon.locator.quote.as_ref().unwrap().exact, "燈");
    }
}

#[test]
fn page_limit_and_occurrence_cap_preserve_separate_counts_and_order() {
    let book = Book::load("p3-search");
    let result = book.all("灯");
    assert_eq!(result.total_pages, 3);
    let hit = result
        .hits
        .iter()
        .find(|hit| hit.path == "/noise.htm")
        .unwrap();
    assert!(hit.section_path.is_empty());
    assert_eq!((hit.match_count, hit.matches_total), (22, 22));
    assert_eq!(MAX_PAGE_MATCHES, 20);
    assert_eq!(hit.matches.len(), MAX_PAGE_MATCHES);
    for (i, item) in hit.matches.iter().enumerate() {
        let quote = item.locator.quote.as_ref().unwrap();
        assert!(quote.prefix.ends_with(&format!("{:02}", i + 1)));
        assert_eq!(quote.exact, "灯");
        let [(start, end)] = item.snippet.highlights[..] else {
            panic!("每处只高亮一个字")
        };
        assert_eq!(&item.snippet.text[start..end], "灯");
    }
    let limited = book.search("灯", MatchMode::Relevance, Scope::Book, 1);
    assert_eq!(limited.total_pages, 3);
    assert_eq!(limited.hits, result.hits[..1]);
}

#[test]
fn bilingual_abbreviation_retries_after_a_left_boundary_rejection() {
    let book = Book::load("p3-search");
    // “XSOS SOS SOS” 中首个 “SOS SOS” 左侧嵌在词内，后一个有完整词界。
    // 相关性模式允许单独命中英文名称；精确模式仍须有完整的中英短语。
    let text = "求救 SOS SOS";
    assert_paths(
        &book.search(text, MatchMode::ExactPhrase, Scope::Book, 10),
        &[],
    );
    let result = book.all(text);
    assert_paths(&result, &["/log.htm"]);
    let hit = &result.hits[0];
    assert_eq!(
        (hit.match_count, hit.matches_total, hit.matches.len()),
        (1, 1, 1)
    );
    for locator in [&hit.locator, &hit.matches[0].locator] {
        let quote = locator.quote.as_ref().unwrap();
        assert!(quote.prefix.ends_with("XSOS "));
        assert_eq!(quote.exact, "SOS SOS");
    }
}
