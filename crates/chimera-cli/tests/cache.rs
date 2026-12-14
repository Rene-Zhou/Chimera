//! 通过独立 CLI 进程与索引清理入口验证同一缓存根。
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::symlink;
use std::process::Command;

use chimera_index::BookIndex;
use chimera_locator::BookId;
use serde_json::Value;

#[test]
fn cli_and_cleanup_share_the_resolved_root_and_preserve_source() {
    let tmp = tempfile::tempdir().unwrap();
    let cache = tmp.path().join("cache");
    let real = tmp.path().join("real");
    fs::create_dir(&real).unwrap();
    symlink(&real, &cache).unwrap();
    let bytes = include_bytes!("../../../fixtures/chm-built/chmcmd/basic-utf8.chm");
    let expected: Value = serde_json::from_str(include_str!(
        "../../../fixtures/chm-src/basic-utf8/expected.json"
    ))
    .unwrap();
    let query = &expected["search"][0];
    let id = BookId::from_content(bytes);
    let dir = real.join("indexes").join(id.as_str());
    fs::create_dir_all(&dir).unwrap();
    let source = dir.join("source.chm");
    fs::write(&source, bytes).unwrap();
    let run = || {
        let output = Command::new(env!("CARGO_BIN_EXE_chimera"))
            .env("CHIMERA_STATE_DIR", tmp.path().join("state"))
            .env("CHIMERA_CACHE_DIR", &cache)
            .arg("search")
            .arg(&source)
            .args([query["q"].as_str().unwrap(), "--json"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let result: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(result["hits"][0]["path"], query["expect_paths"][0]);
        assert_eq!(result["book"], id.as_str());
    };
    run();
    let pointer = fs::read(dir.join("CURRENT")).unwrap();
    run();
    assert_eq!(fs::read(dir.join("CURRENT")).unwrap(), pointer);
    BookIndex::remove_cached(&cache, &id).unwrap();
    assert!(!dir.join("CURRENT").exists());
    assert_eq!(fs::read(source).unwrap(), bytes);
}
