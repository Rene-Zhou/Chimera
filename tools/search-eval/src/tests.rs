use super::*;
use chimera_testkit::built_fixtures;

fn build(path: &Path, dir: &Path, book: BookId) -> Result<(BookIndex, Toc)> {
    let chm = Chm::open_path(path)?;
    let paths = PathIndex::build(chm.container().as_ref());
    build_chm(&chm, &paths, dir, book)
}

#[test]
fn fixture_search_expectations() -> anyhow::Result<()> {
    let mut checked = 0;
    for case in built_fixtures("chmcmd")? {
        let expected = case.expected()?;
        if expected.search.is_empty() {
            continue;
        }
        let tmp = tempfile::tempdir()?;
        let (index, _) = build(
            case.chm_path(),
            &tmp.path().join("index"),
            BookId::from_content(&std::fs::read(case.chm_path())?),
        )?;
        for item in expected.search {
            let mut terms = vec![item.q.as_str()];
            match case.case() {
                "enc-gbk" => terms.push("星圖"),
                "enc-big5" => terms.push("潮汐图"),
                _ => {}
            }
            for term in terms {
                let results = index.search(&SearchQuery {
                    text: term.into(),
                    scope: Scope::Book,
                    mode: MatchMode::Relevance,
                    limit: 100,
                })?;
                let mut got = results.hits.into_iter().map(|h| h.path).collect::<Vec<_>>();
                got.sort();
                let mut want = item.expect_paths.clone();
                want.sort();
                assert_eq!(got, want, "{} {term}", case.case());
                checked += 1;
            }
        }
    }
    assert!(checked >= 5);
    Ok(())
}

#[test]
fn grades_ranks_and_denominators() {
    let mut stats = Stats::default();
    stats.add(&[0, 1, 0, 2], &[1, 2], std::time::Duration::from_millis(7));
    stats.add(&[], &[2], std::time::Duration::from_millis(2));
    assert_eq!(stats.top, [0, 1, 1, 0]);
    let expected = (1.0 / 3f64.log2() + 3.0 / 5f64.log2()) / (3.0 + 1.0 / 3f64.log2());
    assert!((stats.ndcg - expected).abs() < 1e-6);
    assert_eq!((stats.percentile(50), stats.percentile(95)), (2.0, 7.0));
}

#[test]
fn missing_books_are_skipped_and_questions_are_separate() -> Result<()> {
    let root = tempfile::tempdir()?;
    let dir = root.path().join("gold");
    assert!(run(root.path(), &[])?.acceptance.times.is_empty());
    fs::create_dir(&dir)?;
    let fixture = built_fixtures("chmcmd")?
        .into_iter()
        .find(|f| f.case() == "basic-utf8")
        .unwrap();
    let file = fs::read(fixture.chm_path())?;
    let gold = serde_json::json!({
        "schema_version":1,
        "book":"example.chm",
        "book_sha256":BookId::from_content(&file),
        "queries":[
            {"id":"ex-001","q":"brass shutter","kind":"phrase","scope":null,"relevant":[{"path":"/BEACON.HTM","grade":2}]},
            {"id":"ex-002","q":"a missing question","kind":"question","scope":null,"relevant":[{"path":"/beacon.htm","grade":2}]}
        ]
    });
    fs::write(
        dir.join("example.chm.gold.json"),
        serde_json::to_vec(&gold)?,
    )?;
    assert!(run(root.path(), &[])?.acceptance.times.is_empty());
    fs::write(root.path().join("example.chm"), file)?;
    let result = run(root.path(), &[])?;
    assert_eq!(result.acceptance.top, [1; 4]);
    assert_eq!(result.acceptance.times.len(), 1);
    assert_eq!(result.questions.times.len(), 1);
    assert_eq!(result.questions.top, [0; 4]);
    assert_eq!(result.missed, [("ex-002".into(), "question".into())]);
    let holdout = dir.join("holdout");
    fs::create_dir(&holdout)?;
    let mut separate = gold;
    separate["queries"].as_array_mut().unwrap().remove(0);
    fs::write(
        holdout.join("example.chm.gold.json"),
        serde_json::to_vec(&separate)?,
    )?;
    let independent = run(root.path(), std::slice::from_ref(&holdout))?;
    assert!(independent.acceptance.times.is_empty());
    assert_eq!(independent.questions.times.len(), 1);
    // 两个目录按书合并后校验，不能跨文件重复计算同一条查询。
    assert!(run(root.path(), &[]).is_err());
    separate["queries"][0]["id"] = "ex-003".into();
    let save = |gold: &serde_json::Value| {
        fs::write(holdout.join("example.chm.gold.json"), gold.to_string())
    };
    save(&separate)?;
    assert!(run(root.path(), &[dir.clone(), holdout.clone()]).is_err());
    separate["queries"][0]["q"] = "another question".into();
    save(&separate)?;
    let merged = run(root.path(), &[])?;
    assert_eq!(merged.books, 1);
    assert_eq!(merged.acceptance.times.len(), 1);
    assert_eq!(merged.questions.times.len(), 2);
    separate["queries"][0]["id"] = "ex-001".into();
    save(&separate)?;
    assert!(run(root.path(), &[]).is_err());
    Ok(())
}

fn validate_manifest(actual: &[(&str, usize)], expected: &[(&str, usize)]) -> Result<()> {
    let mut got = actual.to_vec();
    let mut want = expected.to_vec();
    got.sort_unstable();
    want.sort_unstable();
    ensure!(got == want, "金标书清单或逐书查询数与 CHM_COMPAT §1.4 不符");
    Ok(())
}

// 只在 release 的完整 C 层上检查两组开发集。
#[cfg(not(debug_assertions))]
#[test]
fn release_gold_top_three() -> Result<()> {
    const EXPECTED: [(&str, usize); 5] = [
        ("DND.26.09.13.chm", 30),
        ("Pathfinder.v3.1.0.SC.chm", 12),
        ("PF2 不全书 V1.4（修复版）.chm", 12),
        ("3R手册-玩家手册.chm", 12),
        ("3r三宝书.CHM", 12),
    ];
    let root = corpus_root();
    let mut missing = Vec::new();
    for (name, _) in EXPECTED {
        if !root.join(name).try_exists()? {
            missing.push(name);
        }
    }
    if !missing.is_empty() {
        use std::io::Write;
        writeln!(
            std::io::stderr().lock(),
            "SKIPPED（缺少 {}）",
            missing.join("、")
        )?;
        return Ok(());
    }
    let dirs = development_dirs(&root);
    if dirs.iter().any(|dir| !dir.is_dir()) {
        use std::io::Write;
        writeln!(std::io::stderr().lock(), "SKIPPED（缺少 C 层开发集目录）")?;
        return Ok(());
    }
    let books = read_gold(&dirs[0])?;
    let actual = books
        .iter()
        .map(|g| (g.book.as_str(), g.queries.len()))
        .collect::<Vec<_>>();
    validate_manifest(&actual, &EXPECTED)?;
    let extra = read_gold(&dirs[1])?;
    validate_manifest(
        &extra
            .iter()
            .map(|g| (g.book.as_str(), g.queries.len()))
            .collect::<Vec<_>>(),
        &EXPECTED.map(|(name, _)| (name, 8)),
    )?;
    let report = evaluate(&root, merge(vec![books, extra])?)?;
    assert_eq!(report.books, EXPECTED.len());
    assert_eq!(
        (report.acceptance.times.len(), report.questions.times.len()),
        (111, 7)
    );
    report.acceptance.print("非question");
    assert_eq!(report.subsets[&0].times.len(), 71);
    assert_eq!(report.subsets[&1].times.len(), 40);
    assert_eq!(report.kinds.len(), 8);
    assert_eq!(report.variant_checks, report.kinds["variant"].times.len());
    assert!(
        report.variant_differences.is_empty(),
        "繁简前十有差异 {:?}",
        report.variant_differences
    );
    for (kind, stats) in &report.kinds {
        stats.print(kind);
        assert!(
            stats.top[1] * 4 >= stats.times.len() * 3,
            "{kind} Top-3 低于 75%"
        );
    }
    assert!(
        report.subsets[&0].top[1] * 10 >= 71 * 9,
        "原开发集 Top-3 低于 90%"
    );
    assert!(report.acceptance.top[1] * 10 >= report.acceptance.times.len() * 9);
    Ok(())
}

#[test]
fn exact_phrases_across_elements_and_paragraphs() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let page = PageInput {
        text: extract_text("<p>Save <b>as</b></p><p>Save</p><p>as</p>").text,
        path: "/a".into(),
        ..Default::default()
    };
    let index = BookIndex::create(
        &tmp.path().join("index"),
        BookId::from_content(b"a"),
        [Ok(page)],
        1,
        &|_, _| {},
    )?;
    for term in ["Save  as", "Save\tas", "Save\nas"] {
        let result = index.search(&SearchQuery {
            text: term.into(),
            mode: MatchMode::ExactPhrase,
            scope: Scope::Book,
            limit: 10,
        })?;
        assert_eq!(result.hits[0].match_count, 2);
        assert_eq!(result.hits[0].snippet.highlights, [(0, 7), (8, 15)]);
    }
    Ok(())
}

#[test]
fn gate_rejects_wrong_book_or_query_count() {
    let expected = [("a.chm", 2), ("b.chm", 1)];
    assert!(validate_manifest(&expected, &expected).is_ok());
    for actual in [
        [("a.chm", 1), ("b.chm", 2)],
        [("a.chm", 2), ("c.chm", 1)],
        [("b.chm", 1), ("b.chm", 1)],
    ] {
        assert!(validate_manifest(&actual, &expected).is_err());
    }
    assert!(validate_manifest(&expected[..1], &expected).is_err());
}

#[test]
fn uses_actual_toc_for_nested_and_fallback_scopes() -> Result<()> {
    for (name, scope, word, expected) in [
        (
            "basic-utf8",
            "/Signal Station/Beacon",
            "hilltop",
            "/beacon.htm",
        ),
        ("no-hhc", "/Measuring", "measuring", "/measure.htm"),
    ] {
        let fixture = built_fixtures("chmcmd")?
            .into_iter()
            .find(|f| f.case() == name)
            .unwrap();
        let tmp = tempfile::tempdir()?;
        let (index, toc) = build(
            fixture.chm_path(),
            &tmp.path().join("index"),
            BookId::from_content(&fs::read(fixture.chm_path())?),
        )?;
        let result = index.search(&SearchQuery {
            text: word.into(),
            mode: MatchMode::Relevance,
            scope: Scope::TocSubtree(toc.scope(scope)?),
            limit: 10,
        })?;
        assert_eq!(result.total_pages, 1);
        assert_eq!(result.hits[0].path, expected);
        assert_eq!(result.hits[0].section_path.join("/"), scope[1..]);
    }
    Ok(())
}

#[test]
fn library_dev_queries_every_book_and_scores_each_target_independently() -> Result<()> {
    let report = library::development()?;
    assert_eq!((report.scores.queries, report.searches), (7, 28));
    assert_eq!((report.scores.any, report.scores.all), (7, 7));
    assert_eq!((report.scores.pairs, report.scores.found), (11, 11));
    assert_eq!(report.per_book.len(), 4);
    Ok(())
}

#[test]
fn library_rejects_wrong_book_and_hits_outside_top_three() -> Result<()> {
    let mut manifest: serde_json::Value =
        serde_json::from_str(include_str!("../library-dev.json"))?;
    // A 的 /index.htm 有 port，basic 的同路径没有。第三本有命中，但没有标注。
    manifest["queries"] = serde_json::json!([{
        "q":"port", "relevant":{
            "cross-book-a.chm":[{"path":"/INDEX.htm","grade":2}],
            "basic-utf8.chm":[{"path":"/index.htm","grade":2}]
        }
    }]);
    let root = chimera_testkit::fixtures_dir().join("chm-built/chmcmd");
    let run = |value: &serde_json::Value| library::evaluate(&root, &serde_json::to_vec(value)?);
    let report = run(&manifest)?;
    assert_eq!(
        (report.scores.any, report.scores.all, report.searches),
        (1, 0, 4)
    );
    assert_eq!((report.scores.pairs, report.scores.found), (2, 1));
    let mut missing = manifest.clone();
    missing["books"]
        .as_object_mut()
        .unwrap()
        .remove("basic-utf8.chm");
    assert!(run(&missing).is_err());
    let mut wrong = manifest.clone();
    wrong["books"]["basic-utf8.chm"] = manifest["books"]["cross-book-a.chm"].clone();
    assert!(run(&wrong).is_err());
    manifest["queries"][0]["q"] = "航标".into();
    manifest["queries"][0]["relevant"] = serde_json::json!({
        "p3-search.chm":[{"path":"/noise.htm","grade":2}]
    });
    let report = run(&manifest)?;
    assert_eq!(
        (report.scores.any, report.scores.all, report.scores.found),
        (0, 0, 0)
    );
    Ok(())
}

#[test]
fn actual_repeated_reference_preserves_first_section_and_branch_membership() -> Result<()> {
    let root = chimera_testkit::fixtures_dir().join("chm-built/chmcmd/p3-search.chm");
    let tmp = tempfile::tempdir()?;
    let (index, toc) = build(
        &root,
        &tmp.path().join("index"),
        BookId::from_content(&fs::read(&root)?),
    )?;
    let relay = toc.scope("/Signal Station/Logbook/Relay")?;
    assert_eq!(relay, 4);
    let hits = index.search(&SearchQuery {
        text: "航标".into(),
        mode: MatchMode::Relevance,
        scope: Scope::TocSubtree(relay),
        limit: 10,
    })?;
    assert_eq!(hits.total_pages, 1);
    assert_eq!(hits.hits[0].path, "/beacon.htm");
    assert_eq!(hits.hits[0].section_path, ["Signal Station", "Beacon"]);
    Ok(())
}
