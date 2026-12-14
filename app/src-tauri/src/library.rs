//! 书库写入、检索占用和持久化的索引清理队列。

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, mpsc};
use std::time::Duration;

use chimera_index::BookIndex;
use chimera_locator::BookId;
use chimera_store::{Book, Store};

use crate::protocol::{Session, Sessions};
use crate::{ApiError, ApiResult};

#[cfg(test)]
mod tests;

#[derive(Clone)]
pub(crate) struct Library {
    shared: Arc<Shared>,
    wake: Option<mpsc::SyncSender<()>>,
}

struct Shared {
    root: PathBuf,
    store: Arc<Store>,
    sessions: Arc<Sessions>,
    activity: Mutex<Activity>,
    finished: Condvar,
}

#[derive(Default)]
struct Activity {
    users: HashMap<BookId, usize>,
    changes: HashMap<BookId, Change>,
    // 只有一个清理线程。磁盘 I/O 期间只需拦住同 ID 的重新登记。
    cleaning: Option<BookId>,
}

// 只跟踪本次运行发生的变更。没有记录时允许首次按 ID 打开（包括旧版导入路径）。
// 每次主动登记和移出都换代，即使移出后又加回相同路径，旧请求也不能更新最近阅读。
#[derive(Default)]
struct Change {
    revision: u64,
    path: Option<PathBuf>,
}

pub(crate) struct ExpectedOpen {
    pub id: BookId,
    revision: u64,
}

impl Activity {
    fn changed(&mut self, id: BookId, path: Option<PathBuf>) {
        let change = self.changes.entry(id).or_default();
        change.revision = change.revision.wrapping_add(1);
        change.path = path;
    }

    fn validate(&self, request: &ExpectedOpen, book: &Book) -> ApiResult<()> {
        if request.id != book.id {
            return Err(ApiError::InvalidInput);
        }
        if let Some(change) = self.changes.get(&book.id)
            && (change.revision != request.revision || change.path.as_ref() != Some(&book.path))
        {
            return Err(ApiError::NotFound);
        }
        Ok(())
    }
}

// 搜索从取快照时就占用相关书（包括尚未轮到的书），直至工作线程实际退出。
// 前端取消和会话撤销均可能早于最后一次发布，不能据此提前释放。
pub(crate) struct IndexUse {
    library: Library,
    books: Vec<BookId>,
}

impl Drop for IndexUse {
    fn drop(&mut self) {
        if let Ok(mut activity) = self.library.shared.lock() {
            for id in &self.books {
                if let Some(count) = activity.users.get_mut(id) {
                    *count -= 1;
                    if *count == 0 {
                        activity.users.remove(id);
                    }
                }
            }
        }
        self.library.retry();
    }
}

impl Library {
    pub fn new(store: Arc<Store>, sessions: Arc<Sessions>, root: PathBuf) -> Self {
        Self {
            shared: Arc::new(Shared {
                root,
                store,
                sessions,
                activity: Mutex::default(),
                finished: Condvar::new(),
            }),
            wake: None,
        }
    }

    pub fn start(store: Arc<Store>, sessions: Arc<Sessions>, root: PathBuf) -> io::Result<Self> {
        let mut library = Self::new(store, sessions, root);
        let (tx, rx) = mpsc::sync_channel(1);
        let shared = library.shared.clone();
        std::thread::Builder::new()
            .name("chimera-cleanup".into())
            .spawn(move || {
                // 唤醒通知可以合并，待办以数据库为准，启动时也要恢复上次未完成的操作。
                let mut delay = Duration::from_millis(250);
                loop {
                    let pending = shared.sweep().unwrap_or(true);
                    if pending {
                        match rx.recv_timeout(delay) {
                            Err(mpsc::RecvTimeoutError::Disconnected) => break,
                            Err(mpsc::RecvTimeoutError::Timeout) => {
                                delay = (delay * 2).min(Duration::from_secs(30));
                                continue;
                            }
                            Ok(()) => {}
                        }
                    } else if rx.recv().is_err() {
                        break;
                    }
                    delay = Duration::from_millis(250);
                }
            })?;
        library.wake = Some(tx);
        Ok(library)
    }

    pub fn root(&self) -> &Path {
        &self.shared.root
    }

    pub fn retry(&self) {
        if let Some(wake) = &self.wake {
            let _ = wake.try_send(());
        }
    }

    pub fn begin_open(&self, id: BookId) -> ApiResult<ExpectedOpen> {
        let revision = self
            .shared
            .lock()?
            .changes
            .get(&id)
            .map_or(0, |c| c.revision);
        Ok(ExpectedOpen { id, revision })
    }

    pub fn register(&self, book: Book) -> ApiResult<Book> {
        self.register_open(book, None)
    }

    pub fn validate_open(&self, request: &ExpectedOpen, book: &Book) -> ApiResult<()> {
        self.shared.lock()?.validate(request, book)
    }

    pub fn register_open(&self, book: Book, expected: Option<&ExpectedOpen>) -> ApiResult<Book> {
        let mut activity = self
            .shared
            .finished
            .wait_while(self.shared.lock()?, |activity| {
                activity.cleaning.as_ref() == Some(&book.id)
            })
            .map_err(|_| ApiError::Internal)?;
        if let Some(request) = expected {
            activity.validate(request, &book)?;
        }
        let registration = self.shared.store.register_book(&book)?;
        if expected.is_some() {
            // 同一路径的并发标签打开不互相作废。
            activity.changes.entry(book.id).or_default().path = Some(book.path);
        } else {
            activity.changed(book.id, Some(book.path));
        }
        if !registration.replaced.is_empty() {
            for id in registration.replaced {
                activity.changed(id, None);
            }
            self.retry();
        }
        Ok(registration.book)
    }

    pub fn remove(&self, book: &BookId) -> ApiResult<()> {
        let mut activity = self.shared.lock()?;
        self.shared.store.remove_from_library(book)?;
        activity.changed(book.clone(), None);
        self.retry();
        Ok(())
    }

    fn reserve(&self, activity: &mut Activity, books: Vec<BookId>) -> IndexUse {
        for id in &books {
            *activity.users.entry(id.clone()).or_default() += 1;
        }
        IndexUse {
            library: self.clone(),
            books,
        }
    }

    pub fn snapshot(&self) -> ApiResult<(Vec<Book>, IndexUse)> {
        let mut activity = self.shared.lock()?;
        let books = self.shared.store.books()?;
        let usage = self.reserve(&mut activity, books.iter().map(|b| b.id.clone()).collect());
        Ok((books, usage))
    }

    pub fn session(&self, token: &str) -> ApiResult<(Arc<Session>, IndexUse)> {
        let mut activity = self.shared.lock()?;
        let session = self.shared.sessions.get(token)?;
        let usage = self.reserve(&mut activity, vec![session.book.id.clone()]);
        Ok((session, usage))
    }

    pub fn warming(&self, id: &BookId) -> ApiResult<Option<IndexUse>> {
        let mut activity = self.shared.lock()?;
        if self.shared.sessions.book(id)?.is_none()
            || !self.shared.store.books()?.iter().any(|b| &b.id == id)
        {
            return Ok(None);
        }
        Ok(Some(self.reserve(&mut activity, vec![id.clone()])))
    }
}

impl Shared {
    fn lock(&self) -> ApiResult<MutexGuard<'_, Activity>> {
        self.activity.lock().map_err(|_| ApiError::Internal)
    }

    fn sweep(&self) -> ApiResult<bool> {
        self.sweep_with(BookIndex::remove_cached)
    }

    fn sweep_with(
        &self,
        remove: impl Fn(&Path, &BookId) -> Result<(), chimera_index::IndexError>,
    ) -> ApiResult<bool> {
        let mut pending = false;
        for id in self.store.pending_index_cleanup()? {
            let mut activity = self.lock()?;
            if activity.users.contains_key(&id) || self.sessions.book(&id)?.is_some() {
                pending = true;
                continue;
            }
            // 队列快照可能已过期。登记和复核共用同一把锁；清理完成前，同 ID
            // 不能再次登记，因而确认旧请求也不会覆盖下一次移出的标志。
            if !self.store.pending_index_cleanup()?.contains(&id) {
                continue;
            }
            activity.cleaning = Some(id.clone());
            drop(activity);
            if remove(&self.root, &id).is_err() || self.store.finish_index_cleanup(&id).is_err() {
                pending = true;
            }
            self.lock()?.cleaning = None;
            self.finished.notify_all();
        }
        Ok(pending)
    }
}
