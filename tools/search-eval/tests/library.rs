//! 只用 A 层样本，从进程边界检查两个输出流与退出码。

use std::fs;
use std::path::Path;
use std::process::Command;

use anyhow::Result;
use chimera_locator::BookId;
use serde_json::{Value, json};

const A: &str = "private-a.chm";
const B: &str = "private-b.chm";
const MANIFEST: &str = "private-manifest.json";
const FREEZE: &str = "private-freeze.json";
const DEV: &str = "--library-gold";
const CHECK: &str = "--library-preflight";
const SAVE: &str = "--library-freeze";
const RUN: &str = "--library-summary";

fn sample(root: &Path) -> Result<Value> {
    let fixtures = chimera_testkit::fixtures_dir().join("chm-built/chmcmd");
    let mut manifest = json!({
        "schema_version": 1,
        "books": {},
        "queries": [
            {"q":"brass shutter", "relevant":{
                (A): [{"path":"/BEACON.htm","grade":2}],
                (B): [{"path":"/index.htm","grade":2}]
            }},
            {"q":"privateAbsentToken", "relevant":{(B): [{"path":"/chapter.htm","grade":2}]}},
            {"q":"port", "relevant":{(B): [{"path":"/index.htm","grade":2}]}}
        ]
    });
    for (name, source) in [(A, "basic-utf8.chm"), (B, "cross-book-a.chm")] {
        let data = fs::read(fixtures.join(source))?;
        manifest["books"][name] = json!(BookId::from_content(&data));
        fs::write(root.join(name), data)?;
    }
    fs::write(root.join(MANIFEST), manifest.to_string())?;
    Ok(manifest)
}

fn invoke(root: &Path, args: &[&str], ok: bool) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_chimera-search-eval"))
        .env("CHIMERA_CORPUS_C", root)
        .env("RUST_BACKTRACE", "1")
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(output.status.success(), ok, "{args:?} {stdout} {stderr}");
    if args[0] != DEV || !ok {
        for secret in [
            root.to_str().unwrap(),
            "private",
            "44f1b5a8",
            "3f76b6ef",
            "brass shutter",
            "xsos",
            "port",
            "beacon",
            "chapter",
            "hilltop",
            "signal station",
            "cross-book",
            ".htm",
            ".chm",
            ".json",
        ] {
            for stream in [&stdout, &stderr] {
                assert!(!stream.to_lowercase().contains(secret), "{stream}");
            }
        }
        if ok {
            assert!(stderr.is_empty());
        } else {
            assert!(stdout.is_empty());
            assert_eq!(stderr.trim(), "跨书评测无效");
        }
    }
    stdout
}

#[test]
fn development_rejects_missing_wrong_book_and_non_page_targets() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let mut data = sample(root)?;
    for path in [
        "/absent.htm",
        "/chapter.htm",
        "/contents.hhc",
        "/beacon.htm#part",
    ] {
        data["queries"][0]["relevant"][A][0]["path"] = path.into();
        fs::write(root.join(MANIFEST), data.to_string())?;
        invoke(root, &[DEV, MANIFEST], false);
        invoke(root, &[CHECK, MANIFEST], false);
    }
    Ok(())
}

#[test]
fn duplicate_json_keys_do_not_silently_shrink_denominators() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let fixtures = chimera_testkit::fixtures_dir().join("chm-built/chmcmd");
    fs::copy(fixtures.join("basic-utf8.chm"), root.join(A))?;
    fs::copy(fixtures.join("cross-book-a.chm"), root.join(B))?;
    let raw = r#"{
        "schema_version":1,
        "books":{
            BOOKS
            "private-a.chm":"44f1b5a8f61208d14e7529651a1ed474f64e879aefe1785a0bf62087a1510279",
            "private-b.chm":"3f76b6ef8a525793c938a13ae444b10549c60d551fd7ef09f3d5a6729856417b"
        },
        "queries":[{"q":"brass shutter","relevant":{
            TARGETS
            "private-a.chm":[{"path":"/beacon.htm","grade":2}]
        }}]
    }"#;
    for key in ["private-a.chm", r"private-\u0061.chm"] {
        for (books, targets) in [
            (format!(r#""{key}":"{}", "#, "0".repeat(64)), String::new()),
            (
                String::new(),
                format!(r#""{key}":[{{"path":"/missing.htm","grade":3}}], "#),
            ),
        ] {
            let bytes = raw
                .replace("BOOKS", &books)
                .replace("TARGETS", &targets)
                .into_bytes();
            fs::write(root.join(MANIFEST), &bytes)?;
            invoke(root, &[DEV, MANIFEST], false);
            invoke(root, &[CHECK, MANIFEST], false);
            invoke(root, &[SAVE, MANIFEST, FREEZE], false);
            assert!(!root.join(FREEZE).exists());
            // 摘要与覆盖后的分母均匹配，验收仍须拒绝原始重键。
            let frozen = json!({"manifest_sha256":BookId::from_content(&bytes),
                                "books":2,"queries":1,"pairs":1});
            fs::write(root.join(FREEZE), frozen.to_string())?;
            invoke(root, &[RUN, MANIFEST, FREEZE], false);
            fs::remove_file(root.join(FREEZE))?;
        }
    }
    Ok(())
}

#[test]
fn independent_counts_partial_hits_zero_results_and_privacy() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let data = sample(root)?;
    invoke(root, &[SAVE, MANIFEST, FREEZE], true);
    invoke(root, &[SAVE, MANIFEST, FREEZE], false);
    let frozen: Value = serde_json::from_slice(&fs::read(root.join(FREEZE))?)?;
    assert_eq!(
        frozen,
        json!({
            "manifest_sha256":BookId::from_content(data.to_string().as_bytes()),
            "books":2, "queries":3, "pairs":4
        })
    );
    let check = invoke(root, &[CHECK, MANIFEST, FREEZE], true);
    assert!(!check.contains("Top-3"));
    let summary = invoke(root, &[RUN, MANIFEST, FREEZE], true);
    for line in [
        "2 本，3 条查询，4 对，6 次逐书检索",
        "查询与目标书配对 Top-3 2/4",
        "所有目标书 Top-3 1/3",
        "至少一本目标书 Top-3 2/3",
        "多目标子集 查询与目标书配对 Top-3 1/2",
        "多目标子集 所有目标书 Top-3 0/1",
        "多目标子集 至少一本目标书 Top-3 1/1",
    ] {
        assert!(summary.contains(line), "{summary}");
    }
    for field in ["books", "queries", "pairs", "manifest_sha256"] {
        let mut bad = frozen.clone();
        bad[field] = if field == "manifest_sha256" {
            json!("f".repeat(64))
        } else {
            json!(1)
        };
        fs::write(root.join(FREEZE), bad.to_string())?;
        invoke(root, &[RUN, MANIFEST, FREEZE], false);
        invoke(root, &[CHECK, MANIFEST, FREEZE], false);
    }
    fs::write(root.join(FREEZE), frozen.to_string())?;
    fs::write(root.join(MANIFEST), format!("{data}\n"))?;
    invoke(root, &[RUN, MANIFEST, FREEZE], false);
    fs::write(root.join(MANIFEST), data.to_string())?;
    fs::write(root.join(B), b"private-replacement")?;
    invoke(root, &[RUN, MANIFEST, FREEZE], false);
    fs::remove_file(root.join(B))?;
    invoke(root, &[RUN, MANIFEST, FREEZE], false);
    invoke(root, &[RUN, MANIFEST], false);
    invoke(root, &[RUN, "private-absent", FREEZE], false);
    Ok(())
}

#[test]
fn preflight_never_searches_and_execution_errors_invalidate_the_run() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let mut data = sample(root)?;
    // 超过检索引擎的 4096 字节限制。放在最后，已成功的查询也不得输出分数。
    data["queries"][2]["q"] = "private".repeat(600).into();
    fs::write(root.join(MANIFEST), data.to_string())?;
    invoke(root, &[CHECK, MANIFEST], true);
    invoke(root, &[SAVE, MANIFEST, FREEZE], true);
    invoke(root, &[RUN, MANIFEST, FREEZE], false);
    Ok(())
}

#[test]
fn rejects_duplicate_identity_labels_and_ambiguous_entries() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let data = sample(root)?;
    let mut repeated = data.clone();
    repeated["queries"][0]["relevant"][A]
        .as_array_mut()
        .unwrap()
        .push(json!({"path":"/beacon.htm", "grade":1}));
    let mut query = data.clone();
    query["queries"][1]["q"] = " brass shutter ".into();
    let mut duplicate = data.clone();
    fs::copy(root.join(A), root.join("copy.chm"))?;
    duplicate["books"]["copy.chm"] = data["books"][A].clone();
    for bad in [repeated, query, duplicate] {
        fs::write(root.join(MANIFEST), bad.to_string())?;
        invoke(root, &[CHECK, MANIFEST], false);
    }
    // 在 A 层产物 PMGL 的等长文件名中制造大小写冲突及字面 # 页面。
    let original =
        fs::read(chimera_testkit::fixtures_dir().join("chm-built/chmcmd/p3-search.chm"))?;
    for (renamed, target) in [
        ("/LOG.htm", "/Log.htm"),
        ("/log.htm", "/log.htm"),
        ("/a#b.htm", "/a#b.htm"),
        ("/sos.htm", "/sos.htm"),
    ] {
        let mut bytes = original.clone();
        let start = bytes.windows(8).position(|s| s == b"/sos.htm").unwrap();
        bytes[start..start + 8].copy_from_slice(renamed.as_bytes());
        if renamed == "/sos.htm" {
            // 保留目录中的目标页，改成无法读取的内容节。
            bytes[start + 8] = 2;
        }
        let mut bad = data.clone();
        bad["books"][A] = json!(BookId::from_content(&bytes));
        bad["queries"][0]["relevant"][A][0]["path"] = target.into();
        fs::write(root.join(A), bytes)?;
        let mut good = bad.clone();
        good["queries"][0]["relevant"][A][0]["path"] = "/beacon.htm".into();
        fs::write(root.join(MANIFEST), good.to_string())?;
        invoke(root, &[CHECK, MANIFEST], true);
        fs::write(root.join(MANIFEST), bad.to_string())?;
        invoke(root, &[CHECK, MANIFEST], false);
    }
    Ok(())
}

// 只替换 A 层 PMGL 中的等长路径。XSOS 只出现在 /log.htm 正文。
fn renamed_pages(root: &Path, log: &str, sos: &str) -> Result<Value> {
    let mut data = sample(root)?;
    let mut bytes =
        fs::read(chimera_testkit::fixtures_dir().join("chm-built/chmcmd/p3-search.chm"))?;
    for (old, new) in [("/log.htm", log), ("/sos.htm", sos)] {
        let start = bytes
            .windows(old.len())
            .position(|s| s == old.as_bytes())
            .unwrap();
        bytes[start..start + old.len()].copy_from_slice(new.as_bytes());
    }
    data["books"][A] = json!(BookId::from_content(&bytes));
    fs::write(root.join(A), bytes)?;
    data["queries"] = json!([{"q":"XSOS","relevant":{(A):[{"path":"/ΣA.htm","grade":2}]}}]);
    Ok(data)
}

// 另留一个合法的权威页，避免因缺少 grade 2 而误判为拒绝了重复标注。
fn invalid_labels() -> impl Iterator<Item = (Value, &'static str)> {
    [
        ("/ΣA.htm", 2, 1, "目标页重复"),
        ("/ςa.htm", 2, 1, "目标页重复"),
        ("/ΣA.htm", 3, 2, "等级错误"),
        ("/ςa.htm", 3, 2, "等级错误"),
        ("/beacon.htm", 3, 2, "等级错误"),
        ("/beacon.htm", 0, 2, "等级错误"),
    ]
    .into_iter()
    .flat_map(|(path, left, right, reason)| {
        let a = json!({"path":"/ςa.htm","grade":left});
        let b = json!({"path":path,"grade":right});
        let c = json!({"path":"/sos.htm","grade":2});
        [(json!([a, b, c]), reason), (json!([b, a, c]), reason)]
    })
}

#[test]
fn library_rejects_invalid_labels_in_either_order_without_scores() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let mut data = renamed_pages(root, "/ςa.htm", "/sos.htm")?;
    for (pages, _) in invalid_labels() {
        data["queries"][0]["relevant"][A] = pages;
        let raw = data.to_string();
        fs::write(root.join(MANIFEST), &raw)?;
        invoke(root, &[DEV, MANIFEST], false);
        invoke(root, &[CHECK, MANIFEST], false);
        invoke(root, &[SAVE, MANIFEST, FREEZE], false);
        assert!(!root.join(FREEZE).exists());
        let frozen = json!({"manifest_sha256":BookId::from_content(raw.as_bytes()),
                            "books":2,"queries":1,"pairs":1});
        fs::write(root.join(FREEZE), frozen.to_string())?;
        invoke(root, &[RUN, MANIFEST, FREEZE], false);
        fs::remove_file(root.join(FREEZE))?;
    }
    Ok(())
}

#[test]
fn single_book_rejects_invalid_labels_in_either_order_without_scores() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let data = renamed_pages(root, "/ςa.htm", "/sos.htm")?;
    let gold = root.join("gold");
    fs::create_dir(&gold)?;
    // 先评完另一本合法书，后一本失败时也不能留下前一本的分数。
    fs::rename(root.join(B), root.join("first.chm"))?;
    let first = json!({
        "schema_version":1,"book":"first.chm","book_sha256":data["books"][B],
        "queries":[{"id":"first-1","kind":"latin","q":"port",
                    "relevant":[{"path":"/index.htm","grade":2}]}]
    });
    fs::write(gold.join("first.chm.gold.json"), first.to_string())?;
    for (pages, reason) in invalid_labels() {
        let second = json!({
            "schema_version":1,"book":A,"book_sha256":data["books"][A],
            "queries":[{"id":"case-1","kind":"latin","q":"XSOS","relevant":pages}]
        });
        fs::write(gold.join(format!("{A}.gold.json")), second.to_string())?;
        let output = Command::new(env!("CARGO_BIN_EXE_chimera-search-eval"))
            .env("CHIMERA_CORPUS_C", root)
            .current_dir(root)
            .output()?;
        let stdout = String::from_utf8(output.stdout)?;
        let stderr = String::from_utf8(output.stderr)?;
        assert!(!output.status.success(), "{pages} {stdout}");
        assert!(
            stderr.contains(&format!("case-1 {reason}")),
            "{pages} {stderr}"
        );
        assert!(
            !stdout.contains('%') && !stderr.contains('%'),
            "{pages} {stdout} {stderr}"
        );
    }
    Ok(())
}

#[test]
fn ambiguous_sigma_is_rejected_before_scoring_in_either_order() -> Result<()> {
    for (log, sos) in [("/ςa.htm", "/σa.htm"), ("/σa.htm", "/ςa.htm")] {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let data = renamed_pages(root, log, sos)?;
        let raw = data.to_string().replace('Σ', r"\u03a3");
        fs::write(root.join(MANIFEST), &raw)?;
        invoke(root, &[DEV, MANIFEST], false);
        invoke(root, &[CHECK, MANIFEST], false);
        invoke(root, &[SAVE, MANIFEST, FREEZE], false);
        assert!(!root.join(FREEZE).exists());
        // 匹配的旧冻结记录也不能绕过目标页校验。
        let frozen = json!({"manifest_sha256":BookId::from_content(raw.as_bytes()),
                            "books":2,"queries":1,"pairs":1});
        fs::write(root.join(FREEZE), frozen.to_string())?;
        invoke(root, &[CHECK, MANIFEST, FREEZE], false);
        invoke(root, &[RUN, MANIFEST, FREEZE], false);
    }
    Ok(())
}

#[test]
fn exact_path_wins_and_unique_fold_resolves_to_the_actual_page() -> Result<()> {
    for (log, sos, target, score) in [
        ("/ςa.htm", "/sos.htm", "/ΣA.htm", "1/1"),
        ("/σa.htm", "/ςa.htm", "/σa.htm", "1/1"),
        ("/σa.htm", "/ςa.htm", "/ςa.htm", "0/1"),
        ("/log.htm", "/LOG.htm", "/log.htm", "1/1"),
        ("/log.htm", "/LOG.htm", "/LOG.htm", "0/1"),
    ] {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let mut data = renamed_pages(root, log, sos)?;
        data["queries"][0]["relevant"][A][0]["path"] = target.into();
        fs::write(root.join(MANIFEST), data.to_string())?;
        invoke(root, &[CHECK, MANIFEST], true);
        invoke(root, &[SAVE, MANIFEST, FREEZE], true);
        for output in [
            invoke(root, &[DEV, MANIFEST], true),
            invoke(root, &[RUN, MANIFEST, FREEZE], true),
        ] {
            assert!(
                output.contains(&format!("查询与目标书配对 Top-3 {score}")),
                "{output}"
            );
        }
    }
    Ok(())
}

#[test]
fn single_book_grades_use_the_same_path_identity() -> Result<()> {
    for (log, sos, target, score) in [
        ("/ςa.htm", "/σa.htm", "/ΣA.htm", None),
        ("/ςa.htm", "/sos.htm", "/ΣA.htm", Some("100.00%")),
        ("/log.htm", "/LOG.htm", "/LOG.htm", Some("0.00%")),
        ("/log.htm", "/LOG.htm", "/log.htm", Some("100.00%")),
        ("/log.htm", "/sos.htm", "/absent.htm", Some("0.00%")),
    ] {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let data = renamed_pages(root, log, sos)?;
        let gold = json!({
            "schema_version":1,"book":A,"book_sha256":data["books"][A],
            "queries":[{"id":"case-1","kind":"latin","q":"XSOS",
                        "relevant":[{"path":target,"grade":2}]}]
        });
        fs::write(root.join(format!("{A}.gold.json")), gold.to_string())?;
        let output = Command::new(env!("CARGO_BIN_EXE_chimera-search-eval"))
            .env("CHIMERA_CORPUS_C", root)
            .current_dir(root)
            .args(["--gold-dir", "."])
            .output()?;
        assert_eq!(output.status.success(), score.is_some());
        if let Some(score) = score {
            let stdout = String::from_utf8(output.stdout)?;
            assert!(stdout.contains(&format!("非question 1 {score} {score} {score} {score}")));
            assert_eq!(stdout.contains("case-1 latin"), score == "0.00%");
        } else {
            assert!(!String::from_utf8(output.stderr)?.contains(target));
        }
    }
    Ok(())
}
