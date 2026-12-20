//! 文档交付、端口回执与卸载中独立的 load 游标。
use super::*;

struct Initial {
    theme: Theme,
    background: String,
    reveal: Option<Reveal>,
}

#[derive(PartialEq, Eq)]
enum Location {
    None,
    Pending(Serial),
    Found,
    Missing,
}

pub(super) struct Document {
    pub(super) target: PageTarget,
    initial: Option<Initial>,
    pub(super) delivery: DocumentDelivery,
    pub(super) loading: bool,
    pub(super) navigating: bool,
    seen_load: bool,
    content_ready: bool,
    pub(super) ready: bool,
    confirmed: bool,
    // 父页每次加载只揭页一次。它可能已用之前的主题完成这一步。
    parent_show: Option<ReaderState>,
    theme: Serial,
    pending_themes: Vec<Serial>,
    applied: Option<Serial>,
    location: Location,
    find: Option<Serial>,
    reveal: Option<Serial>,
    pub(super) ready_by: Option<Instant>,
    theme_by: Option<Instant>,
    confirm_by: Option<Instant>,
    shown_by: Option<Instant>,
}

fn color(value: &str) -> bool {
    value.len() == 7
        && value.starts_with('#')
        && value.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
}

fn valid_theme(theme: &Theme, paper: &str) -> bool {
    color(paper)
        && theme.css.encode_utf16().count() <= 512 * 1024
        && theme
            .remap
            .as_ref()
            .is_none_or(|r| color(&r.ink) && color(&r.paper) && color(&r.link))
}

impl Document {
    pub(super) fn trim_memory(&mut self, phase: &Phase) {
        // 卸载或等待移除确认时不会再发 load 或应用主题。取位仍需保留原页面目标。
        if matches!(phase, Phase::Unloading(_) | Phase::Destroying(_)) {
            self.initial = None;
            self.pending_themes.clear();
        }
        self.pending_themes.shrink_to_fit();
    }

    pub(super) fn reserve(
        page: ReaderPage,
        session: &Session,
        sessions: &Sessions,
    ) -> ApiResult<Self> {
        if !valid_theme(&page.theme, &page.background)
            || sessions.query_has_token(page.query.as_deref().unwrap_or_default())?
        {
            return Err(ApiError::InvalidInput);
        }
        let target = page.target(session)?;
        let l = page.locator;
        // 复用 v1 的 UTF-16 长度、字段及进度检查，原生定位载荷没有 book。
        let locator = MapOnly(PageLocatorFields {
            path: l.path,
            css: l.css,
            fragment: l.fragment,
            quote: l.quote,
            progress: l.progress.map(f64::from),
        });
        let locator: PageLocator = serde_json::from_value(
            serde_json::to_value(locator).map_err(|_| ApiError::InvalidInput)?,
        )
        .map_err(|_| ApiError::InvalidInput)?;
        let reveal = page.reveal.map(|r| Reveal {
            request_id: r.request_id,
            highlight: r.highlight,
            locator,
        });
        Ok(Self {
            target,
            theme: page.theme.request_id,
            pending_themes: vec![page.theme.request_id],
            location: reveal
                .as_ref()
                .map_or(Location::None, |r| Location::Pending(r.request_id)),
            initial: Some(Initial {
                theme: page.theme,
                background: page.background,
                reveal,
            }),
            delivery: DocumentDelivery::Reserved,
            loading: false,
            navigating: false,
            seen_load: false,
            content_ready: false,
            ready: false,
            confirmed: false,
            parent_show: None,
            applied: None,
            find: None,
            reveal: None,
            ready_by: None,
            theme_by: None,
            confirm_by: None,
            shown_by: None,
        })
    }

    pub(super) fn expired(&self, now: Instant) -> bool {
        [self.ready_by, self.theme_by, self.confirm_by, self.shown_by]
            .into_iter()
            .flatten()
            .any(|end| now >= end)
    }

    fn reset_for_reload(&mut self, now: Instant) {
        self.navigating = false;
        self.content_ready = false;
        self.ready = false;
        self.confirmed = false;
        self.parent_show = None;
        self.pending_themes.clear();
        self.pending_themes.push(self.theme);
        self.applied = None;
        self.location = Location::None;
        self.find = None;
        self.reveal = None;
        self.ready_by = Some(now + Duration::from_secs(15));
        self.theme_by = None;
        self.confirm_by = None;
        self.shown_by = None;
    }

    pub(super) fn can_show(&self) -> bool {
        self.parent_show.is_some() && self.applied == Some(self.theme)
    }

    fn await_shown(&mut self, now: Instant) {
        if self.ready
            && self.confirmed
            && self.applied == Some(self.theme)
            && self.parent_show.is_none()
        {
            // 初始定位的 3 秒期限由父页判定。另留一秒收取 shown / degraded。
            self.shown_by = Some(now + Duration::from_secs(4));
        }
    }

    fn allow_message(&mut self, message: &ToContent) -> ApiResult<()> {
        if !self.ready {
            return Err(ApiError::InvalidInput);
        }
        match message {
            ToContent::Find {
                request_id, query, ..
            } if query.encode_utf16().count() <= 4096 => {
                self.find = Some(*request_id);
            }
            ToContent::Reveal {
                request_id,
                locator,
                ..
            } if locator.0.path == self.target.path
                && self.location != Location::Pending(*request_id) =>
            {
                self.reveal = Some(*request_id);
            }
            ToContent::RequestPosition {} => {}
            _ => return Err(ApiError::InvalidInput),
        }
        Ok(())
    }

    // false 表示无需转交的迟到回执。目标或关键顺序不确定时撤销整份视图。
    fn content(
        &mut self,
        message: &FromContent,
        actual: Option<&str>,
        now: Instant,
    ) -> ApiResult<bool> {
        match message {
            FromContent::Ready {
                path,
                query,
                title,
                headings,
            } => {
                if !self.loading
                    || self.content_ready
                    || actual != Some(&self.target.url)
                    || path != &self.target.path
                    || query != &self.target.query
                    || title.encode_utf16().count() > 512
                    || headings.len() > 2000
                    || headings
                        .iter()
                        .any(|h| h.0.text.encode_utf16().count() > 256)
                {
                    return Err(UNAVAILABLE);
                }
                self.content_ready = true;
            }
            _ if !self.ready => return Ok(false),
            FromContent::ThemeApplied { request_id, .. } => {
                // 只承认当前加载实际下发过的编号。旧确认能解释在途的揭页和初始
                // 定位结果，不能替代最新确认、取消其期限或作为最新配色上报。
                let Ok(index) = self.pending_themes.binary_search(request_id) else {
                    return Ok(false);
                };
                self.pending_themes.drain(..=index);
                self.applied = Some(*request_id);
                if *request_id != self.theme {
                    return Ok(false);
                }
                self.theme_by = None;
                self.await_shown(now);
            }
            FromContent::RevealResult {
                request_id, found, ..
            } => {
                if self.location == Location::Pending(*request_id)
                    && self.confirmed
                    && self.applied.is_some()
                {
                    self.location = if *found {
                        Location::Found
                    } else {
                        Location::Missing
                    };
                } else if self.reveal == Some(*request_id) {
                    self.reveal = None;
                } else {
                    return Ok(false);
                }
            }
            FromContent::FindResult {
                request_id,
                index,
                total,
            } => {
                if self.find != Some(*request_id) || index > total || *total > 100_000 {
                    return Ok(false);
                }
                self.find = None;
            }
            FromContent::Position { locator } => return Ok(locator.0.path == self.target.path),
            FromContent::Selection { text, locator } => {
                return Ok(text.encode_utf16().count() <= 16384
                    && locator
                        .as_ref()
                        .is_none_or(|l| l.0.path == self.target.path));
            }
            FromContent::Key { key, .. } => {
                return Ok((1..=32).contains(&key.encode_utf16().count()));
            }
            FromContent::Navigate { href, .. } => {
                return Ok((1..=crate::MAX_LINK + 512).contains(&href.encode_utf16().count()));
            }
            _ => {}
        }
        Ok(true)
    }

    fn state(&mut self, state: &ReaderState, first: bool, now: Instant) -> ApiResult<()> {
        let via_matches = |via: &Via| matches!(via, Via::Target) == first;
        match state {
            ReaderState::Ready { r#match }
                if self.content_ready && !self.ready && first == *r#match =>
            {
                self.ready = true;
                self.ready_by = None;
                self.confirmed = first;
                self.theme_by = Some(now + Duration::from_secs(5));
                if !first {
                    self.confirm_by = Some(now + Duration::from_secs(10));
                }
                return Ok(());
            }
            ReaderState::Shown { via, reveal }
                if via_matches(via)
                    && matches!(
                        (&self.location, reveal),
                        (Location::None, Shown::None) | (Location::Found, Shown::Found)
                    ) => {}
            ReaderState::Degraded { via, reveal }
                if via_matches(via)
                    && matches!(
                        (&self.location, reveal),
                        (Location::Pending(_), Degraded::Timeout)
                            | (Location::Missing, Degraded::NotFound)
                    ) => {}
            _ => return Err(UNAVAILABLE),
        }
        if !self.ready || !self.confirmed || self.applied.is_none() || self.parent_show.is_some() {
            return Err(UNAVAILABLE);
        }
        self.parent_show = Some(*state);
        self.shown_by = None;
        self.location = Location::None;
        Ok(())
    }
}

impl Active {
    // 资源表已经换绑。原生拒收时撤销新资源，保留原生仍持有的身份用于销毁。
    fn rebind(
        &mut self,
        adapter: &mut impl Adapter,
        reader: &Reader,
        binding: Binding,
        next: &ReaderId,
    ) -> ApiResult<()> {
        if adapter.dispatch(binding, next, Action::Rebind).is_err() {
            reader.unbind(binding);
            return Err(UNAVAILABLE);
        }
        self.binding = binding;
        Ok(())
    }

    pub(super) fn change(
        &mut self,
        adapter: &mut impl Adapter,
        reader: &Reader,
        sessions: &Sessions,
        focused: bool,
        seq: Serial,
        change: Change,
    ) -> ApiResult<()> {
        let now = adapter.now();
        if self.document.navigating
            || (self.document.initial.is_some() && !matches!(change, Change::Layout { .. }))
        {
            return Err(ApiError::InvalidInput);
        }
        match change {
            Change::Load { page } => {
                if page.theme.request_id <= self.document.theme {
                    return Err(ApiError::InvalidInput);
                }
                let doc = Serial::try_from(self.id.doc.0 + 1).map_err(|_| UNAVAILABLE)?;
                let document = Document::reserve(page, &self.session, sessions)?;
                self.hide(adapter)?;
                reader.accepting(self.binding, false)?;
                let binding = reader.replace_document(self.binding)?;
                let next = ReaderId {
                    doc,
                    load: Serial(1),
                    bind: self.id.bind.clone(),
                };
                self.rebind(adapter, reader, binding, &next)?;
                self.id = next;
                self.queue = Queue::default();
                self.document = document;
                Ok(())
            }
            Change::Layout { layout } => {
                if let Some(value) = &layout
                    && (!value.valid()
                        || (value.visible && (!focused || !self.document.can_show())))
                {
                    return Err(ApiError::InvalidInput);
                }
                // 连续测量不能不断推迟首次未确认的期限。
                let deadline = self.placement.as_ref().map_or(now + SECOND, |p| p.deadline);
                self.hide(adapter)?;
                self.queue.invalidate_layout(true);
                self.send(
                    adapter,
                    Action::Prepare {
                        seq: seq.0,
                        layout: layout.as_ref(),
                    },
                )?;
                self.placement = Some(Placement {
                    seq,
                    layout,
                    deadline,
                });
                Ok(())
            }
            Change::Theme { theme, background } => {
                if !valid_theme(&theme, &background) || theme.request_id <= self.document.theme {
                    return Err(ApiError::InvalidInput);
                }
                // 同一加载可以连续换色，按在途上限反压，不能用编号范围猜测曾发出的主题。
                if self.document.pending_themes.len() >= 128 {
                    return Err(ApiError::Busy);
                }
                if self
                    .placement
                    .as_ref()
                    .and_then(|p| p.layout.as_ref())
                    .is_some_and(|l| l.visible)
                {
                    self.hide(adapter)?;
                }
                self.send(
                    adapter,
                    Action::Post(Post::Theme {
                        theme: &theme,
                        background: &background,
                    }),
                )?;
                self.document.theme = theme.request_id;
                self.document.pending_themes.push(theme.request_id);
                self.document.shown_by = None;
                if self.document.ready {
                    self.document.theme_by = Some(now + Duration::from_secs(5));
                }
                Ok(())
            }
            Change::Confirm {} => {
                if !self.document.ready || self.document.confirmed || self.id.load.0 == 1 {
                    return Err(ApiError::InvalidInput);
                }
                if adapter.document_url(self.binding) != Some(&self.document.target.url) {
                    return Err(UNAVAILABLE);
                }
                self.send(adapter, Action::Post(Post::Confirm {}))?;
                self.document.confirmed = true;
                self.document.confirm_by = None;
                self.document.await_shown(now);
                Ok(())
            }
            Change::Content { message } => {
                self.document.allow_message(&message)?;
                self.send(adapter, Action::Post(Post::Content { message: &message }))
            }
        }
    }

    pub(super) fn apply(&mut self, adapter: &mut impl Adapter, reader: &Reader) -> ApiResult<()> {
        let p = self.placement.take().ok_or(UNAVAILABLE)?;
        let visible = p.layout.as_ref().is_some_and(|l| l.visible);
        if visible
            && (!self.document.can_show()
                || adapter.document_url(self.binding) != Some(&self.document.target.url))
        {
            return Err(UNAVAILABLE);
        }
        self.send(
            adapter,
            Action::Apply {
                seq: p.seq.0,
                layout: p.layout.as_ref(),
            },
        )?;
        if p.layout.is_some()
            && !visible
            && let Some(initial) = self.document.initial.take()
        {
            reader.accepting(self.binding, true)?;
            let post = Post::Load {
                url: &self.document.target.url,
                theme: &initial.theme,
                background: &initial.background,
                reveal: initial.reveal.as_ref(),
            };
            self.document
                .delivery
                .send_load(|| adapter.dispatch(self.binding, &self.id, Action::Post(post)))?;
            self.document.ready_by = Some(adapter.now() + Duration::from_secs(15));
        }
        self.queue.push(ReaderEvent::Layout {
            current: self.id.clone(),
            seq: p.seq,
            visible,
        })
    }

    // 若平台先收到导航起始，下一份主文档本身就需要新绑定。只切换资源，
    // 主窗口及父页的 load 仍等 loading 确认。无法预知起始的平台在 loading 时切换。
    pub(super) fn begin_reload(
        &mut self,
        adapter: &mut impl Adapter,
        reader: &Reader,
    ) -> ApiResult<()> {
        let load = Serial::try_from(self.id.load.0 + 1)?;
        self.hide(adapter)?;
        let binding = reader.replace(
            self.binding,
            Binding {
                load: load.0.into(),
                ..self.binding
            },
        )?;
        self.queue = Queue::default();
        self.document.reset_for_reload(adapter.now());
        self.document.navigating = true;
        let next = ReaderId {
            load,
            ..self.id.clone()
        };
        self.rebind(adapter, reader, binding, &next)
    }

    pub(super) fn receive(
        &mut self,
        adapter: &mut impl Adapter,
        reader: &Reader,
        load: Option<u32>,
        event: Parent,
    ) -> ApiResult<Option<ReaderUnload>> {
        let now = adapter.now();
        if load == Some(self.id.load.0) {
            self.document.seen_load = true;
        }
        if let Phase::Unloading(c) = &mut self.phase {
            return Ok(c.receive(&self.id, &mut self.document, load, event, now));
        }
        if !matches!(self.phase, Phase::Active)
            || !matches!(self.document.delivery, DocumentDelivery::Sent)
        {
            return Err(UNAVAILABLE);
        }
        let seq = Serial::try_from(self.parent_seq)?;
        if matches!(event, Parent::State(ReaderState::Loading {})) {
            if let Some(n) = load {
                let next = ReaderId {
                    load: Serial::try_from(n)?,
                    ..self.id.clone()
                };
                if n <= self.id.load.0 {
                    return Ok(None);
                }
                if !self.document.loading || !next.follows_reload(&self.id) {
                    return Err(UNAVAILABLE);
                }
                if !self.document.navigating {
                    self.begin_reload(adapter, reader)?;
                }
                self.id = next;
                self.document.navigating = false;
            } else if self.document.loading {
                return Err(UNAVAILABLE);
            } else {
                self.document.loading = true;
            }
        } else {
            if load.is_some_and(|n| n < self.id.load.0) {
                return Ok(None);
            }
            if matches!(event, Parent::Failed | Parent::Unloaded(_)) || load != Some(self.id.load.0)
            {
                return Err(UNAVAILABLE);
            }
            if self.document.navigating {
                return Ok(None);
            }
            match &event {
                Parent::State(state) if self.document.parent_show.as_ref() == Some(state) => {
                    return Ok(None);
                }
                Parent::State(state) => self.document.state(state, self.id.load.0 == 1, now)?,
                Parent::Content(message) => {
                    let actual = if matches!(message, FromContent::Ready { .. }) {
                        adapter.document_url(self.binding)
                    } else {
                        None
                    };
                    if !self.document.content(message, actual, now)? {
                        return Ok(None);
                    }
                }
                _ => return Err(UNAVAILABLE),
            }
        }
        let current = self.id.clone();
        self.queue.push(match event {
            Parent::State(state) => ReaderEvent::State {
                current,
                seq,
                state,
            },
            Parent::Content(message) => ReaderEvent::Content {
                current,
                seq,
                message,
            },
            _ => return Err(UNAVAILABLE),
        })?;
        Ok(None)
    }
}

impl Capture {
    fn receive(
        &mut self,
        id: &ReaderId,
        doc: &mut Document,
        load: Option<u32>,
        event: Parent,
        now: Instant,
    ) -> Option<ReaderUnload> {
        if matches!(event, Parent::State(ReaderState::Loading {})) {
            if !doc.loading && load.is_none() {
                doc.loading = true;
            } else if doc.loading && load == Some(self.load.0 + 1) {
                self.load = Serial::try_from(self.load.0 + 1).ok()?;
                self.position = None;
            }
            return None;
        }
        let interrupted = self.load != id.load || doc.navigating;
        let before_first = self.load.0 == 1 && !doc.seen_load;
        if load != Some(self.load.0) && !(load.is_none() && before_first) {
            return None;
        }
        match event {
            Parent::Content(FromContent::Position { locator })
                if !interrupted
                    && load.is_some()
                    && self.until.is_some_and(|end| now <= end)
                    && locator.0.path == doc.target.path =>
            {
                self.position = Some(locator);
                None
            }
            Parent::Failed => Some(ReaderUnload::Aborted {}),
            Parent::Unloaded(end) => Some(match end {
                _ if interrupted => ReaderUnload::Aborted {},
                End::Captured => match self.position.take() {
                    Some(locator) => ReaderUnload::Captured { locator },
                    None if self.until.is_some_and(|t| now > t) => ReaderUnload::Timeout {},
                    None => ReaderUnload::Aborted {},
                },
                End::None => ReaderUnload::None {},
                End::Timeout => ReaderUnload::Timeout {},
                End::Aborted => ReaderUnload::Aborted {},
            }),
            _ => None,
        }
    }
}

impl Layout {
    fn valid(&self) -> bool {
        let finite = |r: &Rect| {
            r.width > 0.0
                && r.height > 0.0
                && (r.x + r.width).is_finite()
                && (r.y + r.height).is_finite()
                && r.x + r.width > r.x
                && r.y + r.height > r.y
        };
        if self.overlays.len() > 16
            || !finite(&self.viewport)
            || !finite(&self.rect)
            || !self.overlays.iter().all(finite)
        {
            return false;
        }
        let r = &self.rect;
        let v = &self.viewport;
        let left = r.x.max(v.x);
        let top = r.y.max(v.y);
        let right = (r.x + r.width).min(v.x + v.width);
        let bottom = (r.y + r.height).min(v.y + v.height);
        if right <= left || bottom <= top {
            return false;
        }
        // 可见矩形按遮挡边界分区。不改变实际滚动尺寸，平台按同组矩形裁剪和命中测试。
        let mut xs = vec![left];
        let mut ys = vec![top];
        for o in &self.overlays {
            xs.push(o.x + o.width);
            ys.push(o.y + o.height);
        }
        xs.into_iter().any(|x| {
            x >= left
                && x < right
                && ys.iter().any(|&y| {
                    y >= top
                        && y < bottom
                        && !self.overlays.iter().any(|o| {
                            x >= o.x && x < o.x + o.width && y >= o.y && y < o.y + o.height
                        })
                })
        })
    }
}
