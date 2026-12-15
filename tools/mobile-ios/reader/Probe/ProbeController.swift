import WebKit

/// 手动验收入口。跨过原生边界的正文消息只能匹配下列合成目标和断言。
@MainActor
final class ProbeController: UIViewController {
    private let controls = UIStackView()
    private let stage = UIView()
    private let status = UILabel()
    private let lifecycle = UIButton(type: .system)
    private var rules: WKContentRuleList?
    private var reader: ReaderAdapter?
    private weak var previous: WKWebView?
    private var presentation = ReaderPresentation()
    private var revision: UInt64 = 0
    private var active = false
    private var generation = 0
    private var target = SampleBook.home
    private var dark = false
    private var sequence = 0
    private var themeID = 0
    private var revealID: Int?
    private var closing = false
    private var ready = false
    private var themed = false
    private var captured = false
    private var slowStart: (ends: Int, delivered: Int)?
    private var result = "编译离线规则"
    private var summary = ""
    private var handshakes = 0, themes = 0, reveals = 0, links = 0, reloads = 0
    private var shown = 0, captures = 0, timeouts = 0, failures = 0

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemBackground
        stage.backgroundColor = .secondarySystemBackground
        controls.distribution = .fillEqually
        for (label, action) in [("换色", #selector(recolor)), ("定位", #selector(locate)),
                                ("空查询", #selector(emptyQuery)), ("超时", #selector(timeout)),
                                ("关闭", #selector(toggle))] {
            let button = action == #selector(toggle) ? lifecycle : UIButton(type: .system)
            button.setTitle(label, for: .normal)
            button.addTarget(self, action: action, for: .touchUpInside)
            controls.addArrangedSubview(button)
        }
        status.numberOfLines = 3
        status.textAlignment = .center
        status.font = .monospacedSystemFont(ofSize: 15, weight: .medium)
        status.adjustsFontSizeToFitWidth = true
        [controls, status, stage].forEach(view.addSubview)
        update()
        WKContentRuleListStore.default().compileContentRuleList(
            forIdentifier: "ios-reader-probe", encodedContentRuleList: SampleBook.rules
        ) { [weak self] list, _ in
            guard let self else { return }
            guard let list else { fail("规则编译失败"); return }
            rules = list
            build()
        }
    }

    func setActive(_ value: Bool) {
        active = value
        place()
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        let safe = view.safeAreaLayoutGuide.layoutFrame
        let inset: CGFloat = traitCollection.userInterfaceIdiom == .pad && safe.minY < 30 ? 64 : 0
        controls.frame = CGRect(x: safe.minX + inset, y: safe.minY, width: max(0, safe.width - inset), height: 48)
        status.frame = CGRect(x: safe.minX, y: controls.frame.maxY, width: safe.width, height: 76)
        stage.frame = CGRect(x: safe.minX, y: status.frame.maxY, width: safe.width, height: max(0, safe.maxY - status.frame.maxY))
        place()
    }

    private func place() {
        guard let web = reader?.loader.view else { return }
        revision += 1
        let rect = stage.bounds
        let layout = ReaderLayout(viewport: rect, reading: rect, clip: rect, host: rect, safeArea: rect)
        guard presentation.apply(active ? layout : nil, revision: revision) else { return }
        // 隐藏期间仍保留排版宽高，供初始定位使用。
        if let layout { web.frame = layout.frame }
        let visible = presentation.layout != nil
        web.isHidden = !visible
        web.accessibilityElementsHidden = !visible
        web.isUserInteractionEnabled = visible
    }

    private func update(_ text: String? = nil) {
        if let text { result = text }
        let wire = reader?.wire
        let canAct = presentation.documentReady && !closing && themed && revealID == nil
        for case let button as UIButton in controls.arrangedSubviews where button !== lifecycle {
            button.isEnabled = canAct
        }
        lifecycle.isUserInteractionEnabled = !closing && rules != nil
        lifecycle.setTitle(reader == nil ? "重建" : "关闭", for: .normal)
        if let loader = reader?.loader {
            summary = "交付 \(loader.delivered) · stop \(loader.stopped) · 撤销 \(loader.cancelled) · 在途 \(loader.inflight) · 拒绝 \(loader.denied)"
        }
        status.text = """
            #\(generation)  doc \(wire?.doc ?? 0) / load \(wire?.load ?? 0)   \(result)
            握手 \(handshakes) · 主题 \(themes) · 定位 \(reveals) · 链接 \(links) · 重载 \(reloads) · 揭页 \(shown) · 取位 \(captures) · 超时 \(timeouts) · 异常 \(failures)
            \(summary)
            """
    }

    private func build() {
        guard reader == nil, let rules else { return }
        generation += 1
        presentation = ReaderPresentation()
        closing = false
        dark = false
        sequence = 0
        let scope = ReaderScope(book: String(repeating: "a", count: 64))
        let id = generation
        lifecycle.isEnabled = false
        update("准备包内样本")
        Task { [self] in
            let sample = await Task.detached { try? SampleBook(scope: scope) }.value
            guard id == generation else { return }
            lifecycle.isEnabled = true
            guard let sample else { fail("资源不完整"); return }
            let loader = OfflineScheme(scope: scope, read: sample.read)
            let session = ReaderAdapter(loader: loader)
            guard let web = session.makeView(rules: rules, script: sample.script, frame: stage.bounds),
                  !web.configuration.websiteDataStore.isPersistent,
                  previous?.configuration.websiteDataStore !== web.configuration.websiteDataStore else {
                session.close()
                fail("无法建立独立阅读视图")
                return
            }
            reader = session
            loader.onChange = { [weak self] in self?.update() }
            session.onReady = { [weak session] in
                session?.send("init", ["label": "离线样本", "timeouts": ["readyMs": 3000, "captureMs": 700]])
            }
            session.onEvent = { [weak self] event in self?.handle(event) }
            session.onFailure = { [weak self] reason in self?.fail(reason) }
            session.onNavigation = { [weak self] in self?.beginNavigation() }
            stage.addSubview(web)
            place()
            update("等待主帧")
            session.start()
        }
    }

    private func retire(_ detail: String) {
        previous = reader?.loader.view
        reader?.close()
        presentation.retire()
        update()
        reader = nil
        closing = false
        update(detail)
    }

    private func fail(_ reason: String) {
        failures += 1
        retire(reason)
    }

    private func nextID() -> Int {
        sequence += 1
        return sequence
    }

    private func anchor() -> [String: Any] {
        let id = nextID()
        revealID = id
        let fragment = target == SampleBook.chapter ? SampleBook.fragment : "intro"
        return ["requestId": id, "locator": ["path": target.path, "fragment": fragment], "highlight": true]
    }

    private func open(_ page: ReaderTarget) {
        guard let reader else { return }
        presentation.documentReady = false
        place()
        target = page
        ready = false
        themed = false
        revealID = nil
        reader.loader.replace(with: page)
        let loader = reader.loader
        slowStart = page == SampleBook.slow ? (loader.stopped + loader.cancelled, loader.delivered) : nil
        themeID = nextID()
        var fields = SampleBook.theme(themeID, dark: dark)
        fields["url"] = reader.loader.page
        if page == SampleBook.chapter { fields["reveal"] = anchor() }
        reader.watch("文档未确认")
        reader.send("load", fields)
        update(page == SampleBook.slow ? "等待超时" : "等待正文")
    }

    private func beginNavigation() {
        guard let reader, presentation.documentReady else { return }
        reader.beginReload()
        presentation.documentReady = false
        place()
        ready = false
        themed = false
        revealID = nil
        reader.loader.replace(with: target)
        reader.watch("重载未确认")
        update("重载中")
    }

    @objc private func recolor() {
        guard let reader else { return }
        dark.toggle()
        themed = false
        themeID = nextID()
        reader.watch("主题未确认")
        reader.send("theme", SampleBook.theme(themeID, dark: dark))
        update("换色中")
    }

    @objc private func locate() {
        guard let reader else { return }
        let message: [String: Any] = ["type": "reveal", "payload": anchor()]
        reader.watch("定位未确认")
        reader.send("content", ["message": message])
        update("定位中")
    }

    @objc private func emptyQuery() { open(SampleBook.empty) }
    @objc private func timeout() { open(SampleBook.slow) }

    @objc private func toggle() {
        guard let reader else { build(); return }
        guard presentation.documentReady else { retire("已撤销"); return }
        closing = true
        captured = false
        presentation.documentReady = false
        place()
        reader.watch("卸载未确认")
        reader.send("unload", ["capture": true])
        update("关闭中")
    }

    private func handle(_ event: ReaderEvent) {
        guard let reader else { return }
        if event.kind == "attached" { open(SampleBook.home); return }
        if let message = event.message { handleMessage(message); return }
        switch event.phase {
        case "loading":
            update("等待握手")
        case "ready":
            guard ready, event.match == (reader.wire.load == 1) else { fail("目标匹配错误"); return }
        case "shown":
            let reload = reader.wire.load > 1
            let expectReveal = !reload && target == SampleBook.chapter
            guard !closing, !presentation.documentReady, ready, themed, revealID == nil,
                  event.via == (reload ? "confirm" : "target"),
                  event.reveal == (expectReveal ? "found" : "none") else { fail("揭页条件错误"); return }
            if reload { reloads += 1 }
            reader.watch(nil)
            shown += 1
            presentation.documentReady = true
            place()
            let query = target.query.map { $0.isEmpty ? "空查询" : "转义查询" } ?? "无查询"
            update("可见 · 隔离、CSP 与图片对照通过 · " + query)
        case "failed":
            guard let slowStart, target == SampleBook.slow, event.reason == "ready-timeout" else {
                fail("父页失败 · " + (event.reason ?? "未知"))
                return
            }
            let loader = reader.loader
            retire("正文超时 · 已撤销")
            guard loader.stopped + loader.cancelled == slowStart.ends + 1,
                  loader.delivered == slowStart.delivered, loader.inflight == 0 else {
                fail("慢请求未正确撤销")
                return
            }
            timeouts += 1
            update()
        case "unloaded":
            guard closing, captured, event.position == "captured" else { fail("取位失败"); return }
            captures += 1
            retire("已取位并关闭")
        default: fail("非预期状态")
        }
    }

    private func handleMessage(_ message: ReaderEvent.Message) {
        guard let reader else { return }
        switch message {
        case let .ready(actual, title):
            guard !ready, actual == target else { fail("地址或查询不符"); return }
            guard reader.loader.denied == 0 else { fail("非预期请求到达加载器"); return }
            switch title {
            case SampleBook.title: break
            case "positive": fail("对照图片未加载"); return
            case "rule": fail("内容规则未阻断"); return
            case "policy": fail("未观察到 CSP 拦截"); return
            case "isolation": fail("正文隔离失败"); return
            default: fail("样本未完成检查"); return
            }
            ready = true
            handshakes += 1
            update("已握手")
        case let .theme(id):
            guard ready, !themed, id == themeID else { fail("主题回执错误"); return }
            themes += 1
            themed = true
            if presentation.documentReady {
                reader.watch(nil)
                update(dark ? "深色已确认" : "浅色已确认")
            } else if reader.wire.load > 1 {
                reader.send("confirm", [:])
            }
        case let .reveal(id, found, by):
            guard revealID == id, found, by == "fragment" else { fail("定位回执错误"); return }
            reveals += 1
            revealID = nil
            if presentation.documentReady { reader.watch(nil); update("锚点已确认") }
        case let .navigate(href, newTab):
            guard presentation.documentReady, !newTab, target.path == SampleBook.home.path,
                  reader.loader.scope.suffix(href) == SampleBook.link else { return }
            links += 1
            open(SampleBook.chapter)
        case let .position(path):
            if closing && path == target.path { captured = true }
        case .ignored: break
        }
    }
}
