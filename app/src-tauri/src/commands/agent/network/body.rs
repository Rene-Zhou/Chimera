//! HTTP/1 连接建立后，首次拉取正文才开始最后一次复核。磁盘、哈希、SQLite
//! 均留在阻塞线程。回到 poll_frame 时以同一把短锁验证见证并交付唯一一帧。
use super::*;
use bytes::Bytes;
use http_body::{Body, Frame, SizeHint};
use std::{
    pin::Pin,
    task::{Context, Poll, ready},
};

struct Verified {
    stamp: Arc<()>,
    grant: Arc<Grant>,
    owner: Option<Arc<Session>>,
}

pub(super) struct CheckedBody {
    state: AppState,
    request: Arc<Fetch>,
    epoch: Epoch,
    slot: Arc<Slot>,
    checking: Option<tokio::task::JoinHandle<ApiResult<Verified>>>,
    bytes: Option<Bytes>,
    retries: u8,
    stopped: Pin<Box<dyn Future<Output = ApiError> + Send + Sync>>,
}

impl CheckedBody {
    pub(super) fn new(state: AppState, request: Arc<Fetch>, epoch: Epoch, slot: Arc<Slot>) -> Self {
        let bytes = Some(Bytes::copy_from_slice(request.body.as_bytes()));
        Self {
            state,
            request,
            epoch,
            stopped: Box::pin({
                let worker = slot.clone();
                async move { worker.stopped().await }
            }),
            slot,
            retries: 0,
            checking: None,
            bytes,
        }
    }

    fn verify(&self) -> tokio::task::JoinHandle<ApiResult<Verified>> {
        let state = self.state.clone();
        let req = self.request.clone();
        let epoch = self.epoch;
        tokio::task::spawn_blocking(move || {
            let (stamp, grant) = {
                let reg = state
                    .sessions
                    .network
                    .0
                    .lock()
                    .map_err(|_| ApiError::Internal)?;
                (reg.policy.clone(), reg.grant(&req.grant)?.clone())
            };
            check_sources(&state, &req, &grant)?;
            let owner = grant.owner()?;
            reject_token(&state, &req.body)?;
            policy(&state, &req, epoch)?;
            #[cfg(test)]
            if let Some(wait) = state.agent.before_body.lock().unwrap().take() {
                wait();
            }
            Ok(Verified {
                stamp,
                grant,
                owner,
            })
        })
    }

    fn deliver(&mut self, cx: &mut Context<'_>) -> Poll<ApiResult<Frame<Bytes>>> {
        // 请求被终止时唤醒 hyper，不等待后台文件哈希结束。
        if let Poll::Ready(reason) = self.stopped.as_mut().poll(cx) {
            return Poll::Ready(Err(reason));
        }
        loop {
            if self.checking.is_none() {
                self.checking = Some(self.verify());
            }
            let task = self.checking.as_mut().ok_or(ApiError::Internal)?;
            let proof = ready!(Pin::new(task).poll(cx)).map_err(|_| ApiError::Internal)??;
            self.checking = None;
            // 锁序与关书相同。任何撤权先完成就不会交付。若仅有其他登记或配置
            // 被修改，则重做慢检查，不能让已排队的旧结果直接成为请求正文。
            let sessions = &self.state.sessions;
            let frame = sessions.while_registered(
                proof.grant.generation,
                proof.owner.as_deref(),
                || {
                    let reg = sessions.network.0.lock().map_err(|_| ApiError::Internal)?;
                    reg.check_epoch(self.epoch)?;
                    if !reg
                        .active
                        .get(&self.request.request_id)
                        .is_some_and(|s| Arc::ptr_eq(s, &self.slot))
                    {
                        return Err(ApiError::Cancelled);
                    }
                    if !Arc::ptr_eq(reg.grant(&self.request.grant)?, &proof.grant) {
                        return Err(ApiError::NotFound);
                    }
                    if !Arc::ptr_eq(&reg.policy, &proof.stamp) {
                        return Ok(None);
                    }
                    let frame = Frame::data(self.bytes.take().ok_or(ApiError::Internal)?);
                    self.slot
                        .delivery
                        .set(Ok(()))
                        .map_err(|_| ApiError::StreamError)?;
                    Ok(Some(frame))
                },
            )?;
            if let Some(frame) = frame {
                return Poll::Ready(Ok(frame));
            }
            // 容忍一次登记和紧随的配置更新。再有变化就拒绝，限制整批重哈希成本。
            if self.retries == 2 {
                return Poll::Ready(Err(ApiError::Busy));
            }
            self.retries += 1;
        }
    }
}
impl Body for CheckedBody {
    type Data = Bytes;
    type Error = ApiError;
    fn size_hint(&self) -> SizeHint {
        SizeHint::with_exact(self.bytes.as_ref().map_or(0, Bytes::len) as u64)
    }
    fn is_end_stream(&self) -> bool {
        self.bytes.is_none()
    }
    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<ApiResult<Frame<Bytes>>>> {
        if self.is_end_stream() {
            return Poll::Ready(None);
        }
        let result = ready!(self.deliver(cx));
        if let Err(reason) = result {
            self.bytes = None;
            let _ = self.slot.delivery.set(Err(reason));
        }
        Poll::Ready(Some(result))
    }
}
