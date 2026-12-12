use super::*;
use chimera_testkit::built_fixtures;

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
    assert!(run(root.path())?.acceptance.times.is_empty());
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
    assert!(run(root.path())?.acceptance.times.is_empty());
    fs::write(root.path().join("example.chm"), file)?;
    let result = run(root.path())?;
    assert_eq!(result.acceptance.top, [1; 4]);
    assert_eq!(result.acceptance.times.len(), 1);
    assert_eq!(result.questions.times.len(), 1);
    assert_eq!(result.questions.top, [0; 4]);
    assert_eq!(result.missed, [("ex-002".into(), "question".into())]);
    Ok(())
}

// 只在 release 的完整 C 层上检查总体命中率，单本书不能代替全部金标的分母。
#[cfg(not(debug_assertions))]
#[test]
fn release_gold_top_three() -> Result<()> {
    let report = run(&corpus_root())?;
    if report.books < 5 {
        eprintln!("跳过，未安装完整 C 层");
        return Ok(());
    }
    assert!(!report.acceptance.times.is_empty());
    assert!(report.acceptance.top[1] * 10 >= report.acceptance.times.len() * 9);
    Ok(())
}
