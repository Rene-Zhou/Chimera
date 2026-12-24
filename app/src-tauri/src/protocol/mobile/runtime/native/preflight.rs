//! 每代主窗口的隐藏预检。实例 0 永不签发资源，销毁确认后才装配命令。
use super::dispatch::{Dispatch, Task};
use super::*;

pub(super) struct Check {
    bind: Token,
    pub(super) generation: u64,
    dispatch: Dispatch,
    post: Box<dyn Fn(Task) -> ApiResult<()> + Send + Sync>,
    expires: Instant,
    verified: bool,
}

impl<P: Port> Runtime<Native<P>> {
    pub(super) fn preflight(
        &mut self,
        generation: u64,
        dispatch: Dispatch,
        post: impl Fn(Task) -> ApiResult<()> + Send + Sync + 'static,
    ) -> ApiResult<()> {
        if !dispatch.owns(&self.sessions)
            || dispatch.preflight_generation()? != generation
            || self.active.is_some()
            || self.adapter.preflight.is_some()
        {
            return Err(UNAVAILABLE);
        }
        let bind = Token(random_token()?);
        let origin = match self.reader.platform {
            Platform::Android => "http://chm.localhost",
            Platform::Ios => "chm://localhost",
        };
        let prefix = format!("{origin}/{}/{}/", "0".repeat(64), random_token()?);
        let text = wire::init(&bind, &prefix)?;
        let binding = Binding {
            generation,
            instance: 0,
            document: 1,
            load: 1,
        };
        self.adapter.preflight = Some(Check {
            bind,
            generation,
            dispatch,
            post: Box::new(post),
            expires: Instant::now() + 10 * SECOND,
            verified: false,
        });
        self.adapter.port.deliver(
            binding,
            Control::Init {
                prefix: &prefix,
                offline: crate::protocol::OFFLINE_SCRIPT,
                text,
                source: Source {
                    binding,
                    resources: Weak::new(),
                },
            },
        )
    }

    pub(super) fn checked(&mut self, b: Binding, raw: Option<&str>) -> ApiResult<()> {
        let check = self.adapter.preflight.as_mut().ok_or(UNAVAILABLE)?;
        if b.instance != 0 || b.generation != check.generation || b.document != 1 || b.load != 1 {
            return Err(UNAVAILABLE);
        }
        check.verified = !check.verified
            && raw.is_some_and(|text| {
                matches!(wire::decode(self.reader.platform, text),
                Some((bind, 1, wire::Up::Attached)) if bind == check.bind)
            });
        self.adapter.port.deliver(b, Control::Destroy)
    }

    pub(super) fn checked_removal(&mut self, b: Binding) -> ApiResult<()> {
        let check = self.adapter.preflight.take().ok_or(UNAVAILABLE)?;
        if !check.verified
            || b.instance != 0
            || b.generation != check.generation
            || b.document != 1
            || b.load != 1
            || Instant::now() >= check.expires
        {
            return Err(UNAVAILABLE);
        }
        check.dispatch.ready(self, b.generation, check.post)
    }
}
