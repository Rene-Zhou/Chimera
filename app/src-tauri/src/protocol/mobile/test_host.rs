//! 供独立原生测试视图链接的安全 Rust 宿主。只登记随测试包提供的公开合成书。
//!
//! 宿主、请求和响应头仅由可信原生适配器持有。不要记录或持久化内容地址、
//! 响应头、凭证和绑定。设备侧的发送、停止和撤销须串行化。
//!
//! 用外部 Rust 调用方验证显式测试构建的链接和启动条件。
//!
//! ```
//! use chimera_app_lib::mobile_reader_test_host::{Fixture, HostError, Platform, TestHost};
//! use std::path::Path;
//!
//! let app = Path::new(env!("CARGO_MANIFEST_DIR"));
//! let root = app.join("../../fixtures/chm-built/chmcmd");
//! let result = TestHost::start(Platform::Ios, &root);
//! if app.join("../bridge/dist/_chimera/bridge.js").metadata().is_ok_and(|m| m.len() > 0) {
//!     let host = result.unwrap();
//!     let book = host.open(Fixture::Anchors).unwrap();
//!     let mount = host.mount(&book).unwrap();
//!     assert_eq!(mount.page.binding.doc(), 1);
//!     host.unmount(mount.page.binding);
//!     host.close(&book);
//!     host.shutdown().join().unwrap();
//! } else {
//!     assert!(matches!(result, Err(HostError::MissingBridge)));
//! }
//! ```

#[cfg(target_os = "ios")]
mod ios;

pub use super::{Binding, Pending, Platform, Ticket};

use super::*;
use crate::book::{entry_path, is_page};
use chimera_chm::{FileSource, RandomAccess};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Weak;
use std::time::Duration;

/// 测试包中可打开的全部 A 层样本。原生请求不能指定文件名。
#[derive(Clone, Copy)]
pub enum Fixture {
    /// 默认页和嵌套目录。
    BasicUtf8,
    /// 目录锚点与图片。
    Anchors,
    /// 大小写和空格转义。
    PathTolerance,
    /// 跨书链接的第一本书。
    CrossBookA,
    /// 跨书链接的第二本书。
    CrossBookB,
    /// 独立样式表、图片、带查询串和锚点的目录。
    ReaderCss,
}

impl Fixture {
    fn package(self) -> (&'static str, &'static [u8]) {
        macro_rules! sample {
            ($name:literal) => {
                (
                    $name,
                    include_bytes!(concat!(
                        env!("CARGO_MANIFEST_DIR"),
                        "/../../fixtures/chm-built/chmcmd/",
                        $name
                    )),
                )
            };
        }
        match self {
            Self::BasicUtf8 => sample!("basic-utf8.chm"),
            Self::Anchors => sample!("anchors.chm"),
            Self::PathTolerance => sample!("path-tolerance.chm"),
            Self::CrossBookA => sample!("cross-book-a.chm"),
            Self::CrossBookB => sample!("cross-book-b.chm"),
            Self::ReaderCss => (
                "reader-css.chm",
                include_bytes!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../tools/mobile-reader-host/fixtures/reader-css/reader-css.chm"
                )),
            ),
        }
    }

    fn open(self, root: &Path) -> ApiResult<Book> {
        let (name, expected) = self.package();
        let path = root.join(name);
        let metadata = path.symlink_metadata()?;
        if !metadata.is_file() || metadata.len() != expected.len() as u64 {
            return Err(ApiError::Book);
        }
        let source = Arc::new(FileSource::open(&path)?);
        let mut bytes = vec![0; expected.len()];
        source.read_at(0, &mut bytes)?;
        if bytes != expected || source.len() != expected.len() as u64 {
            return Err(ApiError::Book);
        }
        let book = Book::from_source(path, metadata, source)?;
        if book.id != BookId::from_content(expected) {
            return Err(ApiError::Book);
        }
        Ok(book)
    }
}

/// 测试宿主的固定错误分类，无文件路径、内容地址和平台错误文本。
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum HostError {
    /// 缺少内嵌的正文桥接脚本。
    #[error("测试包缺少桥接脚本")]
    MissingBridge,
    /// 测试书缺失、内容与指定样本不符或无法解析。
    #[error("测试书不可用")]
    InvalidFixture,
    /// 已挂载视图或达到会话上限。
    #[error("测试宿主正忙")]
    Busy,
    /// 视图或会话已失效。
    #[error("绑定已失效")]
    Closed,
    /// 页面越界、不存在或加载序号无效。
    #[error("无效的页面或加载序号")]
    InvalidPage,
    /// 宿主无法继续工作。
    #[error("测试宿主不可用")]
    Unavailable,
}

fn host_error(error: ApiError) -> HostError {
    match error {
        ApiError::Busy => HostError::Busy,
        ApiError::SessionClosed => HostError::Closed,
        ApiError::InvalidInput | ApiError::NotFound => HostError::InvalidPage,
        _ => HostError::Unavailable,
    }
}

/// 本次打开的逻辑会话。关闭后该句柄不会延长文件和内容服务的生命周期。
pub struct Opened {
    session: Weak<Session>,
    generation: u64,
    default_url: String,
    /// 文件内容的 SHA-256，供重建后核对书籍身份。
    pub book_id: String,
    /// 从 CHM 元数据读取的书名。
    pub title: String,
    /// 按书中先序排列的目录。
    pub toc: Vec<TocEntry>,
}

/// 测试书目录条目。
pub struct TocEntry {
    /// 目录标题。
    pub title: String,
    /// 本会话内的目标地址。分组或没有本地目标时为空。
    pub url: Option<String>,
}

/// 首次挂载返回的初始化参数。
pub struct Mount {
    /// 固定父页 init 信封的独立随机标识。
    pub bind: String,
    /// 仅本次会话可用的内容前缀。
    pub prefix: String,
    /// 父页 attached 后发送的初始 load 目标。
    pub page: Page,
}

/// 经会话解析的目标。原生适配器在下发 load 前切换到新绑定。
pub struct Page {
    /// 仅用于当前加载。不可传入 WebView。
    pub binding: Binding,
    /// 父页 load 信封的内容地址。
    pub url: String,
    /// 用于核对 ready 的页面路径。
    pub path: String,
    /// 原始查询串，区分无查询和空查询。
    pub query: Option<String>,
    /// 已解码的定位锚点。
    pub fragment: Option<String>,
}

impl Page {
    fn resolve(session: &Session, href: &str) -> Result<PageTarget, HostError> {
        let page = session.resolve_page_target(href).map_err(host_error)?;
        if !page.exists
            || !session
                .book
                .entry(&entry_path(&page.path))
                .is_some_and(is_page)
        {
            return Err(HostError::InvalidPage);
        }
        Ok(page)
    }

    fn new(binding: Binding, target: PageTarget) -> Self {
        Self {
            binding,
            url: target.url,
            path: target.path,
            query: target.query,
            fragment: target.fragment,
        }
    }
}

impl Binding {
    /// 宿主下发 load 命令时递增的 doc，从 1 开始。
    pub fn doc(self) -> u64 {
        self.document
    }

    /// 当前 iframe 的加载次数，从 1 开始，自行重载不改变 doc。
    pub fn load(self) -> u64 {
        self.load
    }
}

impl Pending {
    /// 在非 UI 线程限时等待一次通知。超时应取消，断开表示停止，不能当作 EOF。
    pub fn wait_ready(&self, timeout: Duration) -> Result<(), mpsc::RecvTimeoutError> {
        self.ready.recv_timeout(timeout)
    }
}

/// 原生适配器可直接使用的状态码和响应头。不携带正文。
pub struct Head {
    /// HTTP 状态码。
    pub status: u16,
    /// 小写头名称和对应的值，含离线策略与 Range 信息。
    pub headers: BTreeMap<String, String>,
}

impl Head {
    fn from_response(response: Response<()>) -> Self {
        Self {
            status: response.status().as_u16(),
            headers: response
                .headers()
                .iter()
                .map(|(key, value)| {
                    (
                        key.as_str().to_owned(),
                        String::from_utf8_lossy(value.as_bytes()).into_owned(),
                    )
                })
                .collect(),
        }
    }
}

/// 一个独立测试宿主共用一条资源工作线程和一个活动阅读视图。
pub struct TestHost {
    root: PathBuf,
    reader: Reader,
}

impl TestHost {
    /// 使用可信 Rust 测试程序定位的只读合成书目录。目录不得来自原生请求或书页。
    pub fn start(platform: Platform, root: &Path) -> Result<Self, HostError> {
        if bridge(false).body.is_empty() {
            return Err(HostError::MissingBridge);
        }
        Ok(Self {
            root: root.to_owned(),
            reader: Reader::start(platform).map_err(|_| HostError::Unavailable)?,
        })
    }

    /// 在非 UI 线程打开并登记指定的合成书。解析期间发生 clear 将拒绝登记。
    pub fn open(&self, fixture: Fixture) -> Result<Opened, HostError> {
        let generation = self
            .reader
            .host
            .read()
            .map_err(|_| HostError::Unavailable)?
            .sessions
            .generation;
        let book = Arc::new(
            fixture
                .open(&self.root)
                .map_err(|_| HostError::InvalidFixture)?,
        );
        let platform = self.reader.platform;
        let session = Session::new(book.clone(), platform == Platform::Android, |_| {
            platform.ancestors()
        })
        .map_err(host_error)?;
        let default_url = book
            .default_page()
            .and_then(|page| page.url(&session.base))
            .map_err(|_| HostError::InvalidFixture)?;
        let mut toc = Vec::new();
        let contents = book.toc().map_err(|_| HostError::InvalidFixture)?;
        for node in contents.nodes.iter() {
            let url = node
                .path
                .as_deref()
                .map(|path| {
                    page_url_with_query(
                        &session.base,
                        path,
                        node.query.as_deref(),
                        node.fragment.as_deref(),
                    )
                })
                .transpose()
                .map_err(host_error)?;
            toc.push(TocEntry {
                title: node.title.clone(),
                url,
            });
        }
        self.reader
            .host
            .write()
            .map_err(|_| HostError::Unavailable)?
            .sessions
            .register(generation, None, &session)
            .map_err(host_error)?;
        Ok(Opened {
            session: Arc::downgrade(&session),
            generation,
            default_url,
            book_id: book.id.to_string(),
            title: book.title.clone(),
            toc,
        })
    }

    /// 为本会话绑定唯一的阅读视图，从默认页开始。先卸载旧视图才能重新挂载。
    pub fn mount(&self, opened: &Opened) -> Result<Mount, HostError> {
        let session = opened.session.upgrade().ok_or(HostError::Closed)?;
        let target = Page::resolve(&session, &opened.default_url)?;
        let bind = random_token().map_err(host_error)?;
        let binding = self
            .reader
            .bind(opened.generation, &session)
            .map_err(host_error)?;
        Ok(Mount {
            bind,
            prefix: session.base.clone(),
            page: Page::new(binding, target),
        })
    }

    /// 为宿主主动换页或重载解析本会话地址，成功时撤销全部旧任务并推进 doc。
    pub fn navigate(&self, previous: Binding, href: &str) -> Result<Page, HostError> {
        let session = self
            .reader
            .host
            .read()
            .map_err(|_| HostError::Unavailable)?
            .current(previous)
            .ok_or(HostError::Closed)?
            .session
            .clone();
        let target = Page::resolve(&session, href)?;
        let binding = self.reader.replace_document(previous).map_err(host_error)?;
        Ok(Page::new(binding, target))
    }

    /// 收到已核对的同一 iframe 自行重载通知后废弃旧任务。仅接受紧接的 load，
    /// 保持 doc 不变。此操作不代表授权揭页，原生还需核对新 ready。
    pub fn iframe_reload(&self, previous: Binding, load: u64) -> Result<Binding, HostError> {
        if previous.load.checked_add(1) != Some(load) {
            return Err(HostError::InvalidPage);
        }
        self.reader
            .replace(previous, Binding { load, ..previous })
            .map_err(host_error)
    }

    /// 撤销当前加载和全部在途请求，保留逻辑会话。
    pub fn unmount(&self, binding: Binding) {
        self.reader.unbind(binding);
    }

    /// 撤销整个会话及其可能仍存活的视图。
    pub fn close(&self, opened: &Opened) {
        if let Some(session) = opened.session.upgrade() {
            self.reader.close(&session);
        }
    }

    /// 窗口重载时推进代次并撤销全部会话、绑定和待交付数据。
    pub fn clear(&self) -> Result<(), HostError> {
        self.reader.clear().map(|_| ()).map_err(host_error)
    }

    /// 按当前加载内的递增编号登记请求。拒绝时直接返回空响应头，无需释放。
    pub fn submit(
        &self,
        binding: Binding,
        number: u64,
        method: &str,
        uri: &str,
        range: Option<&str>,
    ) -> Result<Pending, Head> {
        self.reader
            .submit(binding, number, method, uri, range)
            .map_err(|status| Head::from_response(empty(status).map(|_| ())))
    }

    /// 就绪后领取一次响应头。撤销返回空 403，取消、已领取或尚未就绪返回 None。
    pub fn claim_head(&self, ticket: Ticket) -> Option<Head> {
        self.reader.claim_head(ticket).map(Head::from_response)
    }

    /// 复制至多 64 KiB 到非空缓冲区。Pending 后等待通知，Ready(0) 表示 EOF，
    /// None 表示中止。返回后由原生复核任务身份再交付。
    pub fn read_chunk(&self, ticket: Ticket, out: &mut [u8]) -> Option<Poll<usize>> {
        self.reader.read_chunk(ticket, out)
    }

    /// 取消未完成请求并释放其槽位。重复调用无效。
    pub fn cancel(&self, ticket: Ticket) {
        self.reader.cancel(ticket);
    }

    /// 完成交付或关闭流后释放槽位。重复调用无效。
    pub fn release(&self, ticket: Ticket) {
        self.reader.release(ticket);
    }

    /// 断开资源服务。将返回的线程句柄交给后台 join，结束后再创建替代宿主。
    pub fn shutdown(self) -> JoinHandle<()> {
        self.reader.shutdown()
    }
}
