use std::path::{Path, PathBuf};
use std::process::Command;

use chimera_testkit::fixtures_dir;
use serde_json::Value;

fn run(corpus: &str, strict: bool) -> (Value, String) {
    let temp = tempfile::tempdir().unwrap();
    let json = temp.path().join("report.json");
    let md = temp.path().join("report.md");
    let mut command = Command::new(env!("CARGO_BIN_EXE_chimera-linkcheck"));
    command
        .args(["--corpus", corpus, "--json"])
        .arg(&json)
        .arg("--md")
        .arg(&md);
    if strict {
        command.arg("--strict-a");
    }
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report = serde_json::from_slice(&std::fs::read(json).unwrap()).unwrap();
    let markdown = std::fs::read_to_string(md).unwrap();
    (report, markdown)
}

fn corpus_root(tier: &str) -> PathBuf {
    std::env::var_os(format!("CHIMERA_CORPUS_{}", tier.to_ascii_uppercase())).map_or_else(
        || fixtures_dir().join(format!("corpus-{tier}")),
        PathBuf::from,
    )
}

#[test]
fn strict_a_exercises_committed_fixtures() {
    let (report, _) = run("a", true);
    let books = report["books"].as_array().unwrap();
    assert!(books.len() >= 9);
    assert!(books.iter().all(|book| book["opened"] == true));

    let sample = |name: &str| {
        books
            .iter()
            .find(|book| book["book"].as_str().is_some_and(|id| id.ends_with(name)))
            .unwrap()
    };
    assert_eq!(sample("path-tolerance.chm")["links"]["case_folded"], 2);
    assert_eq!(sample("cross-book-a.chm")["cross_book"]["book_found"], 2);
    assert_eq!(sample("cross-book-a.chm")["cross_book"]["page_found"], 2);
    assert!(sample("no-hhc.chm")["toc"]["resolved"].as_u64().unwrap() > 0);
    assert_eq!(sample("activex.chm")["links"]["failed"], 0);
    assert_eq!(sample("activex.chm")["links"]["resolved"], 2);
    assert_eq!(report["gates"]["a"], "passed");
    assert_eq!(
        sample("anchors.chm")["anchors"]["resolved"],
        sample("anchors.chm")["anchors"]["total"]
    );
    assert_eq!(sample("anchors.chm")["anchors"]["failed"], 0);
}

#[test]
fn public_corpus_runs_when_available() {
    if !corpus_root("b").is_dir() {
        return;
    }
    let (report, _) = run("b", false);
    let books = report["books"].as_array().unwrap();
    if report["gates"]["b"] == "skipped" {
        assert!(books.is_empty());
    } else {
        assert!(!books.is_empty());
        assert!(books.iter().all(|book| book["opened"] == true));
    }
}

#[test]
fn private_corpus_runs_when_available() {
    if !corpus_root("c").is_dir() {
        return;
    }
    let (report, markdown) = run("c", false);
    let books = report["books"].as_array().unwrap();
    assert!(books.is_empty());
    if report["gates"]["c"] == "skipped" {
        assert!(markdown.contains("SKIPPED"));
    } else {
        assert!(report["totals"]["c"]["books"].as_u64().unwrap() > 0);
    }
    assert!(!markdown.contains("### C"));
}

#[test]
fn private_explicit_input_redacts_bad_link_and_book_name() {
    let temp = tempfile::tempdir().unwrap();
    let private = temp.path().join("private");
    let nested = private.join("private-sentinel-dir");
    std::fs::create_dir_all(&nested).unwrap();
    let book = nested.join("private-sentinel.CHM");
    std::fs::copy(fixtures_dir().join("chm-built/chmcmd/activex.chm"), &book).unwrap();
    let json = temp.path().join("report.json");
    let md = temp.path().join("report.md");
    let output = Command::new(env!("CARGO_BIN_EXE_chimera-linkcheck"))
        .env("CHIMERA_CORPUS_C", &private)
        .arg(&book)
        .arg(Path::new(&private))
        .arg("--json")
        .arg(&json)
        .arg("--md")
        .arg(&md)
        .output()
        .unwrap();
    assert!(output.status.success());
    for report in [json, md] {
        let report = std::fs::read_to_string(report).unwrap();
        assert!(!report.contains("C1"));
        for private_value in ["private-sentinel", "reading-room.hlp", "/index.htm"] {
            assert!(!report.contains(private_value));
        }
    }
}

#[test]
fn missing_and_empty_corpora_are_skipped() {
    let temp = tempfile::tempdir().unwrap();
    let json = temp.path().join("report.json");
    let md = temp.path().join("report.md");
    let output = Command::new(env!("CARGO_BIN_EXE_chimera-linkcheck"))
        .env("CHIMERA_CORPUS_B", temp.path().join("missing"))
        .env("CHIMERA_CORPUS_C", temp.path())
        .args(["--corpus", "all", "--strict-a", "--json"])
        .arg(&json)
        .arg("--md")
        .arg(&md)
        .output()
        .unwrap();
    assert!(output.status.success());
    let report: Value = serde_json::from_slice(&std::fs::read(json).unwrap()).unwrap();
    assert_eq!(report["gates"]["b"], "skipped");
    assert_eq!(report["gates"]["c"], "skipped");
    assert!(std::fs::read_to_string(md).unwrap().contains("SKIPPED"));
}
