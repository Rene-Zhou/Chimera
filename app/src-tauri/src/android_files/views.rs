//! 外部 VIEW 的确认只对本次 Activity 生命周期有效。配置重建不结束该生命周期。
//! 主线程只持有短锁，锁内不等待文件线程或触碰提供方。

use super::*;
use std::sync::Mutex;

pub(super) struct Views {
    queue: Arc<crate::OpenRequests>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    generation: u64,
    busy: bool,
    // 校验期间为 None。领取、过期或关闭均移除，因此迟到的校验不能复活请求。
    handles: HashMap<Handle, Option<BookId>>,
}

impl Views {
    pub(super) fn new(queue: Arc<crate::OpenRequests>) -> Arc<Self> {
        Arc::new(Self {
            queue,
            state: Mutex::default(),
        })
    }

    pub(super) fn begin(self: &Arc<Self>) -> Option<Import> {
        let mut state = self.state.lock().ok()?;
        if state.busy {
            self.queue.android_view(Err(ApiError::Busy));
            return None;
        }
        state.busy = true;
        Some(Import {
            views: self.clone(),
            generation: state.generation,
        })
    }

    pub(super) fn close(&self, host: &Host) {
        if let Ok(mut state) = self.state.lock() {
            state.generation = state.generation.wrapping_add(1);
            for (handle, _) in state.handles.drain() {
                self.queue.withdraw_android_view(&handle.path());
                host.abandon(&handle.path()); // 只投递，不等待。
            }
        }
    }

    pub(super) fn remove(&self, handle: &Handle) -> Option<BookId> {
        let mut state = self.state.lock().ok()?;
        self.queue.withdraw_android_view(&handle.path());
        state.handles.remove(handle).flatten()
    }
}

pub(super) struct Import {
    views: Arc<Views>,
    generation: u64,
}

pub(super) struct Staged {
    handle: Handle,
    file: File,
    deadline: Instant,
}

impl Import {
    pub(super) fn import(self, host: &Host, selection: Selection) {
        match self.stage(host, selection) {
            Ok(staged) => self.verify(host, staged),
            Err(error) => self.reject(error),
        }
    }

    pub(super) fn reject(&self, error: ApiError) {
        if let Ok(state) = self.views.state.lock()
            && state.generation == self.generation
            && error != ApiError::Cancelled
        {
            self.views.queue.android_view(Err(error));
        }
    }

    pub(super) fn stage(&self, host: &Host, selection: Selection) -> ApiResult<Staged> {
        let views = self.views.clone();
        let generation = self.generation;
        host.call(move |worker| {
            let current = || {
                let state = views.state.lock().map_err(|_| ApiError::Internal)?;
                if state.generation != generation {
                    return Err(ApiError::Cancelled);
                }
                Ok(state)
            };
            drop(current()?);
            let (handle, deadline) = worker.stage(selection, Origin::View(views.clone()))?;
            let result = current().and_then(|mut state| {
                state.handles.insert(handle.clone(), None);
                drop(state);
                worker.files.open(&handle.0)
            });
            match result {
                Ok(file) => Ok(Staged {
                    handle,
                    file,
                    deadline,
                }),
                Err(error) => {
                    worker.discard(&handle);
                    Err(error)
                }
            }
        })
    }

    pub(super) fn verify(self, host: &Host, staged: Staged) {
        // 只读私有副本。描述符独立持有，关闭或到期时可以立即删除目录项。
        let Staged {
            handle,
            file,
            deadline,
        } = staged;
        let result = (|| {
            let metadata = file.metadata()?;
            let source = Arc::new(Source::new(file, None)?);
            Ok(Book::from_source(handle.path(), metadata, source)?.id)
        })();
        // 发布和关闭使用同一把锁。包括校验失败在内，过期结果一律静默丢弃。
        if let Ok(mut state) = self.views.state.lock()
            && state.generation == self.generation
            && Instant::now() < deadline
            && let Some(entry) = state.handles.get_mut(&handle)
        {
            match result {
                Ok(id) => {
                    *entry = Some(id);
                    self.views.queue.android_view(Ok((handle.path(), deadline)));
                    return;
                }
                Err(error) => self.views.queue.android_view(Err(error)),
            }
        }
        host.abandon(&handle.path());
    }
}

impl Drop for Import {
    fn drop(&mut self) {
        if let Ok(mut state) = self.views.state.lock() {
            state.busy = false;
        }
    }
}
