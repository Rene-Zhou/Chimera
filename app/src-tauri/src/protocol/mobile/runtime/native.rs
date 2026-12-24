//! 固定父页与平台私有适配器共用的控制面。只在 mobile-reader-runtime 下编译。
use super::super::{Pending, Ticket};
use super::*;
use tauri::http::{Response, StatusCode};

#[cfg(target_os = "ios")]
pub(crate) mod ios;
#[cfg(any(chimera_mobile_reader, test))]
mod preflight;
#[cfg(test)]
mod tests;
mod wire;
#[cfg(test)]
mod wire_tests;

/// Swift 核对独立 world、主帧、视图和地址后检查一次。boot 不消费上行序号。
pub(crate) fn ios_boot(text: &str) -> bool {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Boot {
        r: u8,
        kind: String,
    }
    text.len() <= 128
        && serde_json::from_str::<MapOnly<Boot>>(text)
            .is_ok_and(|MapOnly(b)| b.r == 1 && b.kind == "boot")
}

/// 在原生视图线程同步交接。不可重入，异步通知须携带收到的 Binding。
pub(crate) trait Port {
    /// 接受或拒收本次操作。Hide、Apply 必须已生效，Rebind 失败时仍持旧身份。
    fn deliver(&mut self, binding: Binding, control: Control<'_>) -> ApiResult<()>;
    /// 由独立加载器按原始绑定提供实际主文档地址，不得用下行的目标代替。
    fn document_url(&self, binding: Binding) -> Option<&str>;
    /// 交给对应窗口，不依赖阅读视图。仅 DefaultBack 授权一次默认返回。
    fn system(&mut self, generation: u64, result: System);
    /// 使用同一单调时钟测量回执期限。
    fn now(&self) -> Instant {
        Instant::now()
    }
}

/// 仅供 Swift / Kotlin 私有适配。只有 text 是发给固定父页的原文。
/// Binding 与 Source 由 Rust 侧胶水保存，不进入 JSON。
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum Control<'a> {
    Init {
        prefix: &'a str,
        offline: &'static str,
        text: String,
        #[serde(skip)]
        source: Source,
    },
    Rebind {
        #[serde(skip)]
        source: Source,
    },
    Hide,
    Prepare {
        seq: u32,
        layout: Option<&'a Layout>,
    },
    Apply {
        seq: u32,
        layout: Option<&'a Layout>,
    },
    Post {
        text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        url: Option<&'a str>,
    },
    Destroy,
}

/// 实例的下行序号独立于布局 seq 和 Runtime 的上行序号。换文档或重载都不重置。
pub(crate) struct Native<P> {
    port: P,
    resources: Weak<Resources>,
    sent: u32,
    #[cfg(any(chimera_mobile_reader, test))]
    preflight: Option<preflight::Check>,
}

impl<P> Native<P> {
    /// 传给 Runtime::start。每个主窗口使用独立的原生端口。
    pub(crate) fn new(port: P) -> Self {
        Self {
            port,
            resources: Weak::new(),
            sent: 0,
            #[cfg(any(chimera_mobile_reader, test))]
            preflight: None,
        }
    }
}

impl<P: Port> Adapter for Native<P> {
    fn dispatch(&mut self, binding: Binding, id: &ReaderId, action: Action<'_>) -> ApiResult<()> {
        let op = match action {
            Action::Init { prefix, resources } => {
                self.sent = 1;
                self.resources = resources.clone();
                Control::Init {
                    prefix,
                    offline: crate::protocol::OFFLINE_SCRIPT,
                    text: wire::init(&id.bind, prefix)?,
                    source: Source { binding, resources },
                }
            }
            Action::Rebind => Control::Rebind {
                source: Source {
                    binding,
                    resources: self.resources.clone(),
                },
            },
            Action::Hide => Control::Hide,
            Action::Prepare { seq, layout } => Control::Prepare { seq, layout },
            Action::Apply { seq, layout } => Control::Apply { seq, layout },
            Action::Post(post) => {
                let seq = self
                    .sent
                    .checked_add(1)
                    .filter(|n| *n < i32::MAX as u32)
                    .ok_or(UNAVAILABLE)?;
                let url = if let Post::Load { url, .. } = &post {
                    Some(*url)
                } else {
                    None
                };
                let text = wire::post(id, seq, &post)?;
                self.port.deliver(binding, Control::Post { text, url })?;
                self.sent = seq;
                return Ok(());
            }
            Action::Destroy => Control::Destroy,
        };
        self.port.deliver(binding, op)
    }

    fn document_url(&self, binding: Binding) -> Option<&str> {
        self.port.document_url(binding)
    }
    fn system(&mut self, generation: u64, result: System) {
        self.port.system(generation, result)
    }
    fn now(&self) -> Instant {
        self.port.now()
    }
}

impl<P: Port> Runtime<Native<P>> {
    /// 原生加载器在视图线程记录实际文档等平台回调数据，供后续 document_url 复核。
    pub(crate) fn native_port(&mut self) -> &mut P {
        &mut self.adapter.port
    }

    /// 仅接收平台已核实的主帧或端口原文。传入回调捕获的身份，不取当前绑定替换。
    pub(crate) fn receive(&mut self, binding: Binding, text: &str) {
        let Some(v) = self
            .active
            .as_mut()
            .filter(|v| v.binding.instance == binding.instance)
        else {
            return;
        };
        let ios = self.reader.platform == Platform::Ios;
        let current = v.binding;
        if ios
            && (binding.generation != current.generation
                || (binding.document, binding.load) > (current.document, current.load))
        {
            return;
        }
        let Some((bind, seq, event)) = wire::decode(self.reader.platform, text) else {
            // 同一 WK 处理器可能在换绑后才收到 WebKit 排队的原文。重载时
            // 资源绑定先于窗口的 loading 推进，判断新旧必须用实际接受的绑定。
            if let Some(seq) =
                wire::oversized_stale_seq(self.reader.platform, text, binding, current, &v.id.bind)
            {
                v.consume_stale_seq(seq);
                return;
            }
            self.lost(binding);
            return;
        };
        if bind != v.id.bind {
            self.lost(binding);
            return;
        }
        // 显式旧回调只能消费所捕获文档自己的序号，不能冒充当前加载。
        if ios && binding != current {
            if let wire::Up::Parent { doc, load, .. } = event
                && (u64::from(doc), u64::from(load.unwrap_or(1)))
                    == (binding.document, binding.load)
            {
                v.consume_stale_seq(seq);
            }
            return;
        }
        match event {
            wire::Up::Attached => self.attached(binding, seq, 1),
            wire::Up::Parent { .. } if matches!(v.phase, Phase::Attaching(..)) => {
                self.lost(binding)
            }
            wire::Up::Parent { doc, load, event } => self.parent(binding, seq, doc, load, event),
        }
    }
}

/// 仅在 Init 或成功的 Rebind 时安装。每份副本都固定在原文档和原加载。
#[derive(Clone)]
pub(crate) struct Source {
    binding: Binding,
    resources: Weak<Resources>,
}

impl Source {
    /// 在本绑定内按递增编号提交。等待端可移到后台，流留给实际交付方。
    pub(crate) fn submit(
        &self,
        number: u64,
        method: &str,
        uri: &str,
        range: Option<&str>,
    ) -> Result<(Pending, Stream), StatusCode> {
        let pending = self
            .resources
            .upgrade()
            .ok_or(StatusCode::FORBIDDEN)?
            .submit(self.binding, number, method, uri, range)?;
        let stream = Stream {
            ticket: pending.ticket,
            resources: self.resources.clone(),
        };
        Ok((pending, stream))
    }
}

/// 只持原票据。停止任务或流关闭时丢弃即可释放，等待方不需要持锁。
pub(crate) struct Stream {
    ticket: Ticket,
    resources: Weak<Resources>,
}

impl Stream {
    /// 后台收到 ready 通知后复核并领取响应头。平台发送前再检查任务。
    pub(crate) fn claim_head(&self) -> Option<Response<()>> {
        self.resources.upgrade()?.claim_head(self.ticket)
    }
    /// Pending 时回后台限时等待。None 表示中断，只有 Ready(0) 是 EOF。
    pub(crate) fn read_chunk(&self, out: &mut [u8]) -> Option<std::task::Poll<usize>> {
        self.resources.upgrade()?.read_chunk(self.ticket, out)
    }
    /// 原生先摘除任务再取消。可与后台 wait_ready 并发。
    pub(crate) fn cancel(&self) {
        if let Some(resources) = self.resources.upgrade() {
            resources.cancel(self.ticket);
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        if let Some(resources) = self.resources.upgrade() {
            resources.release(self.ticket);
        }
    }
}

#[cfg(target_os = "android")]
pub(crate) mod android;
