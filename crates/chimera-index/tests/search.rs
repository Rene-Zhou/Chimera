use std::sync::Mutex;

use chimera_index::*;
use chimera_locator::{BookId, Locator};
use tempfile::tempdir;

fn page(path: &str, text: &str) -> PageInput {
    PageInput {
        path: format!("/{path}.htm"),
        text: text.into(),
        ..Default::default()
    }
}

fn query(text: &str) -> SearchQuery {
    SearchQuery {
        text: text.into(),
        mode: MatchMode::Relevance,
        scope: Scope::Book,
        limit: 20,
    }
}

fn build(pages: Vec<PageInput>) -> (tempfile::TempDir, BookIndex) {
    let temp = tempdir().unwrap();
    let count = pages.len();
    let index = BookIndex::create(
        &temp.path().join("index"),
        BookId::from_content(b"abc"),
        pages.into_iter().map(Ok),
        count,
        &|_, _| {},
    )
    .unwrap();
    (temp, index)
}

#[test]
fn variants_single_char_word_folding_and_original_offsets() {
    let body = format!(
        "{}施放法術。法術與Café{}",
        "🦀".repeat(80),
        "圖".repeat(100)
    );
    let (_tmp, index) = build(vec![page("a", &body), page("b", "法术及图鉴")]);
    for text in ["图", "圖", "法术", "法術", "术", "術"] {
        let result = index.search(&query(text)).unwrap();
        assert_eq!(result.total_pages, 2, "{text}");
    }
    let hit = index.search(&query("CAFE")).unwrap().hits.pop().unwrap();
    assert_eq!(hit.locator.quote.unwrap().exact, "Café");
    let results = index.search(&query("法术")).unwrap();
    let hit = results.hits.iter().find(|h| h.path == "/a.htm").unwrap();
    assert_eq!(hit.match_count, 2);
    assert_eq!(hit.snippet.highlights.len(), 2);
    for &(a, b) in &hit.snippet.highlights {
        assert_eq!(&hit.snippet.text[a..b], "法術");
    }
    assert!(hit.snippet.text.chars().count() < 160);
    hit.locator.validate().unwrap();
    assert_eq!(
        Locator::from_deep_link(&hit.locator.to_deep_link().unwrap()).unwrap(),
        hit.locator
    );
    let q = hit.locator.quote.as_ref().unwrap();
    assert_eq!(
        (q.prefix.chars().count(), q.suffix.chars().count()),
        (32, 32)
    );
    assert!(body.contains(&format!("{}{}{}", q.prefix, q.exact, q.suffix)));
    assert!(hit.locator.progress.unwrap() > 0.0);
}

#[test]
fn verify_all_candidates_before_limit_and_count() {
    let mut pages = (0..30)
        .map(|i| page(&i.to_string(), "甲乙 乙丙"))
        .collect::<Vec<_>>();
    pages.push(page("good", "甲乙丙"));
    pages.push(page("two", "甲乙丙 甲乙丙"));
    let (_tmp, index) = build(pages);
    let mut q = query("甲乙丙");
    q.limit = 1;
    let results = index.search(&q).unwrap();
    assert_eq!(results.total_pages, 2);
    assert_eq!(results.hits.len(), 1);
    q.limit = 0;
    assert_eq!(
        index.search(&q).unwrap(),
        SearchResults {
            total_pages: 2,
            hits: vec![]
        }
    );
    assert!(matches!(
        index.search(&query("   ")),
        Err(IndexError::InvalidQuery(_))
    ));
}

#[test]
fn phrase_must_be_contiguous_in_body() {
    let mut title_only = page("c", "not in body");
    title_only.title = "星图 Atlas".into();
    let (_tmp, index) = build(vec![
        page("a", "看星圖 aTLAS!"),
        page("b", "Atlas 以及星图"),
        title_only,
    ]);
    let mut q = query("星图 Atlas");
    assert_eq!(index.search(&q).unwrap().total_pages, 2);
    q.mode = MatchMode::ExactPhrase;
    let results = index.search(&q).unwrap();
    assert_eq!(results.total_pages, 1);
    assert_eq!(
        results.hits[0].locator.quote.as_ref().unwrap().exact,
        "星圖 aTLAS"
    );
}

#[test]
fn scope_ranking_section_and_book_survive_reopen() {
    let mut main = page("main", "术式 法术 图例");
    main.title = "法術".into();
    main.headings = vec!["法術".into()];
    main.section_path = vec!["典籍".into(), "法術".into()];
    main.toc_ancestors = vec![0, 1, 5, 8];
    let mut other = page("b", "法术 法术 法术 法术 法术");
    other.toc_ancestors = vec![0, 11];
    let (tmp, index) = build(vec![main, other, page("orphan", "法术")]);
    let reopened = BookIndex::open(&tmp.path().join("index")).unwrap().unwrap();
    assert_eq!(reopened.book(), index.book());
    let mut q = query("法术");
    let hits = reopened.search(&q).unwrap().hits;
    assert_eq!(hits.len(), 3);
    assert_eq!(hits[0].path, "/main.htm");
    assert_eq!(hits[0].section_path, ["典籍", "法術"]);
    for (node, count) in [(0, 2), (1, 1), (8, 1), (11, 1), (4, 0)] {
        q.scope = Scope::TocSubtree(node);
        assert_eq!(reopened.search(&q).unwrap().total_pages, count);
    }
}

#[test]
fn atomic_rebuild_progress_and_first_source_error() {
    let tmp = tempdir().unwrap();
    let path = tmp.path().join("cache");
    assert!(BookIndex::open(&path).unwrap().is_none());
    let book = BookId::from_content(b"old");
    let progress = Mutex::new(Vec::new());
    let index = BookIndex::create(
        &path,
        book.clone(),
        [Ok(page("a", "old")), Ok(page("b", "old"))],
        2,
        &|n, total| progress.lock().unwrap().push((n, total)),
    )
    .unwrap();
    assert_eq!(*progress.lock().unwrap(), [(1, 2), (2, 2)]);
    let next = BookId::from_content(b"new");
    let broken = [
        Ok(page("new", "new")),
        Err(PageSourceError {
            path: "/x".into(),
            message: "bad".into(),
        }),
    ]
    .into_iter()
    .chain(std::iter::from_fn(|| panic!("read past first error")));
    assert!(matches!(
        BookIndex::create(&path, next.clone(), broken, 3, &|_, _| {}),
        Err(IndexError::PageSource(_))
    ));
    let original = BookIndex::open(&path).unwrap().unwrap();
    assert_eq!(original.book(), &book);
    BookIndex::create(&path, next.clone(), [Ok(page("new", "new"))], 1, &|_, _| {}).unwrap();
    assert_eq!(index.search(&query("old")).unwrap().total_pages, 2);
    assert_eq!(original.search(&query("old")).unwrap().total_pages, 2);
    let current = BookIndex::open(&path).unwrap().unwrap();
    assert_eq!(current.book(), &next);
    assert_eq!(current.search(&query("old")).unwrap().total_pages, 0);
    assert_eq!(current.search(&query("new")).unwrap().total_pages, 1);
}

#[test]
fn latin_word_boundaries_and_substring_phrase() {
    let (_tmp, index) = build(vec![
        page("a", "trace 中 AC。Cafe\u{301}"),
        page("b", "trace"),
    ]);
    let mut q = query("ac");
    let results = index.search(&q).unwrap();
    assert_eq!(results.total_pages, 1);
    assert_eq!(results.hits[0].match_count, 1);
    assert_eq!(results.hits[0].locator.quote.as_ref().unwrap().exact, "AC");
    q.mode = MatchMode::ExactPhrase;
    assert_eq!(index.search(&q).unwrap().total_pages, 2);
    let result = index.search(&query("café")).unwrap();
    assert_eq!(result.total_pages, 1);
    assert_eq!(
        result.hits[0].locator.quote.as_ref().unwrap().exact,
        "Cafe\u{301}"
    );
}

#[test]
fn offsets_after_expansions_deletions_and_overlapping_terms() {
    let (_tmp, index) = build(vec![
        page("fold", "é à 圖鑑 ＡＢＣ Œuvre"),
        page("overlap", "一二三"),
    ]);
    for (q, original) in [("图鉴", "圖鑑"), ("abc", "ＡＢＣ"), ("oeuvre", "Œuvre")] {
        let hit = index.search(&query(q)).unwrap().hits.remove(0);
        assert_eq!(hit.locator.quote.unwrap().exact, original);
        let (a, b) = hit.snippet.highlights[0];
        assert_eq!(&hit.snippet.text[a..b], original);
    }
    let hit = index.search(&query("一二 二三")).unwrap().hits.remove(0);
    assert_eq!(hit.snippet.highlights, [(0, 9)]);
}

#[test]
fn headings_and_toc_title_affect_ranking() {
    let mut heading = page("heading", "指南 章节");
    heading.headings = vec!["指南".into()];
    let mut toc = page("toc", "指南 章节");
    toc.section_path = vec!["指南".into(), "章节".into()];
    let (_tmp, index) = build(vec![page("body", "指南 章节"), heading, toc]);
    let results = index.search(&query("指南")).unwrap();
    assert_eq!(results.hits.last().unwrap().path, "/body.htm");
    assert!(results.hits[0].score > results.hits[1].score);
    assert!(results.hits[1].score > results.hits[2].score);
}

#[test]
fn invalid_path_does_not_publish_broken_locators() {
    let (dir, index) = build(vec![page("a", "test")]);
    let path = dir.path().join("index");
    let bad = PageInput {
        path: "/x#anchor".into(),
        ..Default::default()
    };
    assert!(matches!(
        BookIndex::create(
            &path,
            BookId::from_content(b"bad"),
            [Ok(bad)],
            1,
            &|_, _| {}
        ),
        Err(IndexError::PageSource(_))
    ));
    assert_eq!(
        BookIndex::open(&path).unwrap().unwrap().book(),
        index.book()
    );
}

#[test]
fn concurrent_queries_use_a_stable_snapshot() {
    let (dir, index) = build(vec![page("a", "中文 test")]);
    let path = dir.path().join("index");
    std::thread::scope(|s| {
        for text in ["中文", "中", "test"] {
            let index = &index;
            s.spawn(move || {
                for _ in 0..5 {
                    let hit = index.search(&query(text)).unwrap().hits.remove(0);
                    assert_eq!(hit.path, "/a.htm");
                }
            });
        }
        BookIndex::create(
            &path,
            BookId::from_content(b"new"),
            [Ok(page("b", "中文"))],
            1,
            &|_, _| {},
        )
        .unwrap();
    });
    assert_eq!(index.search(&query("中")).unwrap().hits[0].path, "/a.htm");
}

#[test]
fn single_character_recall_is_independent_of_surrounding_words() {
    let (_tmp, index) = build(vec![
        page("a", "乾坤 瞭臺 法術"),
        page("b", "干 了 台 法术"),
    ]);
    for mode in [MatchMode::Relevance, MatchMode::ExactPhrase] {
        for (q, original) in [
            ("乾", "乾"),
            ("干", "乾"),
            ("瞭", "瞭"),
            ("了", "瞭"),
            ("台", "臺"),
            ("臺", "臺"),
            ("术", "術"),
            ("術", "術"),
        ] {
            let mut request = query(q);
            request.mode = mode;
            let hits = index.search(&request).unwrap().hits;
            assert_eq!(hits.len(), 2, "{mode:?} {q}");
            let hit = hits.iter().find(|h| h.path == "/a.htm").unwrap();
            assert_eq!(hit.match_count, 1);
            assert_eq!(hit.locator.quote.as_ref().unwrap().exact, original);
        }
    }
    assert_eq!(index.search(&query("乾坤")).unwrap().total_pages, 1);
    assert_eq!(index.search(&query("乾 法術")).unwrap().total_pages, 2);
}

#[test]
fn exact_whitespace_preserves_original_bytes() {
    let text = "前 Save\t \n as 后";
    let (_tmp, index) = build(vec![page("a", text)]);
    for term in ["Save as", "Save  as", "Save\tas", "Save\nas"] {
        let mut q = query(term);
        q.mode = MatchMode::ExactPhrase;
        let hit = index.search(&q).unwrap().hits.remove(0);
        assert_eq!(hit.locator.quote.unwrap().exact, "Save\t \n as");
        assert_eq!(hit.snippet.highlights, [(4, 4 + "Save\t \n as".len())]);
    }
}

#[test]
fn exact_must_cover_whole_expansions() {
    let (_tmp, index) = build(vec![
        page("one", "ß"),
        page("two", "ßs"),
        page("three", "sß"),
        page("many", "ß ß"),
    ]);
    let mut q = query("s");
    q.mode = MatchMode::ExactPhrase;
    let results = index.search(&q).unwrap();
    assert_eq!(results.total_pages, 2);
    for hit in results.hits {
        assert_eq!(hit.match_count, 1);
        assert_eq!(hit.locator.quote.unwrap().exact, "s");
    }
    q.text = "ss".into();
    let hits = index.search(&q).unwrap().hits;
    assert_eq!(hits.len(), 4);
    for hit in hits {
        assert_eq!(hit.locator.quote.unwrap().exact, "ß");
        if hit.path == "/many.htm" {
            assert_eq!(hit.match_count, 2);
            assert_eq!(hit.snippet.highlights, [(0, 2), (3, 5)]);
        } else {
            assert_eq!(hit.match_count, 1);
        }
    }
}

#[test]
fn punctuation_and_size_limits() {
    let (_tmp, index) = build(vec![page(
        "a",
        &format!("{} ・ ･ 。 ，,.!? かな", "z".repeat(100_000)),
    )]);
    for mode in [MatchMode::Relevance, MatchMode::ExactPhrase] {
        for term in ["・", "･", "。！？？", "，,．。", "!?"] {
            let mut q = query(term);
            q.mode = mode;
            assert_eq!(index.search(&q).unwrap().total_pages, 0);
        }
    }
    assert_eq!(index.search(&query("かな")).unwrap().total_pages, 1);
    for term in ["a".repeat(513), "法".repeat(2000), "x ".repeat(2049)] {
        assert!(matches!(
            index.search(&query(&term)),
            Err(IndexError::InvalidQuery(_))
        ));
    }
}
