//! iOS 系统选择器和“文件”交付的是应用容器中的副本。只在阻塞线程导入，
//! 不把原始 URL 或临时路径交给 WebView，也不在这里登记书库、创建会话。

use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

#[cfg(target_os = "ios")]
use tauri::{AppHandle, Manager};

use crate::book::{Book, has_chm_extension, hash_book, validate_file_path};
use crate::{ApiError, ApiResult, random_token};

// 限制单次导入的磁盘占用，复制时再次限流，防止读取期间源文件增长。
const MAX_IMPORT: u64 = 4 * 1024 * 1024 * 1024;

/// 原生插件只有一个选择结果回调，避免第二次请求覆盖第一次的回调。
pub(crate) fn begin_picker() -> ApiResult<MutexGuard<'static, ()>> {
    static PICKER: Mutex<()> = Mutex::new(());
    PICKER.try_lock().map_err(|_| ApiError::Busy)
}

/// 冷启动、前台及恢复时的 URL 都经 Tao 的 Opened 事件到达。
#[cfg(target_os = "ios")]
pub(crate) fn opened(
    app: AppHandle,
    pending: std::sync::Arc<crate::OpenRequests>,
    urls: Vec<url::Url>,
) {
    tauri::async_runtime::spawn_blocking(move || {
        for url in urls {
            pending.ios_url(url.as_str(), |path| import(&app, path));
        }
    });
}

/// 将系统授权交付的 CHM 保存到当前应用容器的持久目录。
#[cfg(target_os = "ios")]
pub(crate) fn import(app: &AppHandle, path: PathBuf) -> ApiResult<PathBuf> {
    let home = app.path().home_dir().map_err(|_| ApiError::Io)?;
    let data = app.path().app_data_dir().map_err(|_| ApiError::Io)?;
    import_copy(&home, &data, &path)
}

fn import_copy(home: &Path, data: &Path, path: &Path) -> ApiResult<PathBuf> {
    validate_file_path(path)?;
    if !path.is_absolute() || !has_chm_extension(path) {
        return Err(ApiError::InvalidInput);
    }
    let home = home.canonicalize()?;
    let meta = path.symlink_metadata()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_IMPORT {
        return Err(ApiError::InvalidInput);
    }
    let source = path.canonicalize()?;
    if !source.starts_with(home.join("tmp")) && !source.starts_with(home.join("Documents/Inbox")) {
        return Err(ApiError::Forbidden);
    }
    let input = File::open(&source)?;
    let opened = input.metadata()?;
    if (opened.dev(), opened.ino()) != (meta.dev(), meta.ino()) {
        return Err(ApiError::Forbidden);
    }

    let root = data.canonicalize()?.join("imports");
    if !root.starts_with(home.join("Library")) {
        return Err(ApiError::Forbidden);
    }
    fs::create_dir_all(&root)?;
    if !root.symlink_metadata()?.is_dir() {
        return Err(ApiError::Forbidden);
    }
    // 强退时未发布的文件留在系统可清理的 tmp。整目录改名使并发同书异名只发布一份。
    let tmp = home.join("tmp");
    if !tmp.symlink_metadata()?.is_dir() {
        return Err(ApiError::Forbidden);
    }
    let staging = tmp.join(format!(".chimera-{}", random_token()?));
    let name = source.file_name().ok_or(ApiError::InvalidInput)?;
    let copy = staging.join(name);
    fs::create_dir(&staging)?;
    let result = (|| {
        let mut output = File::create_new(&copy)?;
        if io::copy(&mut input.take(meta.len() + 1), &mut output)? != meta.len() {
            return Err(ApiError::Io);
        }
        output.sync_all()?;
        drop(output);
        // 使用现有解析器和内容身份，损坏的输入不进入持久书目。
        let id = Book::open(&copy)?.id;
        let destination = root.join(id.as_str());
        match fs::rename(&staging, &destination) {
            Ok(()) => Ok(destination.join(name)),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::AlreadyExists | io::ErrorKind::DirectoryNotEmpty
                ) =>
            {
                if !destination.symlink_metadata()?.is_dir() {
                    return Err(ApiError::Forbidden);
                }
                let mut entries = fs::read_dir(&destination)?;
                let existing = entries.next().ok_or(ApiError::Io)??;
                if entries.next().is_some()
                    || !existing.file_type()?.is_file()
                    || existing.metadata()?.len() != meta.len()
                    || hash_book(&existing.path())? != id
                {
                    return Err(ApiError::Book);
                }
                Ok(existing.path())
            }
            Err(error) => Err(error.into()),
        }
    })();
    let _ = fs::remove_file(copy);
    let _ = fs::remove_dir(staging);
    result
}

#[cfg(test)]
#[path = "../../../tools/mobile-ios/import_tests.rs"]
mod tests;
