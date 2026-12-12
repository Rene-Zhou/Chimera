//! 将文件关联、命令行参数和 CLI 深链接归一为主界面可读取的请求。

use std::collections::VecDeque;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use chimera_locator::Locator;
use serde::Serialize;
use url::Url;

use crate::book::has_chm_extension;

#[derive(Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum OpenRequest {
    File { path: PathBuf },
    Locator { locator: Locator },
}

#[derive(Default)]
pub(crate) struct OpenRequests(Mutex<VecDeque<OpenRequest>>);

impl OpenRequests {
    pub fn args(&self, args: impl IntoIterator<Item = impl AsRef<OsStr>>, cwd: &Path) {
        for arg in args {
            let arg = arg.as_ref();
            if let Some(url) = arg
                .to_str()
                .filter(|text| text.starts_with("chimera:") || text.starts_with("file://"))
            {
                if let Ok(url) = Url::parse(url) {
                    self.url(&url);
                }
            } else {
                self.push_file(cwd.join(Path::new(arg)));
            }
        }
    }

    pub fn url(&self, url: &Url) {
        match url.scheme() {
            "file" => {
                if let Ok(path) = url.to_file_path() {
                    self.push_file(path);
                }
            }
            "chimera" if url.as_str().len() <= 64 * 1024 => {
                if let Ok(locator) = Locator::from_deep_link(url.as_str()) {
                    self.push(OpenRequest::Locator { locator });
                }
            }
            _ => {}
        }
    }

    fn push_file(&self, path: PathBuf) {
        if has_chm_extension(&path) && path.to_str().is_some() {
            self.push(OpenRequest::File { path });
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use chimera_locator::BookId;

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
}
