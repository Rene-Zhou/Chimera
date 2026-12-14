//! 书库写入、检索占用和持久化的索引清理队列。

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, mpsc};
use std::time::Duration;

use chimera_index::BookIndex;
use chimera_locator::BookId;
use chimera_store::{Book, BookLocation, Store};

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
    revision: u64,
    books: HashMap<BookId, Change>,
    paths: HashMap<PathBuf, PathClaim>,
    // 只有一个清理线程。磁盘 I/O 期间只需拦住同 ID 的重新登记。
    cleaning: Option<BookId>,
}

// 同路径的按身份打开可以并发。后续打开不能抹掉移出、重加等主动操作留下的版本。
#[derive(Default)]
struct Change {
    modified: u64,
    opened: u64,
}

// 保留上一个不同 ID 的最后登记版本。B 占用路径后移出，再由 A 首次按 ID 打开，
// 并发打开 A 的标签只允许来自 B 登记之后的请求。
struct PathClaim {
    owner: BookId,
    latest: u64,
    previous_revision: u64,
}

/// 此次登记的来源。打开与重定位都可指定 ID，但只有后者可主动更换已登记路径。
pub(crate) enum Intent {
    Open(Option<BookId>),
    Add(Option<BookId>),
    CrossBook,
}

/// 在排队、解析路径、哈希和跨书查找之前获取的登记版本。
pub(crate) struct Registration {
    intent: Intent,
    revision: u64,
}

impl Registration {
    pub fn expected(&self) -> Option<&BookId> {
        match &self.intent {
            Intent::Open(id) | Intent::Add(id) => id.as_ref(),
            Intent::CrossBook => None,
        }
    }

    fn follows_identity(&self) -> bool {
        // 主动按路径打开也可能带历史 Locator。只有明确绑定 ID 的打开和跨书导航
        // 必须服从已有路径；重定位用 ID 校验文件，但允许主动改变路径和可见性。
        matches!(self.intent, Intent::Open(Some(_)) | Intent::CrossBook)
    }
}

/// 通过预检的登记。会话准备和等待索引清理之后仍须在提交时复核。
pub(crate) struct Prepared {
    request: Registration,
    book: Book,
    verified_path: Option<PathBuf>,
}

impl Activity {
    // 该路径最近一次被其他 ID 登记的版本；即使对方已移出或移走也保留。
    fn other_registration(&self, book: &Book) -> u64 {
        self.paths.get(&book.path).map_or(0, |claim| {
            if claim.owner == book.id {
                claim.previous_revision
            } else {
                claim.latest
            }
        })
    }

    fn validate(&self, request: &Registration, book: &Book) -> ApiResult<()> {
        if request.expected().is_some_and(|id| id != &book.id) {
            return Err(ApiError::InvalidInput);
        }
        // 哈希前可能既不知道 ID 也不知道规范路径。只比较本次实际命中的两个键。
        let changed = self.books.get(&book.id).is_some_and(|change| {
            change.modified > request.revision
                || (!request.follows_identity() && change.opened > request.revision)
        });
        if changed || self.other_registration(book) > request.revision {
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

    pub fn begin(&self, intent: Intent) -> ApiResult<Registration> {
        Ok(Registration {
            intent,
            revision: self.shared.lock()?.revision,
        })
    }

    pub fn prepare(&self, request: Registration, book: Book) -> ApiResult<Prepared> {
        self.shared.lock()?.validate(&request, &book)?;
        // 旧版导入可能保留了符号链接或非规范路径。文件系统访问放在两把锁之外，
        // 写事务内再核对原路径，不能用内容相同的另一份副本代替当前文件。
        let verified_path = if request.follows_identity() {
            match self.shared.store.book_location(&book.id)? {
                BookLocation::Unregistered => None,
                BookLocation::Hidden => return Err(ApiError::NotFound),
                BookLocation::Visible(path) => {
                    if path != book.path
                        && crate::book::local_file(&path).ok().as_ref() != Some(&book.path)
                    {
                        return Err(ApiError::NotFound);
                    }
                    Some(path)
                }
            }
        } else {
            None
        };
        Ok(Prepared {
            request,
            book,
            verified_path,
        })
    }

    #[cfg(test)]
    pub fn register(&self, book: Book) -> ApiResult<Book> {
        self.commit(self.prepare(self.begin(Intent::Add(None))?, book)?)
    }

    pub fn commit(&self, prepared: Prepared) -> ApiResult<Book> {
        let Prepared {
            request,
            book,
            verified_path,
        } = prepared;
        let mut activity = self
            .shared
            .finished
            .wait_while(self.shared.lock()?, |activity| {
                activity.cleaning.as_ref() == Some(&book.id)
            })
            .map_err(|_| ApiError::Internal)?;
        activity.validate(&request, &book)?;
        let revision = activity.revision.checked_add(1).ok_or(ApiError::Internal)?;
        let registration = if request.follows_identity() {
            self.shared
                .store
                .register_book_if_current(&book, verified_path.as_deref())?
                .ok_or(ApiError::NotFound)?
        } else {
            self.shared.store.register_book(&book)?
        };
        activity.revision = revision;
        let change = activity.books.entry(book.id.clone()).or_default();
        if request.follows_identity() {
            change.opened = revision;
        } else {
            change.modified = revision;
        }
        let previous_revision = activity.other_registration(&book);
        activity.paths.insert(
            book.path,
            PathClaim {
                owner: book.id,
                latest: revision,
                previous_revision,
            },
        );
        if !registration.replaced.is_empty() {
            for id in registration.replaced {
                activity.books.entry(id).or_default().modified = revision;
            }
            self.retry();
        }
        Ok(registration.book)
    }

    pub fn remove(&self, book: &BookId) -> ApiResult<()> {
        let mut activity = self.shared.lock()?;
        let revision = activity.revision.checked_add(1).ok_or(ApiError::Internal)?;
        self.shared.store.remove_from_library(book)?;
        activity.revision = revision;
        activity.books.entry(book.clone()).or_default().modified = revision;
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
            || !matches!(
                self.shared.store.book_location(id)?,
                BookLocation::Visible(_)
            )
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
