import WebKit

/// 本页只报告合成测试的汇总值，失败标签不包含地址、内容或句柄。
@MainActor
final class ProbeController: UIViewController {
    private let stage = UIView()
    private let status = UILabel()
    private let finish = UIButton(type: .system)
    private var runner: Task<Void, Never>?
    private var window: ProbeWindow?
    private var started = false
    private var completed = false
    private var stopping = false
    private var checks = 0, joins = 0, views = 0, observed = 0, layouts = 0, removed = 0
    private var phase = "初始化"
    private var delayed = "等待迟到信封测试"

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemBackground
        stage.backgroundColor = .secondarySystemBackground
        status.numberOfLines = 5
        status.font = .monospacedSystemFont(ofSize: 16, weight: .medium)
        status.textAlignment = .center
        status.adjustsFontSizeToFitWidth = true
        finish.setTitle("断开窗口并退出", for: .normal)
        finish.addTarget(self, action: #selector(stop), for: .touchUpInside)
        finish.isEnabled = false
        [stage, status, finish].forEach(view.addSubview)
        show(phase)
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        let safe = view.safeAreaLayoutGuide.layoutFrame
        status.frame = CGRect(x: safe.minX, y: safe.minY + 8, width: safe.width, height: 110)
        finish.frame = CGRect(x: safe.minX, y: status.frame.maxY, width: safe.width, height: 46)
        stage.frame = CGRect(x: safe.minX, y: finish.frame.maxY, width: safe.width, height: max(0, safe.maxY - finish.frame.maxY))
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        guard !started else { return }
        started = true
        NotificationCenter.default.addObserver(self, selector: #selector(disconnected(_:)),
            name: UIScene.didDisconnectNotification, object: view.window?.windowScene)
        runner = Task { await run() }
    }

    override func viewDidDisappear(_ animated: Bool) {
        super.viewDidDisappear(animated)
        stop()
    }

    func setActive(_ active: Bool) {
        guard let window else { return }
        _ = ReaderOp.focus.send(window.window.numbered(active ? 1 : 0))
        if active, let key = window.port.key { _ = ReaderOp.removalReady.send(key) }
        if active && completed { try? window.layout(true) }
    }

    @objc private func disconnected(_ notification: Notification) { stop() }

    @objc private func stop() {
        guard !stopping else { return }
        stopping = true
        finish.isEnabled = false
        runner?.cancel()
        let previous = runner
        runner = Task {
            do {
                try await window?.close()
                await previous?.value
                try await retire()
                if completed { try expect(joins == 2 && stage.subviews.isEmpty) }
                show(completed ? "PASS · 已撤销并退出" : "已断开")
            } catch { show("FAIL · 销毁或后台退出") }
        }
    }

    private func show(_ label: String) {
        phase = label
        let port = window?.port
        status.text = """
            PortProbe   \(label)   ·   \(checks) 项通过
            实例 \(views + (port?.created ?? 0))   ·   实际文档 \(observed + (port?.observed ?? 0))   ·   布局 \(layouts + (port?.applied ?? 0))   ·   移除 \(removed + (port?.destroyed ?? 0))   ·   后台退出 \(joins)
            系统超时  /  布局裁剪  /  Range  /  撤销  /  异步取位
            实测地址不符  /  换绑拒收  /  迟到销毁  /  重建
            \(delayed)
            """
    }

    private func expect(_ result: Bool, line: Int = #line) throws {
        guard result else { phase += " L\(line)"; throw ReaderFailure.refused }
        checks += 1
    }

    private func retire() async throws {
        guard let window else { return }
        try await window.close()
        let port = window.port
        try expect(port.created == port.destroyed && port.onMain && stage.subviews.isEmpty)
        views += port.created
        observed += port.observed
        layouts += port.applied
        removed += port.destroyed
        joins += 1
        self.window = nil
    }

    private func run() async {
        do {
            let shell = try await readerBackground { try ReaderShell() }
            let rules = try await ReaderShell.rules()
            show("启动窗口")
            let first = try await ProbeWindow.open(in: stage, shell: shell, rules: rules)
            window = first
            try Task.checkCancellation()
            try await system(first)
            try await reading(first)
            try await failures(first)
            show("当前入口迟到信封")
            let doc = try await first.delayedReady(reload: false)
            let load = try await first.delayedReady(reload: true)
            delayed = "旧 ready 约 320 KB · 换页 \(doc ? "seq 5" : "失败") · 重载 \(load ? "seq 5" : "失败")"
            try expect(doc)
            try expect(load)
            show("运行中断开窗口")
            try await first.mount()
            try await first.present()
            let stream = try first.port.submit(try prefix(first) + "tall.png", "GET", nil)
            try await stream.wait()
            try await retire()
            try expect((try? stream.claim()) == nil)
            stream.end(cancel: true)
            try Task.checkCancellation()
            show("后台退出后重建")
            let second = try await ProbeWindow.open(in: stage, shell: shell, rules: rules)
            window = second
            try Task.checkCancellation()
            try await second.mount()
            try await second.present()
            try expect(second.port.container?.isHidden == false && second.port.onMain)
            completed = true
            show("PASS · 重建可读")
            finish.isEnabled = true
        } catch {
            if Task.isCancelled { return }
            show("FAIL · " + phase)
            finish.isEnabled = true
        }
    }

    private func system(_ w: ProbeWindow) async throws {
        show("无视图超时与系统回执")
        try expect(try w.poll().isEmpty)
        try expect(ReaderOp.back.send(w.window.numbered(100)))
        try await Task.sleep(for: .milliseconds(300))
        try expect(w.port.results == ["disconnected"])
        try expect(try w.poll().isEmpty)
        try expect(ReaderOp.save.send(w.window.numbered(800)))
        guard let save = try w.poll().first, let id = save["id"] as? String else { throw ReaderFailure.refused }
        try expect(try w.poll(["kind":"save", "id":id, "saved":true]).isEmpty)
        try await Task.sleep(for: .milliseconds(40))
        try expect(w.port.results.last == "saved")
    }

    private func prefix(_ w: ProbeWindow) throws -> String {
        guard let prefix = w.port.adapter?.loader.scope.prefix else { throw ReaderFailure.refused }
        return prefix
    }

    private func reading(_ w: ProbeWindow) async throws {
        show("固定父页握手")
        try await w.mount()
        let port = w.port
        try expect(port.container?.isHidden == true && port.observed == 0)
        show("首页揭页")
        try await w.present()
        guard let view = port.container, let web = port.adapter?.loader.view, let old = port.key else {
            throw ReaderFailure.refused
        }
        try expect(!view.isHidden && web.isUserInteractionEnabled && !web.accessibilityElementsHidden)
        try expect(port.observed == 1 && port.applied == 2)
        // 非整数 CSS 比例的换算只允许亚像素误差。
        let frame = view.frame, bounds = stage.bounds
        try expect([frame.minX - bounds.minX, frame.minY - bounds.minY,
                    frame.maxX - bounds.maxX, frame.maxY - bounds.maxY]
                    .allSatisfy { abs($0) < 0.5 })
        try expect(view.hitTest(CGPoint(x: view.bounds.midX, y: 10), with: nil) != nil)
        try expect(view.hitTest(CGPoint(x: view.bounds.width * 0.875, y: 10), with: nil) == nil)
        try expect(ReaderOp.focus.send(w.window.numbered(0)) && view.isHidden && web.accessibilityElementsHidden)
        try expect(ReaderOp.focus.send(w.window.numbered(1)) && !web.isUserInteractionEnabled)
        try w.layout(nil)
        try await w.until { $0["kind"] as? String == "layout" && $0["visible"] as? Bool == false }
        try expect(view.isHidden)
        try w.layout(true)
        try await w.until { $0["visible"] as? Bool == true }
        try expect(!view.isHidden)
        show("弱资源与分段")
        let url = try prefix(w) + "tall.png"
        let part = try port.submit(url, "GET", "bytes=7-789")
        let head = try await part.head(hold: false)
        try expect(head.status == 206 && head.headers["content-range"] == "bytes 7-789/2427")
        try expect(try await part.next(limit: 512)?.count == 512)
        try expect(try await part.next(limit: 512)?.count == 271)
        try expect(try await part.next() == nil)
        part.end(cancel: false)
        let cancelled = try port.submit(url, "GET", nil)
        try expect(try await cancelled.head(hold: false).status == 200)
        cancelled.end(cancel: true)
        var stopped = false
        do { _ = try ReaderOp.read.call(cancelled.ticket) } catch { stopped = true }
        try expect(stopped)
        let waiting = try port.submit(url, "GET", nil)
        try await waiting.wait()
        let open = try port.submit(url, "GET", nil)
        try expect(try await open.head(hold: false).status == 200)
        show("换页撤销")
        let oldReceiver = port.adapter?.onRaw
        try w.update(["kind":"load", "page":w.page(chapter: true)])
        try expect(port.key?.document == 2 && view.isHidden)
        try expect((try? waiting.claim()) == nil && port.observed == 1)
        var interrupted = false
        do { _ = try await open.next() } catch { interrupted = true }
        try expect(interrupted)
        waiting.end(cancel: true)
        open.end(cancel: true)
        oldReceiver?("invalid")
        try expect(ReaderOp.lost.send(old) && ReaderOp.destroyed.send(old))
        show("章节定位")
        try await w.present()
        try expect(port.observed == 2 && !view.isHidden && port.key?.document == 2)
        show("卸载取位")
        try expect(try await w.unmount() == "captured")
        try expect(web.superview == nil && view.superview == nil && web.navigationDelegate == nil && port.key == nil)
    }

    private func failures(_ w: ProbeWindow) async throws {
        let port = w.port
        show("部分初始化后拒收")
        port.rejectPartialInit = true
        let partial: Void? = try? await w.mount()
        port.rejectPartialInit = false
        try expect(partial == nil)
        let deadline = ContinuousClock.now + .seconds(2)
        while port.key != nil && ContinuousClock.now < deadline { try await Task.sleep(for: .milliseconds(10)) }
        try expect(port.key == nil && stage.subviews.isEmpty && port.destroyed == 2)
        show("实测地址不符")
        port.wrongDocument = true
        try await w.mount()
        try w.layout(false)
        try await w.until { $0["kind"] as? String == "closed" }
        try expect(port.observed == 3 && port.key == nil)
        port.wrongDocument = false
        show("换绑拒收")
        try await w.mount()
        try await w.present()
        let pending = try port.submit(try prefix(w) + "tall.png", "GET", nil)
        try await pending.wait()
        port.rejectNext = true
        let accepted: Void? = try? w.update(["kind":"load", "page":w.page(chapter: true)])
        try expect(accepted == nil && (try? pending.claim()) == nil)
        pending.end(cancel: true)
        try await w.until { $0["kind"] as? String == "closed" }
        guard let old = port.oldOnRefusal else { throw ReaderFailure.refused }
        try expect(port.removed?.matches(old) == true && port.key == nil)
        show("卸载期限与迟到确认")
        try await w.mount()
        try await w.present()
        port.holdRemoval = true
        let begin = ContinuousClock.now
        try expect(try await w.unmount() == "unavailable")
        let elapsed = begin.duration(to: .now)
        try expect(elapsed >= .milliseconds(980) && elapsed < .seconds(2))
        try expect(port.held != nil && port.key != nil && stage.subviews.isEmpty)
        let early: Void? = try? await w.mount()
        try expect(early == nil)
        port.releaseRemoval()
        try await w.until { $0["kind"] as? String == "closed" }
        try expect(port.key == nil)
    }
}
