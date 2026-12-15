use super::*;
use crate::open_requests::{OpenRequest, OpenRequests};
use std::os::unix::fs::symlink;
use tempfile::TempDir;
use url::Url;

const A: &[u8] = include_bytes!("../../fixtures/chm-built/chmcmd/basic-utf8.chm");
const B: &[u8] = include_bytes!("../../fixtures/chm-built/chmcmd/anchors.chm");

fn sandbox() -> TempDir {
    let home = tempfile::tempdir().unwrap();
    for name in ["tmp/picker", "Documents/Inbox", "Library"] {
        fs::create_dir_all(home.path().join(name)).unwrap();
    }
    home
}

fn receive(home: &TempDir, file: &Path) -> ApiResult<PathBuf> {
    import_copy(home.path(), &home.path().join("Library"), file)
}

#[test]
fn picker_and_inbox_deduplicate_without_overwriting_same_name() {
    let home = sandbox();
    let picker = home.path().join("tmp/picker/规则 #1.CHM");
    let inbox = home.path().join("Documents/Inbox/second.chm");
    fs::write(&picker, A).unwrap();
    fs::write(&inbox, A).unwrap();
    let first = receive(&home, &picker).unwrap();
    assert_eq!(receive(&home, &inbox).unwrap(), first);
    assert_eq!(first.file_name(), picker.file_name());
    assert_eq!(fs::read(&picker).unwrap(), A);
    assert_eq!(fs::read(&inbox).unwrap(), A);
    fs::write(&picker, B).unwrap();
    let second = receive(&home, &picker).unwrap();
    assert_ne!(first, second);
    assert_eq!(fs::read(first).unwrap(), A);
    assert_eq!(fs::read(second).unwrap(), B);
}

#[test]
fn duplicate_events_and_errors_use_the_existing_request_queue() {
    let home = sandbox();
    let picker = home.path().join("tmp/文件 %23.CHM");
    fs::write(&picker, A).unwrap();
    let url = Url::from_file_path(&picker).unwrap();
    let queue = OpenRequests::default();
    for _ in 0..2 {
        queue.ios_url(url.as_str(), |path| receive(&home, &path));
    }
    for bad in [
        "file://remote/book.chm",
        "file:///book.chm?a",
        "file:///book.chm#x",
        "file:///a.zip",
    ] {
        queue.ios_url(bad, |_| panic!("不应导入无效 URL"));
    }
    queue.ios_url(url.as_str(), |_| Err(ApiError::Io));
    assert!(matches!(queue.drain().as_slice(), [
        OpenRequest::File { path },
        OpenRequest::Rejected { error: ApiError::InvalidInput },
        OpenRequest::Rejected { error: ApiError::Io }
    ] if *path == receive(&home, &picker).unwrap()));
}

#[test]
fn rejects_ungranted_files_directories_links_and_oversize_input() {
    let home = sandbox();
    let root = home.path();
    fs::write(root.join("other.chm"), A).unwrap();
    fs::write(root.join("tmp/test.txt"), A).unwrap();
    fs::create_dir(root.join("tmp/dir.chm")).unwrap();
    symlink(root.join("other.chm"), root.join("tmp/link.chm")).unwrap();
    symlink(root, root.join("tmp/escape")).unwrap();
    File::create(root.join("tmp/huge.chm"))
        .unwrap()
        .set_len(MAX_IMPORT + 1)
        .unwrap();
    for file in [
        "other.chm",
        "tmp/test.txt",
        "tmp/dir.chm",
        "tmp/link.chm",
        "tmp/escape/other.chm",
        "tmp/../other.chm",
        "tmp/huge.chm",
    ] {
        assert!(receive(&home, &root.join(file)).is_err(), "{file}");
    }
    assert!(!root.join("Library/imports").exists());
}

#[test]
fn failed_validation_leaves_no_staging_and_existing_files_are_verified() {
    let home = sandbox();
    let picker = home.path().join("tmp/book.chm");
    fs::write(&picker, b"not a CHM").unwrap();
    assert!(receive(&home, &picker).is_err());
    let imports = home.path().join("Library/imports");
    assert_eq!(fs::read_dir(&imports).unwrap().count(), 0);
    fs::write(&picker, A).unwrap();
    let first = receive(&home, &picker).unwrap();
    fs::write(&first, B).unwrap();
    assert!(receive(&home, &picker).is_err());
    assert_eq!(fs::read(&first).unwrap(), B);
    assert_eq!(fs::read_dir(imports).unwrap().count(), 1);
}

#[test]
fn concurrent_imports_publish_one_complete_copy() {
    let home = sandbox();
    let path = home.path().join("tmp/sample.chm");
    fs::write(&path, A).unwrap();
    std::thread::scope(|scope| {
        let tasks: Vec<_> = (0..4)
            .map(|_| scope.spawn(|| receive(&home, &path).unwrap()))
            .collect();
        let paths: Vec<_> = tasks.into_iter().map(|task| task.join().unwrap()).collect();
        assert!(paths.iter().all(|path| path == &paths[0]));
        assert_eq!(fs::read(&paths[0]).unwrap(), A);
    });
    assert_eq!(
        fs::read_dir(home.path().join("Library/imports"))
            .unwrap()
            .count(),
        1
    );
}

#[test]
fn picker_is_reusable_after_cancellation() {
    let active = begin_picker().unwrap();
    assert!(matches!(begin_picker(), Err(ApiError::Busy)));
    drop(active);
    assert!(begin_picker().is_ok());
}

#[test]
fn reselecting_after_container_move_reuses_the_current_copy_by_identity() {
    let old = sandbox();
    let new = sandbox();
    let first = old.path().join("tmp/first.chm");
    fs::write(&first, A).unwrap();
    let saved = receive(&old, &first).unwrap();
    let id = hash_book(&saved).unwrap();
    fs::rename(
        old.path().join("Library/imports"),
        new.path().join("Library/imports"),
    )
    .unwrap();
    let selected = new.path().join("tmp/another.chm");
    fs::write(&selected, A).unwrap();
    let relocated = receive(&new, &selected).unwrap();
    assert!(!saved.exists());
    assert!(relocated.starts_with(new.path().canonicalize().unwrap()));
    assert_eq!(relocated.file_name(), saved.file_name());
    assert_eq!(hash_book(&relocated).unwrap(), id);
}

#[test]
fn refuses_redirected_private_storage() {
    let home = sandbox();
    let picker = home.path().join("tmp/new.chm");
    fs::write(&picker, A).unwrap();
    symlink(home.path().join("tmp"), home.path().join("Library/imports")).unwrap();
    assert_eq!(receive(&home, &picker), Err(ApiError::Forbidden));
    assert_eq!(fs::read(picker).unwrap(), A);
}
