use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use base64::Engine as _;
use chimera_locator::{BookId, Locator};
use chimera_store::{Book, Store};
use serde_json::{Value, json};
use tempfile::{TempDir, tempdir};

struct Cli {
    tmp: TempDir,
}

impl Cli {
    fn new() -> Self {
        Self {
            tmp: tempdir().unwrap(),
        }
    }

    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_chimera"));
        command
            .env("CHIMERA_STATE_DIR", self.tmp.path().join("state"))
            .env("CHIMERA_CACHE_DIR", self.tmp.path().join("cache"));
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command().args(args).output().unwrap()
    }

    fn success(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert!(out.status.success(), "{:?}", out);
        String::from_utf8(out.stdout).unwrap()
    }

    fn json(&self, args: &[&str]) -> Value {
        let mut with_json = args.to_vec();
        with_json.push("--json");
        let value = serde_json::from_str(&self.success(&with_json)).unwrap();
        validate(args[0], &value);
        value
    }
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/chm-built/chmcmd")
        .join(format!("{name}.chm"))
}

fn validate(command: &str, value: &Value) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let load =
        |path: PathBuf| serde_json::from_slice::<Value>(&std::fs::read(path).unwrap()).unwrap();
    let schema = load(dir.join("schema").join(format!("{command}.schema.json")));
    let locator = load(dir.join("../chimera-locator/schema/locator.schema.json"));
    let locator_id = locator["$id"].as_str().unwrap().to_owned();
    let registry = jsonschema::Registry::new()
        .add(locator_id, locator)
        .unwrap()
        .prepare()
        .unwrap();
    let validator = jsonschema::options()
        .with_registry(&registry)
        .build(&schema)
        .unwrap();
    validator.validate(value).unwrap();
}

#[test]
fn info_toc_and_tolerant_resolution() {
    let cli = Cli::new();
    let basic = fixture("basic-utf8");
    let basic = basic.to_str().unwrap();
    let expected: Value = serde_json::from_str(include_str!(
        "../../../fixtures/chm-src/basic-utf8/expected.json"
    ))
    .unwrap();
    let info = cli.json(&["info", basic]);
    assert_eq!(info["title"], expected["system"]["title"]);
    assert_eq!(info["default_topic"], expected["system"]["default_topic"]);
    assert!(info["keyword_count"].as_u64().unwrap() > 0);
    assert!(cli.success(&["info", basic]).contains("Signal Station"));

    let toc = cli.json(&["toc", basic]);
    assert_eq!(toc["nodes"][1]["id"], 1);
    assert_eq!(toc["nodes"][1]["parent_id"], 0);
    assert_eq!(
        toc["nodes"][1]["path"],
        expected["toc"][0]["children"][0]["local"]
    );
    assert!(cli.success(&["toc", basic]).contains("Beacon"));

    let tolerant = fixture("path-tolerance");
    let tolerant = tolerant.to_str().unwrap();
    let href = "./GUIDE\\mixed%20case.HTM#sec";
    let resolved = cli.json(&["resolve", tolerant, href]);
    assert_eq!(resolved["path"], "/Guide/Mixed Case.htm");
    assert_eq!(resolved["fragment"], "sec");
    assert!(
        cli.success(&["resolve", tolerant, href])
            .contains("/Guide/Mixed Case.htm#sec")
    );
    assert_eq!(
        cli.json(&["resolve", basic, "ms-its:elsewhere.chm::/topic.htm"])["kind"],
        "other-book"
    );

    let anchors = fixture("anchors");
    let toc = cli.json(&["toc", anchors.to_str().unwrap()]);
    assert_eq!(toc["nodes"][1]["fragment"], "after-image");
}

#[test]
fn search_rebuilds_stale_cache_and_respects_scope() {
    let cli = Cli::new();
    let path = fixture("basic-utf8");
    let book = path.to_str().unwrap();
    let expected: Value = serde_json::from_str(include_str!(
        "../../../fixtures/chm-src/basic-utf8/expected.json"
    ))
    .unwrap();
    let query = expected["search"][0]["q"].as_str().unwrap();
    let arguments = [
        "search", book, query, "--scope", "1", "--exact", "--limit", "1", "--json",
    ];
    let out = cli.run(&arguments);
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("Building index"));
    let hits: Value = serde_json::from_slice(&out.stdout).unwrap();
    validate("search", &hits);
    assert_eq!(hits["total_pages"], 1);
    assert_eq!(
        hits["hits"][0]["path"],
        expected["search"][0]["expect_paths"][0]
    );
    assert_eq!(
        hits["hits"][0]["section_path"],
        json!(["Signal Station", "Beacon"])
    );

    let out = cli.run(&arguments);
    assert!(out.status.success());
    assert!(out.stderr.is_empty());
    assert!(
        cli.success(&["search", book, query, "--scope", "/Signal Station/Beacon"])
            .contains("Beacon")
    );
    assert_eq!(
        cli.json(&["search", book, query, "--scope", "2"])["total_pages"],
        0
    );
    assert_eq!(
        cli.json(&["search", book, query, "--limit", "0"])["hits"],
        json!([])
    );

    let current = cli
        .tmp
        .path()
        .join("cache/indexes")
        .join(hits["book"].as_str().unwrap())
        .join("CURRENT");
    let mut pointer: Value = serde_json::from_slice(&std::fs::read(&current).unwrap()).unwrap();
    pointer["version"] = json!(0);
    std::fs::write(current, serde_json::to_vec(&pointer).unwrap()).unwrap();
    let out = cli.run(&arguments);
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("Building index"));
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stdout).unwrap()["total_pages"],
        1
    );
}

#[test]
fn read_paginates_and_cite_round_trips() {
    let cli = Cli::new();
    let path = fixture("basic-utf8");
    let book = path.to_str().unwrap();
    assert!(
        cli.success(&["read", book, "/beacon.htm"])
            .contains("Beacon")
    );
    let page = cli.json(&["read", book, "/BEACON.HTM#sample"]);
    assert_eq!(page["locator"]["fragment"], "sample");
    assert_eq!(page["title"], "Beacon");
    assert_eq!(page["section_path"], json!(["Signal Station", "Beacon"]));
    let text = page["text"].as_str().unwrap();
    assert!(text.contains("brass shutter"));
    let chunk = cli.json(&["read", book, "/beacon.htm", "--max-chars", "6"]);
    assert_eq!(chunk["text"], "Beacon");
    assert_eq!(chunk["next_offset"], 6);
    let rest = cli.json(&["read", book, "/beacon.htm", "--offset", "6"]);
    assert_eq!(format!("Beacon{}", rest["text"].as_str().unwrap()), text);
    assert!(rest["next_offset"].is_null());

    let cited = cli.json(&["cite", book, "/beacon.htm", "--quote", "brass shutter"]);
    let locator: Locator = serde_json::from_value(cited["locator"].clone()).unwrap();
    locator.validate().unwrap();
    let quote = locator.quote.as_ref().unwrap();
    assert_eq!(quote.exact, "brass shutter");
    assert!(quote.prefix.ends_with("A "));
    assert!(quote.suffix.starts_with(" controls"));
    let link = cited["deep_link"].as_str().unwrap();
    assert_eq!(Locator::from_deep_link(link).unwrap(), locator);
    let encoded = link
        .strip_prefix(chimera_locator::DEEP_LINK_PREFIX)
        .unwrap();
    let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(encoded)
        .unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&payload).unwrap(),
        cited["locator"]
    );
    assert!(
        cli.success(&["cite", book, "/beacon.htm", "--quote", "brass shutter"])
            .contains(link)
    );
    let range = format!("{}:{}", cited["start"], cited["end"]);
    assert_eq!(
        cli.json(&["cite", book, "/beacon.htm", "--range", &range]),
        cited
    );
    assert_eq!(
        cli.json(&["read", book, "--locator", link, "--max-chars", "13"])["text"],
        quote.exact
    );

    let unicode = fixture("enc-gbk");
    let unicode = unicode.to_str().unwrap();
    let wide = cli.json(&["read", unicode, "/index.htm"]);
    let wide = wide["text"].as_str().unwrap();
    let slice: String = wide.chars().skip(1).take(4).collect();
    assert_ne!(slice.len(), slice.chars().count());
    assert_eq!(
        cli.json(&[
            "read",
            unicode,
            "/index.htm",
            "--offset",
            "1",
            "--max-chars",
            "4"
        ])["text"],
        slice
    );
    let citation = cli.json(&["cite", unicode, "/index.htm", "--range", "1:5"]);
    assert_eq!(citation["locator"]["quote"]["exact"], slice);
}

#[test]
fn library_is_read_only_and_selects_by_title_or_id() {
    let cli = Cli::new();
    let state = cli.tmp.path().join("state");
    assert_eq!(cli.json(&["library"])["books"], json!([]));
    assert!(!state.exists());

    std::fs::create_dir(&state).unwrap();
    let db = state.join("store.sqlite");
    let store = Store::open(&db).unwrap();
    let path = fixture("basic-utf8").canonicalize().unwrap();
    let book = Book {
        id: BookId::from_content(&std::fs::read(&path).unwrap()),
        size: path.metadata().unwrap().len(),
        path,
        title: "Sample reference".into(),
        mtime: 0,
        added_at: 0,
        last_opened_at: None,
    };
    store.upsert_book(&book).unwrap();
    drop(store);
    let before = std::fs::read(&db).unwrap();
    assert_eq!(cli.json(&["library"])["books"][0]["book"], book.id.as_str());
    assert!(cli.success(&["library"]).contains(&book.title));
    for selector in [&book.title, book.id.as_str()] {
        assert_eq!(cli.json(&["info", selector])["book"], book.id.as_str());
    }
    let locator = Locator::page(book.id.clone(), "/beacon.htm");
    assert_eq!(
        cli.json(&[
            "read",
            "--locator",
            &serde_json::to_string(&locator).unwrap()
        ])["title"],
        "Beacon"
    );
    assert_eq!(std::fs::read(&db).unwrap(), before);
}

#[test]
fn help_advertises_exit_codes_and_mcp_metadata_is_json() {
    let cli = Cli::new();
    let help = cli.success(&["--help"]);
    assert!(help.contains("Exit codes:"));
    assert!(help.contains("5 index error"));
    let metadata = cli.json(&["mcp"]);
    assert_eq!(metadata["transport"], "stdio");
    assert!(
        metadata["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool == "cite")
    );
}

#[test]
fn exit_codes_distinguish_usage_open_missing_and_index_errors() {
    let cli = Cli::new();
    let path = fixture("basic-utf8");
    let book = path.to_str().unwrap();
    let broken_cache = cli.tmp.path().join("cache");
    std::fs::write(broken_cache, b"file instead of directory").unwrap();
    for (args, expected) in [
        (vec!["info"], 2),
        (vec!["info", "no-such-file.chm"], 3),
        (vec!["info", "Unknown title"], 4),
        (vec!["read", book, "/missing.htm"], 4),
        (vec!["read", book, "/beacon.htm", "--max-chars", "0"], 2),
        (vec!["read", book, "/beacon.htm", "--offset", "10000"], 2),
        (
            vec!["cite", book, "/beacon.htm", "--quote", "not in book"],
            4,
        ),
        (vec!["search", book, "brass"], 5),
    ] {
        let out = cli.run(&args);
        assert_eq!(out.status.code(), Some(expected), "{args:?}: {out:?}");
        assert!(out.stdout.is_empty());
        assert!(!out.stderr.is_empty());
    }
}
