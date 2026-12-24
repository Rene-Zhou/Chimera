//! 书库写入、检索占用和持久化的索引清理队列。

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak, mpsc};
use std::time::Duration;

use chimera_index::BookIndex;
use chimera_locator::BookId;
use chimera_store::{Book, BookLocation, LibraryRevision, RegistrationKind, Store};

use crate::protocol::{Session, Sessions};
use crate::{ApiError, ApiResult};

#[cfg(test)]
mod tests;

#[derive(Clone)]
pub(crate) struct Library {
    shared: Arc<Shared>,
    wake: Option<mpsc::SyncSender<()>>,
    #[cfg(any(target_os = "android", all(test, unix)))]
    files: Option<crate::android_files::Host>,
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
    // 不延长会话或文件的生命周期。仅持有仍待提交的预载会话，下一次预载时清除已释放项。
    previews: Vec<(Weak<Session>, LibraryRevision)>,
    // 只有一个清理线程。磁盘 I/O 期间只需拦住同 ID 的重新登记。
    cleaning: Option<BookId>,
}

/// 此次登记的来源。打开与重定位都可指定 ID，但只有后者可主动更换已登记路径。
pub(crate) enum Intent {
    Open(Option<BookId>),
    Preview(BookId),
    Add(Option<BookId>),
    CrossBook,
}

/// 在排队、解析路径、哈希和跨书查找之前获取的登记版本。
pub(crate) struct Registration {
    intent: Intent,
    revision: LibraryRevision,
}

impl Registration {
    pub fn expected(&self) -> Option<&BookId> {
        match &self.intent {
            Intent::Open(id) | Intent::Add(id) => id.as_ref(),
            Intent::Preview(id) => Some(id),
            Intent::CrossBook => None,
        }
    }

    pub fn is_preview(&self) -> bool {
        matches!(self.intent, Intent::Preview(_))
    }

    fn follows_identity(&self) -> bool {
        // 主动按路径打开也可能带历史 Locator。只有明确绑定 ID 的打开和跨书导航
        // 必须服从已有路径；重定位用 ID 校验文件，但允许主动改变路径和可见性。
        matches!(
            self.intent,
            Intent::Open(Some(_)) | Intent::Preview(_) | Intent::CrossBook
        )
    }
}

/// 通过预检的登记。会话准备和等待索引清理之后仍须在提交时复核。
pub(crate) struct Prepared {
    request: Registration,
    book: Book,
    verified_path: Option<PathBuf>,
}

// 搜索从取快照时就占用相关书（包括尚未轮到的书），直至工作线程实际退出。
// 前端取消和会话撤销均可能早于最后一次发布，不能据此提前释放。
pub(crate) struct IndexUse {
    library: Library,
    books: Vec<BookId>,
    #[cfg(any(target_os = "android", all(test, unix)))]
    sources: Option<crate::android_files::Lease>,
}

impl IndexUse {
    pub(crate) fn open(&self, saved: &Book) -> ApiResult<crate::book::Book> {
        #[cfg(any(target_os = "android", all(test, unix)))]
        if let Some(sources) = &self.sources {
            return sources.open(saved);
        }
        crate::book::Book::open(&saved.path)
    }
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
            #[cfg(any(target_os = "android", all(test, unix)))]
            files: None,
        }
    }

    #[cfg(any(target_os = "android", all(test, unix)))]
    pub(crate) fn with_android_files(mut self, files: crate::android_files::Host) -> Self {
        self.files = Some(files);
        self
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
        let revision = self.shared.store.library_revision()?;
        // 旧连接的重复归属可能刚在读取版本时被修复，后续登记不一定会成功。
        self.retry();
        Ok(Registration { intent, revision })
    }

    pub fn prepare(&self, request: Registration, book: Book) -> ApiResult<Prepared> {
        if request.expected().is_some_and(|id| id != &book.id) {
            return Err(ApiError::InvalidInput);
        }
        if !self
            .shared
            .store
            .registration_current(request.revision, &book)?
        {
            return Err(ApiError::NotFound);
        }
        // 旧版导入可能保留了符号链接或非规范路径。文件系统访问放在两把锁之外，
        // 写事务内再核对原路径，不能用内容相同的另一份副本代替当前文件。
        let verified_path = if matches!(request.intent, Intent::Add(_)) {
            None
        } else {
            match self.shared.store.book_location(&book.id)? {
                BookLocation::Unregistered if !request.is_preview() => None,
                BookLocation::Visible(path)
                    if path == book.path
                        || crate::book::local_file(&path).ok().as_ref() == Some(&book.path) =>
                {
                    Some(path)
                }
                _ if request.follows_identity() => return Err(ApiError::NotFound),
                _ => None,
            }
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
        self.commit_with_toc(prepared, None, None)
    }

    pub fn commit_with_toc(
        &self,
        prepared: Prepared,
        expanded: Option<&[u32]>,
        session: Option<&Arc<Session>>,
    ) -> ApiResult<Book> {
        // 只有未创建会话的主动添加，以及直接登记会话的独立测试宿主走此入口。
        #[cfg(not(test))]
        if session.is_some() {
            return Err(ApiError::Internal);
        }
        self.commit_checked(prepared, expanded, session, None)
    }

    pub(crate) fn commit_open(
        &self,
        prepared: Prepared,
        expanded: Option<&[u32]>,
        opening: &crate::protocol::Opening<'_>,
    ) -> ApiResult<Book> {
        self.commit_checked(prepared, expanded, Some(opening.session), Some(opening))
    }

    fn commit_checked(
        &self,
        prepared: Prepared,
        expanded: Option<&[u32]>,
        session: Option<&Arc<Session>>,
        opening: Option<&crate::protocol::Opening<'_>>,
    ) -> ApiResult<Book> {
        let Prepared {
            request,
            book,
            verified_path,
        } = prepared;
        let preview = if request.is_preview() {
            Some(Arc::downgrade(session.ok_or(ApiError::Internal)?))
        } else {
            None
        };
        let mut activity = self.wait_for_cleanup(&book.id)?;
        let sessions = &self.shared.sessions;
        if let Some(opening) = opening {
            sessions.check_open(opening)?;
        }
        let kind = match request.intent {
            Intent::Add(_) => RegistrationKind::Add,
            Intent::Open(None) => RegistrationKind::Open(verified_path.as_deref()),
            Intent::Open(Some(_)) | Intent::Preview(_) | Intent::CrossBook => {
                RegistrationKind::Follow(verified_path.as_deref())
            }
        };
        #[cfg(any(target_os = "android", all(test, unix)))]
        if let Some(files) = &self.files {
            files.commit(&book.path)?;
        }
        // 文件线程可能在原生提交时阻塞。返回后重新授权，失效时已提交的
        // 孤立句柄由文件服务在读取租约释放时对账，不能再把它写入书库。
        let registration = sessions.commit_open(opening, || {
            self.shared
                .store
                .register_book_since(request.revision, &book, kind, expanded)?
                .ok_or(ApiError::NotFound)
        })?;
        #[cfg(any(target_os = "android", all(test, unix)))]
        if let Some(files) = &self.files {
            files.collect();
        }
        if let Some(session) = preview {
            activity
                .previews
                .retain(|(session, _)| session.strong_count() > 0);
            activity.previews.push((session, request.revision));
        }
        // 主动添加和按新路径打开也会替换同一 ID 的登记。兼容打开不撤销同书同址的请求。
        let rebound = matches!(kind, RegistrationKind::Add | RegistrationKind::Open(None));
        sessions.network.cancel_books(
            registration
                .replaced
                .iter()
                .chain(rebound.then_some(&registration.book.id)),
        );
        if !registration.replaced.is_empty() {
            self.retry();
        }
        Ok(registration.book)
    }

    // 与清理、检索一致，先取活动锁再检查会话。会话撤销与首次提交互斥，
    // 并发请求只允许一次成功；写入回滚后原会话仍可重试。
    pub fn consume_preview(
        &self,
        token: &str,
        book: &BookId,
        write: impl FnOnce(LibraryRevision, &Path) -> ApiResult<()>,
    ) -> ApiResult<()> {
        let mut activity = self.shared.lock()?;
        let sessions = &self.shared.sessions;
        let generation = sessions.generation()?;
        let session = sessions.get(token)?;
        if &session.book.id != book {
            return Err(ApiError::InvalidInput);
        }
        sessions.while_current(generation, Some(&session), || {
            let index = activity
                .previews
                .iter()
                .position(|(pending, _)| std::ptr::eq(pending.as_ptr(), Arc::as_ptr(&session)))
                .ok_or(ApiError::InvalidInput)?;
            write(activity.previews[index].1, &session.book.file)?;
            activity.previews.swap_remove(index);
            Ok(())
        })
    }

    pub fn remove(&self, book: &BookId) -> ApiResult<()> {
        let _activity = self.shared.lock()?;
        self.shared.store.remove_from_library(book)?;
        self.shared.sessions.network.cancel_book(book);
        #[cfg(any(target_os = "android", all(test, unix)))]
        if let Some(files) = &self.files {
            files.collect();
        }
        self.retry();
        Ok(())
    }

    fn wait_for_cleanup(&self, id: &BookId) -> ApiResult<MutexGuard<'_, Activity>> {
        self.shared
            .finished
            .wait_while(self.shared.lock()?, |activity| {
                activity.cleaning.as_ref() == Some(id)
            })
            .map_err(|_| ApiError::Internal)
    }

    // 导入可能恢复因重复归属暂时隐藏的书。哈希后只占用该 ID，直到整批提交或回滚。
    pub fn importing(&self, id: &BookId) -> ApiResult<IndexUse> {
        let mut activity = self.wait_for_cleanup(id)?;
        Ok(self.reserve(&mut activity, vec![id.clone()]))
    }

    fn reserve(&self, activity: &mut Activity, books: Vec<BookId>) -> IndexUse {
        for id in &books {
            *activity.users.entry(id.clone()).or_default() += 1;
        }
        IndexUse {
            library: self.clone(),
            books,
            #[cfg(any(target_os = "android", all(test, unix)))]
            sources: None,
        }
    }

    pub(crate) fn search_revision(&self) -> ApiResult<LibraryRevision> {
        Ok(self.shared.store.library_revision()?)
    }

    pub fn snapshot(&self) -> ApiResult<(Vec<Book>, IndexUse)> {
        let mut activity = self.shared.lock()?;
        let books = self.shared.store.books()?;
        #[cfg(any(target_os = "android", all(test, unix)))]
        let sources = self
            .files
            .as_ref()
            .map(|files| files.snapshot(&books))
            .transpose()?;
        let usage = self.reserve(&mut activity, books.iter().map(|b| b.id.clone()).collect());
        #[cfg(any(target_os = "android", all(test, unix)))]
        let usage = {
            let mut usage = usage;
            usage.sources = sources;
            usage
        };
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
