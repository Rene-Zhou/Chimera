//! 子进程运行 CLI 的实际搜索入口，父进程在目录读取前尝试清理、发布。
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use chimera_locator::BookId;

use super::*;

const PAUSE_DIR: &str = "CHIMERA_TEST_MISS_DIR";
const REWRITE_DIR: &str = "CHIMERA_TEST_REWRITE_DIR";

fn isolated_test(tmp: &Path, mode: &str) -> Command {
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.args(["--exact", std::thread::current().name().unwrap()])
        .env(mode, tmp)
        .env("CHIMERA_CACHE_DIR", tmp.join("cache"))
        .env("CHIMERA_STATE_DIR", tmp.join("state"))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd
}

fn wait_for(path: &Path) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !path.exists() {
        assert!(Instant::now() < deadline, "等待同步点超时 {path:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

pub(super) fn pause_after_miss() {
    if let Some(dir) = std::env::var_os(REWRITE_DIR)
        && Path::new(&dir).join("before-copy").exists()
    {
        let mut changed = editable_sample();
        let start = changed.len() - 13;
        changed[start..].copy_from_slice(b"steel shutter");
        fs::write(Path::new(&dir).join("book.chm"), changed).unwrap();
    }
    if let Some(dir) = std::env::var_os(PAUSE_DIR) {
        fs::write(Path::new(&dir).join("miss"), []).unwrap();
        wait_for(&Path::new(&dir).join("resume"));
    }
}

#[test]
fn cli_miss_protects_cleanup_and_reuses_concurrent_publication() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/chm-built/chmcmd/basic-utf8.chm");
    let expected: Value = serde_json::from_str(include_str!(
        "../../../../fixtures/chm-src/basic-utf8/expected.json"
    ))
    .unwrap();
    let query = expected["search"][0]["q"].as_str().unwrap();
    if std::env::var_os(PAUSE_DIR).is_some() {
        let report = search(SearchArgs {
            book: source.to_str().unwrap().into(),
            query: query.into(),
            scope: None,
            exact: true,
            limit: 1,
        })
        .unwrap();
        assert_eq!(report.data["hits"][0]["path"], "/winner.htm");
        return;
    }

    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("cache");
    let id = BookId::from_content(&fs::read(&source).unwrap());
    let dir = root.join("indexes").join(id.as_str());
    let other = BookId::from_content(b"other");
    let other_dir = root.join("indexes").join(other.as_str());
    BookIndex::create(&other_dir, other.clone(), [], 0, &|_, _| {}).unwrap();
    let child = isolated_test(tmp.path(), PAUSE_DIR).spawn().unwrap();
    wait_for(&tmp.path().join("miss"));
    let cleanup = BookIndex::remove_cached(&root, &id);
    BookIndex::remove_cached(&root, &other).unwrap();
    assert!(!other_dir.join("CURRENT").exists());
    let winner = PageInput {
        path: "/winner.htm".into(),
        text: query.into(),
        ..Default::default()
    };
    BookIndex::create(&dir, id.clone(), [Ok(winner)], 1, &|_, _| {}).unwrap();
    let current = fs::read(dir.join("CURRENT")).unwrap();
    fs::write(tmp.path().join("resume"), []).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(cleanup.is_err(), "未命中后清理提前完成");
    assert!(output.status.success(), "{output:?}");
    assert_eq!(fs::read(dir.join("CURRENT")).unwrap(), current);
    BookIndex::remove_cached(&root, &id).unwrap();
    assert!(BookIndex::open(&dir).unwrap().is_none());
}

pub(super) fn after_page(done: usize, total: usize) {
    if let Some(dir) = std::env::var_os(REWRITE_DIR) {
        let dir = Path::new(&dir);
        let source = dir.join("book.chm");
        let restore = dir.join("restore").exists();
        if done == 1 && (restore || dir.join("rewrite").exists() || dir.join("replace").exists()) {
            use std::io::{Seek, SeekFrom};
            let before = fs::metadata(&source).unwrap();
            let mut file = fs::File::options().write(true).open(&source).unwrap();
            file.seek(SeekFrom::End(-13)).unwrap();
            file.write_all(b"steel shutter").unwrap();
            file.set_modified(before.modified().unwrap()).unwrap();
            drop(file);
            let after = fs::metadata(&source).unwrap();
            assert_eq!(before.len(), after.len());
            assert_eq!(before.modified().unwrap(), after.modified().unwrap());
            if dir.join("replace").exists() {
                // 原路径恢复为 A，仍在解析的句柄已是 B。按路径重开会错误放行。
                fs::rename(&source, dir.join("changed.chm")).unwrap();
                fs::write(&source, editable_sample()).unwrap();
            }
        }
        if done == total && restore {
            assert!(done > 1);
            assert!(fs::read(&source).unwrap().ends_with(b"steel shutter"));
            fs::write(&source, editable_sample()).unwrap();
        }
        if done == total && dir.join("truncate").exists() {
            fs::File::create(&source).unwrap();
        }
        if done == total && dir.join("append").exists() {
            fs::File::options()
                .append(true)
                .open(&source)
                .unwrap()
                .write_all(b"!")
                .unwrap();
        }
    }
}

#[test]
fn restored_source_cannot_mix_versions_in_the_published_index() {
    let Some(tmp) = std::env::var_os(REWRITE_DIR) else {
        let tmp = tempfile::tempdir().unwrap();
        let output = isolated_test(tmp.path(), REWRITE_DIR).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        assert!(tmp.path().join("verified").exists());
        return;
    };
    let tmp = Path::new(&tmp);
    let source = tmp.join("book.chm");
    let original = editable_sample();
    fs::write(&source, &original).unwrap();
    let id = BookId::from_content(&original);
    let expected: Value = serde_json::from_str(include_str!(
        "../../../../fixtures/chm-src/basic-utf8/expected.json"
    ))
    .unwrap();
    let query = |term: &str| {
        search(SearchArgs {
            book: source.to_str().unwrap().into(),
            query: term.into(),
            scope: Some("/Signal Station/Beacon".into()),
            exact: true,
            limit: 1,
        })
        .unwrap()
        .data
    };
    // 首次读取和最终校验都看到 A，处理 beacon 页期间原句柄指向 B。
    fs::write(tmp.join("restore"), []).unwrap();
    let result = query(expected["search"][0]["q"].as_str().unwrap());
    assert_eq!(fs::read(&source).unwrap(), original);
    assert_eq!(result["book"], id.as_str());
    assert_eq!(
        result["hits"][0]["path"],
        expected["search"][0]["expect_paths"][0]
    );
    assert_eq!(
        result["hits"][0]["section_path"],
        json!(["Signal Station", "Beacon"])
    );
    assert_eq!(query("steel shutter")["total_pages"], 0);
    fs::write(tmp.join("verified"), []).unwrap();
}

// 只在临时副本中将 beacon 页移至第 0 节末尾，使其在首个页面处理完后仍未读取。
// 原始合成书的目录项为第 1 节、两字节偏移、两字节长度。
fn editable_sample() -> Vec<u8> {
    let mut bytes = include_bytes!("../../../../fixtures/chm-built/chmcmd/basic-utf8.chm").to_vec();
    let base = u64::from_le_bytes(bytes[0x58..0x60].try_into().unwrap()) as usize;
    let offset = bytes.len() - base;
    let path = b"/beacon.htm";
    let pos = bytes.windows(path.len()).position(|s| s == path).unwrap() + path.len();
    assert_eq!(&bytes[pos..pos + 5], &[1, 0x97, 0x18, 0x81, 0x29]);
    assert!((128..16384).contains(&offset));
    bytes[pos..pos + 3].copy_from_slice(&[0, 0x80 | (offset >> 7) as u8, (offset & 127) as u8]);
    bytes.resize(bytes.len() + 169 - 13, b' ');
    bytes.extend_from_slice(b"brass shutter");
    let size = bytes.len() as u64;
    bytes[0x68..0x70].copy_from_slice(&size.to_le_bytes());
    bytes
}

#[test]
fn cli_never_publishes_changed_pages_under_the_original_id() {
    let Some(tmp) = std::env::var_os(REWRITE_DIR) else {
        let tmp = tempfile::tempdir().unwrap();
        let output = isolated_test(tmp.path(), REWRITE_DIR).output().unwrap();
        assert!(output.status.success(), "{output:?}");
        assert!(tmp.path().join("verified").exists());
        return;
    };
    let tmp = Path::new(&tmp);
    let path = tmp.join("book.chm");
    let original = editable_sample();
    fs::write(&path, &original).unwrap();
    let id = BookId::from_content(&original);
    let state = tmp.join("state");
    fs::create_dir(&state).unwrap();
    chimera_store::Store::open(&state.join("store.sqlite"))
        .unwrap()
        .upsert_book(&chimera_store::Book {
            id: id.clone(),
            path: path.clone(),
            title: "Original sample".into(),
            size: original.len() as u64,
            mtime: 1,
            added_at: 1,
            last_opened_at: None,
        })
        .unwrap();
    let root = tmp.join("cache");
    let dir = root.join("indexes").join(id.as_str());
    let current = dir.join("CURRENT");
    let query = |selector: &str, term: &str| {
        search(SearchArgs {
            book: selector.into(),
            query: term.into(),
            scope: None,
            exact: true,
            limit: 1,
        })
    };
    for (selector, fault, stale) in [
        (id.as_str(), "before-copy", true),
        (path.to_str().unwrap(), "rewrite", false),
        (id.as_str(), "rewrite", false),
        (id.as_str(), "rewrite", true),
        (path.to_str().unwrap(), "truncate", true),
        (path.to_str().unwrap(), "append", false),
        #[cfg(unix)]
        (id.as_str(), "replace", false),
    ] {
        if stale {
            BookIndex::create(&dir, id.clone(), [], 0, &|_, _| {}).unwrap();
            let mut pointer: Value = serde_json::from_slice(&fs::read(&current).unwrap()).unwrap();
            pointer["version"] = 0.into();
            let marker = dir
                .join(pointer["generation"].as_str().unwrap())
                .join("COMPLETE");
            let bytes = serde_json::to_vec(&pointer).unwrap();
            fs::write(marker, &bytes).unwrap();
            fs::write(&current, bytes).unwrap();
        }
        let before = fs::read(&current).ok();
        fs::write(tmp.join(fault), []).unwrap();
        let result = query(selector, "steel shutter");
        fs::remove_file(tmp.join(fault)).unwrap();
        if let Ok(report) = &result {
            panic!("源变化后仍返回搜索结果 {}", report.data["total_pages"]);
        }
        let err = result.err().unwrap();
        assert_eq!(err.code(), 5);
        assert!(err.to_string().contains("source"), "{err}");
        if fault == "before-copy" {
            assert!(err.to_string().contains("copying"), "{err}");
        }
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1, "临时副本未释放");
        assert_eq!(fs::read(&current).ok(), before);
        for entry in fs::read_dir(root.join("indexes")).unwrap() {
            assert_eq!(entry.unwrap().file_name(), id.as_str());
        }
        assert_eq!(
            fs::read_dir(&dir).unwrap().count(),
            if stale { 4 } else { 2 },
            "中止后只能留下 LOCK、USERS 和原有的 CURRENT、代目录"
        );
        for lock in ["LOCK", "USERS"] {
            fs::File::options()
                .read(true)
                .write(true)
                .open(dir.join(lock))
                .unwrap()
                .try_lock()
                .unwrap();
        }
        fs::write(&path, &original).unwrap();
        let restored = query("Original sample", "brass shutter").unwrap();
        assert_eq!(restored.data["hits"][0]["path"], "/beacon.htm");
        assert_eq!(
            query("Original sample", "steel shutter").unwrap().data["total_pages"],
            0
        );
        BookIndex::remove_cached(&root, &id).unwrap();
    }
    fs::write(tmp.join("verified"), []).unwrap();
}
