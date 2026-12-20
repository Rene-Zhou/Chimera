import WebKit

/// 只让实际显示的正文参与命中。透明区域、工具栏和遮挡区交还 Wry。
@MainActor
private final class ReadingHost: UIView {
    override func hitTest(_ point: CGPoint, with event: UIEvent?) -> UIView? {
        let hit = super.hitTest(point, with: event)
        return hit === self ? nil : hit
    }
}

@MainActor
private final class ReadingFlow: NSObject {
    static var current: ReadingFlow?
    static var latest: UInt64?
    static var transition: Task<Void, Never>?
    enum InstallError: Error { case rejected }
    let window: ReaderKey
    let stage: ReadingHost
    let port: ReaderPort
    private var ownsHost = false

    init(_ main: WKWebView, _ generation: UInt64, _ shell: ReaderShell, _ rules: WKContentRuleList) throws {
        guard let root = main.superview, let scene = main.window?.windowScene else { throw ReaderFailure.refused }
        var key = ReaderKey()
        key.generation = generation
        window = key
        stage = ReadingHost(frame: main.frame)
        port = try ReaderPort(host: stage, generation: generation, shell: shell, rules: rules)
        super.init()
        // op 14 可同步创建部分预检视图。成功前不挂载、不注册通知，也不发布 current。
        guard ReaderOp.install.send(window) else {
            port.adapter?.close()
            port.container?.removeFromSuperview()
            // installed 和计时任务都只弱持有 port。主线程在首次让出前释放它，
            // 计时任务不会发出第一次 tick，也不会向下一代发送旧回调。
            throw InstallError.rejected
        }
        ownsHost = true
        stage.translatesAutoresizingMaskIntoConstraints = false
        root.insertSubview(stage, aboveSubview: main)
        NSLayoutConstraint.activate([
            stage.leadingAnchor.constraint(equalTo: main.leadingAnchor),
            stage.topAnchor.constraint(equalTo: main.topAnchor),
            stage.widthAnchor.constraint(equalTo: main.widthAnchor),
            stage.heightAnchor.constraint(equalTo: main.heightAnchor)
        ])
        let center = NotificationCenter.default
        center.addObserver(self, selector: #selector(pause), name: UIScene.willDeactivateNotification, object: scene)
        center.addObserver(self, selector: #selector(resume), name: UIScene.didActivateNotification, object: scene)
        center.addObserver(self, selector: #selector(trimMemory),
                           name: UIApplication.didReceiveMemoryWarningNotification, object: nil)
    }

    @objc private func trimMemory() {
        _ = ReaderOp.trimMemory.send(window)
    }

    @objc private func pause() {
        _ = ReaderOp.focus.send(window.numbered(0))
        _ = ReaderOp.save.send(window.numbered(1000))
    }

    @objc private func resume() {
        _ = ReaderOp.focus.send(window.numbered(1))
        if let key = port.key { _ = ReaderOp.removalReady.send(key) }
    }

    func retire() async throws {
        NotificationCenter.default.removeObserver(self)
        for _ in 0..<100 where ownsHost {
            if ReaderOp.retire.send(window) {
                ownsHost = false
                break
            }
            try await Task.sleep(for: .milliseconds(25))
        }
        guard !ownsHost else { throw ReaderFailure.expired }
        try await port.finish()
        stage.removeFromSuperview()
    }
}

/// 主窗口完成加载后由 Rust 调用，按窗口代次安装独立阅读视图。
@_cdecl("chimera_flow_attach")
@MainActor
func chimeraFlowAttach(_ raw: UnsafeMutableRawPointer, _ generation: UInt64) {
    guard ["io.github.rene.chimera.debug", "io.github.rene.chimera"].contains(Bundle.main.bundleIdentifier ?? ""),
          Thread.isMainThread, ReadingFlow.latest.map({ generation > $0 }) ?? true else { return }
    let view = Unmanaged<WKWebView>.fromOpaque(raw).takeUnretainedValue()
    ReadingFlow.latest = generation
    // 串行交接，避免连续重载时重复退役，或在安装回滚的后台 join 结束前重建。
    let previous = ReadingFlow.transition
    ReadingFlow.transition = Task { [weak view] in
        await previous?.value
        guard ReadingFlow.latest == generation else { return }
        do {
            if let old = ReadingFlow.current {
                try await old.retire()
                ReadingFlow.current = nil
            }
            let shell = try await readerBackground { try ReaderShell() }
            let rules = try await ReaderShell.rules()
            guard ReadingFlow.latest == generation, let view else { return }
            ReadingFlow.current = try ReadingFlow(view, generation, shell, rules)
        } catch ReadingFlow.InstallError.rejected {
            // start 之前失败时没有待回收的线程，join 会直接返回 false。
            _ = try? await readerBackground { ReaderOp.join.send(ReaderKey()) }
            NSLog("Chimera reading flow: iOS install rejected")
        } catch {
            NSLog("Chimera reading flow: iOS preflight unavailable")
        }
    }
}
