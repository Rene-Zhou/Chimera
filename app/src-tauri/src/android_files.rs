//! SAF 只读来源。原生文件服务只在专用线程上运行，解析和哈希留给调用方的阻塞线程。

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use chimera_chm::RandomAccess;
use chimera_locator::BookId;
use chimera_store::Store;

use crate::book::Book;
use crate::{ApiError, ApiResult};

#[cfg(target_os = "android")]
mod platform;
#[cfg(target_os = "android")]
use platform::Selection;
#[cfg(target_os = "android")]
pub(crate) use platform::{bind, host, pick};
#[cfg(all(test, not(target_os = "android")))]
type Selection = (&'static str, PathBuf);
#[cfg(all(test, not(target_os = "android")))]
mod tests;

mod views;
use views::Views;

const PICK_TTL: Duration = Duration::from_secs(120);

#[derive(Clone, Eq, Hash, PartialEq)]
struct Handle(String);

impl Handle {
    fn new(id: &str) -> ApiResult<Self> {
        if id.len() != 36
            || !id.bytes().enumerate().all(|(index, byte)| match index {
                8 | 13 | 18 | 23 => byte == b'-',
                14 => byte == b'4',
                19 => matches!(byte, b'8' | b'9' | b'a' | b'b'),
                _ => matches!(byte, b'0'..=b'9' | b'a'..=b'f'),
            })
        {
            return Err(ApiError::InvalidInput);
        }
        Ok(Self(id.into()))
    }

    fn parse(path: &Path) -> ApiResult<Self> {
        // 逐字节核对，不能接受 Path 组件归一化后的别名。
        let id = path
            .to_str()
            .and_then(|value| value.strip_prefix("android-saf:"))
            .and_then(|value| value.strip_suffix(".chm"))
            .ok_or(ApiError::InvalidInput)?;
        Self::new(id)
    }

    fn path(&self) -> PathBuf {
        format!("android-saf:{}.chm", self.0).into()
    }
}

trait NativeFiles: Send {
    fn stage(&mut self, selection: Selection) -> ApiResult<String>;
    fn open(&mut self, handle: &str) -> ApiResult<File>;
    fn commit(&mut self, handle: &str) -> ApiResult<()>;
    fn discard(&mut self, handle: &str) -> ApiResult<()>;
    fn forget(&mut self, handle: &str) -> ApiResult<()>;
    fn kept_handles(&mut self) -> ApiResult<Vec<String>>;
}

type Task = Box<dyn FnOnce(&mut Worker) + Send>;

#[derive(Clone)]
pub(crate) struct Host(Arc<mpsc::Sender<Task>>);

struct Pending {
    deadline: Instant,
    origin: Origin,
}

enum Origin {
    Picker,
    View(Arc<Views>),
    Discard,
}

struct Worker {
    store: Arc<Store>,
    files: Box<dyn NativeFiles>,
    pending: HashMap<Handle, Pending>,
    claiming: HashSet<Handle>,
    readers: HashMap<Handle, usize>,
    deferred: HashSet<Handle>,
    retry: Option<Instant>,
}

impl Worker {
    fn run(mut self, rx: mpsc::Receiver<Task>) {
        self.collect();
        loop {
            let now = Instant::now();
            self.expire(now);
            if self.retry.is_some_and(|deadline| deadline <= now) {
                self.collect();
            }
            let deadline = self
                .pending
                .values()
                .map(|entry| entry.deadline)
                .chain(self.retry)
                .min();
            let task = match deadline {
                Some(end) => match rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
                    Ok(task) => task,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                },
                None => match rx.recv() {
                    Ok(task) => task,
                    Err(_) => break,
                },
            };
            task(&mut self);
        }
        for handle in self.pending.keys().cloned().collect::<Vec<_>>() {
            self.discard(&handle);
        }
    }

    fn stage(&mut self, selection: Selection, origin: Origin) -> ApiResult<(Handle, Instant)> {
        if self.pending.len() >= 8 {
            return Err(ApiError::Busy);
        }
        let id = self.files.stage(selection)?;
        let handle = Handle::new(&id)?;
        let deadline = Instant::now() + PICK_TTL;
        self.pending
            .insert(handle.clone(), Pending { deadline, origin });
        Ok((handle, deadline))
    }

    fn discard(&mut self, handle: &Handle) {
        if let Some(entry) = self.pending.remove(handle) {
            if let Origin::View(views) = entry.origin {
                views.remove(handle);
            }
            self.discard_native(handle);
        }
    }

    fn discard_native(&mut self, handle: &Handle) {
        if self.files.discard(&handle.0).is_err() {
            // 清理失败仍须重试，但这段时间不能重新领取。
            self.pending.insert(
                handle.clone(),
                Pending {
                    deadline: Instant::now() + Duration::from_secs(30),
                    origin: Origin::Discard,
                },
            );
        }
    }

    fn expire(&mut self, now: Instant) {
        let expired: Vec<_> = self
            .pending
            .iter()
            .filter(|(_, entry)| entry.deadline <= now)
            .map(|(handle, _)| handle.clone())
            .collect();
        for handle in expired {
            self.discard(&handle);
        }
    }

    fn collect(&mut self) {
        self.retry = self
            .reconcile()
            .err()
            .map(|_| Instant::now() + Duration::from_secs(30));
    }

    fn reconcile(&mut self) -> ApiResult<()> {
        // 两边都要先得到完整、可解析的快照。读取失败不能解释为空库。
        let kept = self
            .files
            .kept_handles()?
            .into_iter()
            .map(|id| Handle::new(&id))
            .collect::<ApiResult<Vec<_>>>()?;
        let visible = self
            .store
            .books()?
            .iter()
            .map(|book| Handle::parse(&book.path))
            .collect::<ApiResult<HashSet<_>>>()?;
        self.deferred.clear();
        for handle in kept {
            if visible.contains(&handle) {
                continue;
            }
            // commit 到登记事务结束之间，Book 仍持有本次读取租约。
            if self.readers.contains_key(&handle) {
                self.deferred.insert(handle);
            } else {
                self.files.forget(&handle.0)?;
            }
        }
        Ok(())
    }

    fn reserve(&mut self, handles: &[Handle]) {
        for handle in handles {
            *self.readers.entry(handle.clone()).or_default() += 1;
        }
    }

    fn release(&mut self, handles: Vec<Handle>) {
        let mut check = false;
        for handle in handles {
            if let Some(count) = self.readers.get_mut(&handle) {
                *count -= 1;
                if *count == 0 {
                    self.readers.remove(&handle);
                    if self.claiming.remove(&handle) {
                        // 解析、expectedBook、预检或原生提交失败。
                        self.discard_native(&handle);
                    }
                    check |= self.deferred.contains(&handle);
                }
            }
        }
        if check {
            self.collect();
        }
    }
}

impl Host {
    fn start(store: Arc<Store>, files: Box<dyn NativeFiles>) -> io::Result<Self> {
        let (tx, rx) = mpsc::channel();
        let worker = Worker {
            store,
            files,
            pending: HashMap::new(),
            claiming: HashSet::new(),
            readers: HashMap::new(),
            deferred: HashSet::new(),
            retry: None,
        };
        std::thread::Builder::new()
            .name("chimera-saf".into())
            .spawn(move || worker.run(rx))?;
        Ok(Self(Arc::new(tx)))
    }

    fn call<T: Send + 'static>(
        &self,
        task: impl FnOnce(&mut Worker) -> ApiResult<T> + Send + 'static,
    ) -> ApiResult<T> {
        let (tx, rx) = mpsc::channel();
        self.0
            .send(Box::new(move |worker| {
                let _ = tx.send(task(worker));
            }))
            .map_err(|_| ApiError::Io)?;
        rx.recv().map_err(|_| ApiError::Io)?
    }

    fn stage(&self, selection: Selection) -> ApiResult<PathBuf> {
        self.call(move |worker| {
            let (handle, _) = worker.stage(selection, Origin::Picker)?;
            Ok(handle.path())
        })
    }

    pub(crate) fn abandon(&self, path: &Path) {
        if let Ok(handle) = Handle::parse(path) {
            let _ = self.0.send(Box::new(move |worker| {
                worker.discard(&handle);
            }));
        }
    }

    pub(crate) fn open(&self, path: &Path) -> ApiResult<Book> {
        self.read(Handle::parse(path)?, None)
    }

    fn read(&self, handle: Handle, snapshot: Option<BookId>) -> ApiResult<Book> {
        let path = handle.path();
        let host = self.clone();
        let (file, lease, expected) = self.call(move |worker| {
            let expected = if let Some(id) = snapshot {
                Some(id)
            } else if let Some(entry) = worker.pending.remove(&handle) {
                let expected = match entry.origin {
                    Origin::Picker => None,
                    Origin::View(views) => {
                        let Some(id) = views.remove(&handle) else {
                            worker.discard_native(&handle);
                            return Err(ApiError::NotFound);
                        };
                        Some(id)
                    }
                    Origin::Discard => {
                        worker.pending.insert(handle, entry);
                        return Err(ApiError::NotFound);
                    }
                };
                if entry.deadline <= Instant::now() {
                    worker.discard_native(&handle);
                    return Err(ApiError::NotFound);
                }
                worker.claiming.insert(handle.clone());
                expected
            } else {
                let saved = worker
                    .store
                    .books()?
                    .into_iter()
                    .find(|book| book.path.as_os_str() == handle.path().as_os_str())
                    .ok_or(ApiError::NotFound)?;
                Some(saved.id)
            };
            worker.reserve(std::slice::from_ref(&handle));
            let lease = Lease {
                host,
                handles: vec![handle.clone()],
            };
            let file = worker.files.open(&handle.0)?;
            Ok((file, lease, expected))
        })?;
        let metadata = file.metadata()?;
        let source = Arc::new(Source::new(file, Some(lease))?);
        let book = Book::from_source(path, metadata, source)?;
        if expected.as_ref().is_some_and(|id| id != &book.id) {
            return Err(ApiError::InvalidInput);
        }
        Ok(book)
    }

    // Library 持有登记锁，先确认原生句柄，再让书库事务公布引用。
    pub(crate) fn commit(&self, path: &Path) -> ApiResult<()> {
        let handle = Handle::parse(path)?;
        self.call(move |worker| {
            if !worker.readers.contains_key(&handle) {
                return Err(ApiError::NotFound);
            }
            if worker.claiming.contains(&handle) {
                worker.deferred.insert(handle.clone());
                worker.files.commit(&handle.0)?;
                worker.claiming.remove(&handle);
            }
            Ok(())
        })
    }

    pub(crate) fn collect(&self) {
        let _ = self.0.send(Box::new(Worker::collect));
    }

    pub(crate) fn snapshot(&self, books: &[chimera_store::Book]) -> ApiResult<Lease> {
        let handles: Vec<_> = books
            .iter()
            .filter_map(|book| Handle::parse(&book.path).ok())
            .collect();
        let host = self.clone();
        self.call(move |worker| {
            worker.reserve(&handles);
            Ok(Lease { host, handles })
        })
    }
}

/// 搜索从取快照开始持有，而解析、会话与后台索引由读取源持有。
pub(crate) struct Lease {
    host: Host,
    handles: Vec<Handle>,
}

impl Lease {
    pub(crate) fn open(&self, saved: &chimera_store::Book) -> ApiResult<Book> {
        let handle = Handle::parse(&saved.path)?;
        if !self.handles.contains(&handle) {
            return Err(ApiError::NotFound);
        }
        self.host.read(handle, Some(saved.id.clone()))
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let handles = std::mem::take(&mut self.handles);
        let _ = self
            .host
            .0
            .send(Box::new(move |worker| worker.release(handles)));
    }
}

struct Source {
    file: File,
    len: u64,
    // 字段按声明顺序析构，先关闭描述符，再通知工作线程释放租约。
    _lease: Option<Lease>,
}

impl Source {
    fn new(file: File, lease: Option<Lease>) -> io::Result<Self> {
        let metadata = file.metadata()?;
        if !metadata.is_file() || metadata.len() == 0 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        Ok(Self {
            file,
            len: metadata.len(),
            _lease: lease,
        })
    }
}

impl RandomAccess for Source {
    fn len(&self) -> u64 {
        self.len
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        if offset
            .checked_add(buf.len() as u64)
            .is_none_or(|end| end > self.len)
        {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.file.read_exact_at(buf, offset)
    }
}
