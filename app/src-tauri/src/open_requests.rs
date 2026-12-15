//! 将文件关联、命令行参数和 CLI 深链接归一为主界面可读取的请求。

use std::collections::VecDeque;
#[cfg(any(desktop, test))]
use std::ffi::OsStr;
#[cfg(any(desktop, test))]
use std::path::Path;
use std::path::PathBuf;
use std::sync::Mutex;

use chimera_locator::Locator;
use serde::Serialize;
use url::Url;

use crate::book::{has_chm_extension, validate_file_path, validate_locator};
use crate::{ApiError, ApiResult, MAX_LINK};

#[derive(Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum OpenRequest {
    File { path: PathBuf },
    Locator { locator: Locator },
    Rejected { error: ApiError },
}

#[derive(Default)]
pub(crate) struct OpenRequests(Mutex<VecDeque<OpenRequest>>);

impl OpenRequests {
    #[cfg(any(desktop, test))]
    pub fn args(&self, args: impl IntoIterator<Item = impl AsRef<OsStr>>, cwd: &Path) {
        for arg in args {
            let arg = arg.as_ref();
            if let Some(url) = arg
                .to_str()
                .filter(|text| text.starts_with("chimera:") || text.starts_with("file:"))
            {
                self.url(url);
            } else if has_chm_extension(Path::new(arg)) {
                let request =
                    validate_file_path(Path::new(arg)).and_then(|()| file_request(cwd.join(arg)));
                self.record(request);
            }
        }
    }

    #[cfg(any(not(target_os = "ios"), test))]
    pub fn url(&self, value: &str) {
        if value.starts_with("file:") || value.starts_with("chimera:") {
            self.record(parse_open_url(value));
        }
    }

    /// iOS 只把已导入的书籍交给界面。系统交付的临时路径不可用于下次打开。
    #[cfg(any(target_os = "ios", all(test, unix)))]
    pub(crate) fn ios_url(&self, value: &str, import: impl FnOnce(PathBuf) -> ApiResult<PathBuf>) {
        if value.starts_with("file:") || value.starts_with("chimera:") {
            self.record(parse_open_url(value).and_then(|request| match request {
                OpenRequest::File { path } => file_request(import(path)?),
                other => Ok(other),
            }));
        }
    }

    /// 只接受 Android 文件宿主校验过的句柄，不解析外部 URI。
    #[cfg(any(target_os = "android", all(test, unix)))]
    pub(crate) fn android_view(&self, result: ApiResult<PathBuf>) {
        self.record(result.map(|path| OpenRequest::File { path }));
    }

    /// 按原始字节撤回未消费的请求。锁内不调用文件服务。
    #[cfg(any(target_os = "android", all(test, unix)))]
    pub(crate) fn withdraw_android_view(&self, handle: &std::path::Path) {
        if let Ok(mut queue) = self.0.lock() {
            queue.retain(|request| {
                !matches!(request, OpenRequest::File { path }
                if path.as_os_str() == handle.as_os_str())
            });
        }
    }

    fn record(&self, result: ApiResult<OpenRequest>) {
        self.push(result.unwrap_or_else(|error| OpenRequest::Rejected { error }));
    }

    fn push(&self, request: OpenRequest) {
        if let Ok(mut queue) = self.0.lock()
            && !queue.contains(&request)
        {
            if queue.len() >= 64 {
                queue.pop_front();
            }
            queue.push_back(request);
        }
    }

    pub fn drain(&self) -> Vec<OpenRequest> {
        self.0
            .lock()
            .map_or_else(|_| Vec::new(), |mut queue| queue.drain(..).collect())
    }
}

fn parse_open_url(value: &str) -> ApiResult<OpenRequest> {
    if value.len() > MAX_LINK {
        return Err(ApiError::InvalidInput);
    }
    if value.starts_with("chimera:") {
        let locator = Locator::from_deep_link(value).map_err(|_| ApiError::InvalidInput)?;
        validate_locator(&locator)?;
        return Ok(OpenRequest::Locator { locator });
    }
    let url = Url::parse(value).map_err(|_| ApiError::InvalidInput)?;
    if !value.starts_with("file://")
        || !matches!(url.host_str(), None | Some("localhost"))
        || url.fragment().is_some()
        || url.query().is_some()
        || url.as_str().len() > MAX_LINK
    {
        return Err(ApiError::InvalidInput);
    }
    file_request(url.to_file_path().map_err(|_| ApiError::InvalidInput)?)
}

fn file_request(path: PathBuf) -> ApiResult<OpenRequest> {
    validate_file_path(&path)?;
    if !has_chm_extension(&path) {
        return Err(ApiError::InvalidInput);
    }
    Ok(OpenRequest::File { path })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chimera_locator::BookId;

    #[cfg(unix)]
    #[test]
    fn android_withdrawal_only_removes_the_exact_handle() {
        let queue = OpenRequests::default();
        let handle = Path::new("android-saf:c204c3fe-93f1-48d6-8677-9868d06c8d5f.chm");
        let alias = handle.join("");
        queue.android_view(Ok(handle.into()));
        queue.android_view(Ok(handle.into()));
        queue.android_view(Err(ApiError::Book));
        queue.withdraw_android_view(&alias);
        assert_eq!(queue.0.lock().unwrap().len(), 2);
        queue.withdraw_android_view(handle);
        assert!(matches!(
            queue.drain().as_slice(),
            [OpenRequest::Rejected {
                error: ApiError::Book
            }]
        ));
    }

    #[test]
    fn queues_cli_citations_and_resolves_second_instance_relative_paths() {
        let queue = OpenRequests::default();
        let locator = Locator::page(BookId::from_content(b"book"), "/chapter.htm");
        let link = locator.to_deep_link().unwrap();
        let cwd = Path::new(if cfg!(windows) { r"C:\books" } else { "/books" });
        queue.args(["Book.CHM", &link, "ignore.txt", &link], cwd);
        assert!(
            queue.drain()
                == vec![
                    OpenRequest::File {
                        path: cwd.join("Book.CHM")
                    },
                    OpenRequest::Locator { locator },
                ]
        );
        assert!(queue.drain().is_empty());
    }

    #[test]
    fn refuses_oversized_urls_before_parsing_and_reports_invalid_input() {
        let queue = OpenRequests::default();
        let oversize_link = format!("chimera://open?loc={}", "x".repeat(MAX_LINK));
        let oversize_file = format!("file:///{}.chm", "%61".repeat(MAX_LINK / 3));
        for url in [&oversize_link, &oversize_file] {
            assert!(matches!(parse_open_url(url), Err(ApiError::InvalidInput)));
            queue.url(url);
        }
        assert!(matches!(
            queue.drain().as_slice(),
            [OpenRequest::Rejected {
                error: ApiError::InvalidInput
            }]
        ));
        assert!(matches!(
            parse_open_url("file://elsewhere/a.chm"),
            Err(ApiError::InvalidInput)
        ));
    }
}
