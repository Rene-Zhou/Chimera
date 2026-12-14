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
fn per_page_matches_keep_original_context_and_report_the_full_count() {
    let body = (0..27)
        .map(|i| format!("段落{i:02}{}🎲Café 结束", "相同".repeat(18)))
        .collect::<Vec<_>>()
        .join(" ");
    let (_tmp, index) = build(vec![page("a", &body)]);
    let result = index.search(&query("CAFE")).unwrap();
    let hit = &result.hits[0];
    assert_eq!(hit.matches_total, 27);
    assert_eq!(hit.matches.len(), 20);
    for (i, occurrence) in hit.matches.iter().enumerate() {
        let quote = occurrence.locator.quote.as_ref().unwrap();
        let [(start, end)] = occurrence.snippet.highlights[..] else {
            panic!("expected one highlight");
        };
        assert_eq!(&occurrence.snippet.text[start..end], "Café");
        assert_eq!(quote.exact, "Café");
        assert!(
            quote
                .prefix
                .ends_with(&format!("段落{i:02}{}🎲", "相同".repeat(18)))
        );
        assert!(quote.suffix.starts_with(" 结束"));
        assert_eq!(occurrence.locator.path, "/a.htm");
    }
    let json = serde_json::to_value(hit).unwrap();
    assert!(json.get("matches").is_none());
    assert!(json.get("matches_total").is_none());
}

#[test]
fn per_page_exact_matches_include_overlaps_after_normalization() {
    let (_tmp, index) = build(vec![page("a", "🎲ＡＡＡ 🎲aaa")]);
    let mut q = query("aa");
    q.mode = MatchMode::ExactPhrase;
    let results = index.search(&q).unwrap();
    let hit = &results.hits[0];
    assert_eq!(hit.match_count, 2);
    assert_eq!(hit.matches_total, 4);
    assert_eq!(
        hit.matches
            .iter()
            .map(|item| {
                let (start, end) = item.snippet.highlights[0];
                &item.snippet.text[start..end]
            })
            .collect::<Vec<_>>(),
        ["ＡＡ", "ＡＡ", "aa", "aa"]
    );
}

#[test]
fn long_original_overlaps_keep_bounded_quotes_and_snippets() {
    let marks = "\u{301}".repeat(10_000);
    let body = format!("🎲前 a{marks}a{marks}a{marks} ")
        .repeat(11)
        .trim_end()
        .to_owned();
    let (_tmp, index) = build(vec![page("long", &body)]);
    let mut q = query("aa");
    q.mode = MatchMode::ExactPhrase;
    let hit = index.search(&q).unwrap().hits.pop().unwrap();
    assert_eq!((hit.matches_total, hit.matches.len()), (22, 20));
    for (snippet, locator) in std::iter::once((&hit.snippet, &hit.locator)).chain(
        hit.matches
            .iter()
            .map(|item| (&item.snippet, &item.locator)),
    ) {
        let quote = locator.quote.as_ref().unwrap();
        assert!(quote.exact.starts_with("a\u{301}"));
        assert!(quote.exact.chars().count() <= 512);
        assert!(snippet.text.chars().count() <= 256);
        assert!(!snippet.highlights.is_empty());
        for &(start, end) in &snippet.highlights {
            assert!(snippet.text[start..end].starts_with("a\u{301}"));
        }
        locator.validate().unwrap();
    }
    assert!(
        hit.matches
            .windows(2)
            .all(|pair| { pair[0].locator.progress.unwrap() < pair[1].locator.progress.unwrap() })
    );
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
    // 未规范化（不以 / 开头）的路径仍让构建失败，并保留旧索引。字面 `#` 的情况见下方的跳过测试。
    let bad = PageInput {
        path: "x.htm".into(),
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
    let only_count = index
        .search(&SearchQuery {
            limit: 0,
            ..query("干")
        })
        .unwrap();
    assert_eq!(only_count.total_pages, 2);
    assert!(only_count.hits.is_empty());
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

#[test]
fn fallback_frequency_never_displaces_a_direct_hit() {
    let mut pages = vec![page("target", "干")];
    let repeated = "乾坤 乾隆 ".repeat(600);
    pages.extend((1..750).map(|i| page(&i.to_string(), &repeated)));
    let (dir, index) = build(pages);
    let mut q = query("干");
    q.limit = 10;
    if !cfg!(debug_assertions) {
        fn size(path: &std::path::Path) -> u64 {
            if path.is_file() {
                return path.metadata().unwrap().len();
            }
            std::fs::read_dir(path)
                .unwrap()
                .map(|e| size(&e.unwrap().path()))
                .sum()
        }
        let mut times = Vec::new();
        for _ in 0..40 {
            let start = std::time::Instant::now();
            index.search(&q).unwrap();
            times.push(start.elapsed());
        }
        times.sort();
        eprintln!("合成索引 {} bytes p95 {:?}", size(dir.path()), times[37]);
    }
    let results = index.search(&q).unwrap();
    assert_eq!(results.total_pages, 750);
    assert_eq!(results.hits[0].path, "/target.htm");
    assert!(results.hits[0].score > results.hits[1].score);
    let results = index.search(&query("乾")).unwrap();
    assert_eq!(results.hits[0].locator.quote.as_ref().unwrap().exact, "乾");
    assert_eq!(results.hits[0].match_count, 1200);
}

#[test]
fn contextual_word_precedes_character_fold_and_controls_highlights() {
    let (_dir, index) = build(vec![page("a", "乾坤 干"), page("b", "干坤 干坤 干坤")]);
    for mode in [MatchMode::ExactPhrase, MatchMode::Relevance] {
        let mut q = query("乾坤");
        q.mode = mode;
        let hits = index.search(&q).unwrap().hits;
        assert_eq!(hits[0].path, "/a.htm");
        assert_eq!(hits[0].locator.quote.as_ref().unwrap().exact, "乾坤");
        q.text = "干".into();
        let hits = index.search(&q).unwrap().hits;
        let direct = hits.iter().find(|h| h.path == "/a.htm").unwrap();
        assert_eq!(direct.match_count, 1);
        assert_eq!(direct.locator.quote.as_ref().unwrap().exact, "干");
    }
}

#[test]
fn decomposed_kana_keeps_voicing_and_original_span() {
    let (_dir, index) = build(vec![
        page("a", "前か\u{3099} は\u{309a}後"),
        page("b", "前が ぱ後"),
        page("c", "前か は後"),
    ]);
    for mode in [MatchMode::ExactPhrase, MatchMode::Relevance] {
        for (needle, quote) in [
            ("が", "か\u{3099}"),
            ("か\u{3099}", "か\u{3099}"),
            ("ぱ後", "は\u{309a}後"),
        ] {
            let mut q = query(needle);
            q.mode = mode;
            let result = index.search(&q).unwrap();
            assert_eq!(result.total_pages, 2);
            let h = result.hits.iter().find(|h| h.path == "/a.htm").unwrap();
            assert_eq!(h.locator.quote.as_ref().unwrap().exact, quote);
            let (start, end) = h.snippet.highlights[0];
            assert_eq!(&h.snippet.text[start..end], quote);
        }
    }
    assert_eq!(index.search(&query("か")).unwrap().total_pages, 1);
}

#[test]
fn exact_short_fields_respect_expansion_boundaries() {
    let mut special = page("a", "s");
    special.title = "ß".into();
    special.headings = vec!["ß".into()];
    special.section_path = vec!["ß".into(), "ß".into()];
    let mut plain = page("b", "s");
    plain.title = "x".into();
    plain.section_path = vec!["x".into(), "x".into()];
    let mut real = page("c", "s");
    real.title = "s".into();
    let (_dir, index) = build(vec![special, plain, real]);
    let mut q = query("s");
    q.mode = MatchMode::ExactPhrase;
    let hits = index.search(&q).unwrap().hits;
    assert_eq!(hits[0].path, "/c.htm");
    assert_eq!(hits[1].score, hits[2].score);
}

#[test]
fn bilingual_recall_uses_alternatives_but_keeps_english_phrase_intact() {
    let mut both = page("both", "星图（Star Map）");
    both.title = "星图".into();
    let mut list = page("list", &"星图（Star Map） ".repeat(60));
    list.headings = (0..80).map(|i| format!("章节{i}")).collect();
    let (_dir, index) = build(vec![
        both,
        list,
        page("zh", "星圖"),
        page("en", "Star Map"),
        page("apart", "Map and Star"),
        page("partial", "starmap"),
    ]);
    for term in ["星图 Star Map", "Star Map 星圖", "星圖Star Map"] {
        let mut q = query(term);
        let r = index.search(&q).unwrap();
        assert_eq!(r.total_pages, 4);
        assert_eq!(r.hits[0].path, "/both.htm");
        let en = r.hits.iter().find(|h| h.path == "/en.htm").unwrap();
        assert_eq!(en.locator.quote.as_ref().unwrap().exact, "Star Map");
        q.mode = MatchMode::ExactPhrase;
        assert_eq!(index.search(&q).unwrap().total_pages, 0);
    }
    assert_eq!(index.search(&query("Star Map")).unwrap().total_pages, 4);
}

#[test]
fn topic_title_beats_repeated_incidental_mentions() {
    let mut entry = page("entry", "海图集 定义");
    entry.title = "海圖集".into();
    entry.section_path = vec!["第一卷".into(), "航海".into(), "海圖集".into()];
    let mut other = page("other", &"海图集 ".repeat(100));
    other.title = "古代海图集汇编".into();
    other.section_path = vec![other.title.clone()];
    other.headings = vec!["海图集".into(), "条目".into()];
    let (_dir, index) = build(vec![other, entry]);
    for term in ["海图集", "海圖集"] {
        assert_eq!(
            index.search(&query(term)).unwrap().hits[0].path,
            "/entry.htm"
        );
    }
}

#[test]
fn inline_bilingual_entry_on_a_long_page_beats_references() {
    let entry = format!("{} 星圖集（Star Atlas） 说明", "其他章节。".repeat(2000));
    let (_tmp, index) = build(vec![
        page("entry", &entry),
        page("links", &"另见星图集、".repeat(10)),
    ]);
    for q in ["星图集", "星圖集", "星图集 Star Atlas"] {
        assert_eq!(index.search(&query(q)).unwrap().hits[0].path, "/entry.htm");
    }
}

#[test]
fn bilingual_definitions_outrank_inline_citations() {
    let mut entry = page(
        "entry",
        &format!("{} 星图 （Star Map） 用来导航。", "背景。".repeat(2000)),
    );
    entry.section_path = vec!["手册".into(), "图例".into()];
    let (_dir, index) = build(vec![
        page("list", "参考 星图 Star Map，另见 星图（Star Map）、星图。"),
        entry,
    ]);
    for term in ["星图", "星图 Star Map"] {
        assert_eq!(
            index.search(&query(term)).unwrap().hits[0].path,
            "/entry.htm"
        );
    }
}

#[test]
fn fallback_remaps_only_original_spans_also_with_expansions() {
    let (_dir, index) = build(vec![
        page("shifted", "ß 前か\u{3099} 乾坤"),
        page("aligned", "图 乾坤 "),
    ]);
    let r = index.search(&query("干")).unwrap();
    assert_eq!(r.total_pages, 2);
    for h in r.hits {
        assert_eq!(h.locator.quote.unwrap().exact, "乾");
        let (a, b) = h.snippet.highlights[0];
        assert_eq!(&h.snippet.text[a..b], "乾");
    }
}

#[test]
fn literal_hash_filename_is_skipped_without_failing_the_book() {
    // CHM 中字面带 `#` 的文件名（经 `%23` 链接）无法表示为 Locator.path，只跳过该页。
    let mut odd = page("guide/topic", "mooncalf lantern");
    odd.path = "/guide/topic#1.htm".into();
    let (_temp, index) = build(vec![odd, page("guide/other", "mooncalf harbor")]);
    let results = index.search(&query("mooncalf")).unwrap();
    let paths: Vec<_> = results.hits.iter().map(|hit| hit.path.as_str()).collect();
    assert_eq!(paths, ["/guide/other.htm"]);
}

#[test]
fn single_han_details_include_contextual_and_direct_forms_once() {
    let (_tmp, index) = build(vec![page("mixed", "🎲乾坤 干 乾坤")]);
    for text in ["干", "乾"] {
        for mode in [MatchMode::Relevance, MatchMode::ExactPhrase] {
            let results = index
                .search(&SearchQuery {
                    mode,
                    ..query(text)
                })
                .unwrap();
            let hit = &results.hits[0];
            assert_eq!(hit.matches_total, 3);
            let quotes: Vec<_> = hit
                .matches
                .iter()
                .map(|m| m.locator.quote.as_ref().unwrap().exact.as_str())
                .collect();
            assert_eq!(quotes, ["乾", "干", "乾"]);
            for (m, expected) in hit.matches.iter().zip([(2, 3), (5, 6), (7, 8)]) {
                let [(a, b)] = m.snippet.highlights[..] else {
                    panic!()
                };
                let utf16 = |i| m.snippet.text[..i].encode_utf16().count();
                assert_eq!((utf16(a), utf16(b)), expected);
                m.locator.validate().unwrap();
            }
        }
    }
}

#[test]
fn dotted_initials_are_one_bounded_abbreviation() {
    let (_tmp, index) = build(vec![
        page("good", "中文Ａ．Ｃ．与 A.C. 兼容"),
        page("apart", "C and A. A C"),
        page("inside", "XA.C. A.Cat"),
        page("plain", "AC 和ＡＣ。trace ac2"),
    ]);
    let r = index.search(&query("A.C.")).unwrap();
    assert_eq!(r.total_pages, 1);
    assert_eq!(r.hits[0].matches_total, 2);
    assert_eq!(r.hits[0].locator.quote.as_ref().unwrap().exact, "Ａ．Ｃ．");
    let plain = index.search(&query("AC")).unwrap();
    assert_eq!(plain.total_pages, 1);
    assert_eq!(plain.hits[0].matches_total, 2);
}

#[test]
fn dotted_initials_reject_attached_components_only_in_relevance_mode() {
    let cases = [
        "A.C.D.",
        "B.A.C.",
        "A.C.2",
        "A.C.Xray",
        "２．ａ．Ｃ．",
        "Ａ．Ｃ．Ｄ",
        "prefix.A.C.",
        "XA.C. A C",
        "A.C.β",
        "A.C.９",
    ];
    let (_tmp, index) = build(
        cases
            .iter()
            .enumerate()
            .map(|(i, text)| page(&i.to_string(), text))
            .collect(),
    );
    for term in ["A.C.", "a.C", "Ａ．ｃ．", "ａ．Ｃ"] {
        let mut q = query(term);
        let relevant = index.search(&q).unwrap();
        assert_eq!(
            relevant.total_pages,
            0,
            "{term}: {:?}",
            relevant.hits.iter().map(|h| &h.path).collect::<Vec<_>>()
        );
        q.mode = MatchMode::ExactPhrase;
        let exact = index.search(&q).unwrap();
        assert_eq!(exact.total_pages, cases.len(), "{term}");
        for hit in exact.hits {
            assert_eq!((hit.match_count, hit.matches_total), (1, 1));
            let text = &hit.locator.quote.as_ref().unwrap().exact;
            assert_eq!(text.chars().count(), term.chars().count());
        }
    }
}

#[test]
fn standalone_initials_preserve_punctuation_context_and_original_ranges() {
    let (_tmp, index) = build(vec![
        page(
            "mixed",
            "🎲B.A.C.中Ａ．ｃ．文（a.C.）A.C.D. B. A.c. Next A.Cat",
        ),
        page("end", "A.C"),
        page("punctuation", "A.C.，见 A.C.。 A.C."),
        page("plain", "Star.Map.Next"),
    ]);
    for (term, expected) in [
        ("Ａ．C．", ["Ａ．ｃ．", "a.C.", "A.c."]),
        ("a.c", ["Ａ．ｃ", "a.C", "A.c"]),
    ] {
        let result = index.search(&query(term)).unwrap();
        assert_eq!(result.total_pages, if term == "a.c" { 3 } else { 2 });
        let punctuation = result
            .hits
            .iter()
            .find(|h| h.path == "/punctuation.htm")
            .unwrap();
        assert_eq!((punctuation.match_count, punctuation.matches_total), (3, 3));
        let hit = result.hits.iter().find(|h| h.path == "/mixed.htm").unwrap();
        assert_eq!(
            (hit.match_count, hit.matches_total, hit.matches.len()),
            (3, 3, 3)
        );
        assert_eq!(hit.locator.quote.as_ref().unwrap().exact, expected[0]);
        let highlights: Vec<_> = hit
            .snippet
            .highlights
            .iter()
            .map(|&(a, b)| &hit.snippet.text[a..b])
            .collect();
        assert_eq!(highlights, expected);
        for (item, text) in hit.matches.iter().zip(expected) {
            assert_eq!(item.locator.quote.as_ref().unwrap().exact, text);
            let [(a, b)] = item.snippet.highlights[..] else {
                panic!()
            };
            assert_eq!(&item.snippet.text[a..b], text);
        }
        let first = &hit.matches[0].snippet;
        let (a, b) = first.highlights[0];
        assert_eq!(first.text[..a].encode_utf16().count(), 9);
        assert_eq!(
            first.text[..b].encode_utf16().count(),
            9 + expected[0].chars().count()
        );
    }
    let plain = index.search(&query("Map")).unwrap();
    assert_eq!(plain.total_pages, 1);
    assert_eq!(plain.hits[0].locator.quote.as_ref().unwrap().exact, "Map");
}

#[test]
fn repeated_subtree_references_count_each_page_once_before_truncation() {
    let pages = (0..203)
        .map(|i| PageInput {
            toc_ancestors: vec![0, 1, 1, 10, 11],
            section_path: vec!["第一章".into(), "详情".into()],
            ..page(&format!("{i:03}"), &"甲".repeat(23))
        })
        .chain([page("outside", "甲甲")])
        .collect();
    let (_tmp, index) = build(pages);
    for (node, limit) in [(0, 0), (1, 1), (10, 200), (11, 20)] {
        let results = index
            .search(&SearchQuery {
                scope: Scope::TocSubtree(node),
                mode: MatchMode::ExactPhrase,
                limit,
                ..query("甲甲")
            })
            .unwrap();
        assert_eq!((results.total_pages, results.hits.len()), (203, limit));
        for (i, hit) in results.hits.iter().enumerate() {
            assert_eq!(hit.path, format!("/{i:03}.htm"));
            assert_eq!(hit.section_path, ["第一章", "详情"]);
            assert_eq!((hit.matches_total, hit.matches.len()), (22, 20));
            assert_eq!(
                hit.matches[19].locator.quote.as_ref().unwrap().prefix,
                "甲".repeat(19)
            );
        }
    }
}

#[test]
fn rejected_prefix_retries_without_double_counting_accepted_names() {
    let body = format!("{}🎲XSOS SOS SOS SOS", "XSOSX ".repeat(10_000));
    let (_tmp, index) = build(vec![page("a", &body)]);
    let r = index.search(&query("求救 SOS SOS")).unwrap();
    let hit = &r.hits[0];
    assert_eq!((hit.match_count, hit.matches_total), (1, 2));
    let offsets: Vec<_> = hit
        .matches
        .iter()
        .map(|m| {
            let [(start, end)] = m.snippet.highlights[..] else {
                panic!()
            };
            assert_eq!(&m.snippet.text[start..end], "SOS SOS");
            let utf16 = |i| m.snippet.text[..i].encode_utf16().count();
            (utf16(start), utf16(end))
        })
        .collect();
    assert_eq!(offsets, [(25, 32), (25, 32)]);
    assert!(hit.matches[0].locator.progress < hit.matches[1].locator.progress);
}

#[test]
fn contextual_only_han_keeps_each_original_match() {
    let (_tmp, index) = build(vec![page("a", "藉口 借 藉口")]);
    let hit = index.search(&query("借")).unwrap().hits.remove(0);
    assert_eq!((hit.match_count, hit.matches_total), (3, 3));
    let quotes: Vec<_> = hit
        .matches
        .iter()
        .map(|m| m.locator.quote.as_ref().unwrap().exact.as_str())
        .collect();
    assert_eq!(quotes, ["藉", "借", "藉"]);
}
