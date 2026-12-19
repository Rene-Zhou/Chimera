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
    let window: ReaderKey
    let stage: ReadingHost
    let port: ReaderPort

    init(_ main: WKWebView, _ generation: UInt64, _ shell: ReaderShell, _ rules: WKContentRuleList) throws {
        guard let root = main.superview, let scene = main.window?.windowScene else { throw ReaderFailure.refused }
        var key = ReaderKey()
        key.generation = generation
        window = key
        stage = ReadingHost(frame: main.frame)
        port = try ReaderPort(host: stage, generation: generation, shell: shell, rules: rules)
        super.init()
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
        for _ in 0..<100 {
            if ReaderOp.retire.send(window) {
                try await port.finish()
                stage.removeFromSuperview()
                return
            }
            try await Task.sleep(for: .milliseconds(25))
        }
        throw ReaderFailure.expired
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
    Task { [weak view] in
        do {
            if let old = ReadingFlow.current {
                try await old.retire()
                ReadingFlow.current = nil
            }
            let shell = try await readerBackground { try ReaderShell() }
            let rules = try await ReaderShell.rules()
            guard ReadingFlow.latest == generation, let view else { return }
            let flow = try ReadingFlow(view, generation, shell, rules)
            ReadingFlow.current = flow
            guard ReaderOp.install.send(flow.window) else { throw ReaderFailure.refused }
        } catch {
            NSLog("Chimera reading flow: iOS preflight unavailable")
        }
    }
}
