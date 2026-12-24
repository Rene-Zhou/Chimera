import WebKit

struct ReaderShell: Sendable {
    let script: String
    let files: [String: OfflineResponse]

    init() throws {
        func bytes(_ name: String) throws -> Data {
            guard let url = Bundle.main.url(forResource: name, withExtension: nil) else { throw ReaderFailure.refused }
            let data = try Data(contentsOf: url)
            guard !data.isEmpty else { throw ReaderFailure.refused }
            return data
        }
        script = String(decoding: try bytes("reader.js"), as: UTF8.self)
        let policy = "default-src 'none'; script-src 'none'; style-src 'self'; frame-src chm://localhost; "
            + "worker-src 'none'; base-uri 'none'; form-action 'none'; object-src 'none'; frame-ancestors 'none'"
        files = [
            ReaderScope.top: OfflineResponse(type: "text/html; charset=utf-8", policy: policy, data: try bytes("index.ios.html")),
            ReaderScope.style: OfflineResponse(type: "text/css; charset=utf-8", policy: policy, data: try bytes("reader.css"))
        ]
    }

    @MainActor
    static func rules() async throws -> WKContentRuleList {
        let rules = #"""
            [
              {"trigger":{"url-filter":"^https?://"},"action":{"type":"block"}},
              {"trigger":{"url-filter":"^wss?://"},"action":{"type":"block"}},
              {"trigger":{"url-filter":"^ftp://"},"action":{"type":"block"}}
            ]
            """#
        guard let list = try await WKContentRuleListStore.default().compileContentRuleList(
            forIdentifier: "chimera-reader-offline", encodedContentRuleList: rules) else { throw ReaderFailure.refused }
        return list
    }
}

struct ReaderControl: Decodable {
    let kind: String
    let text, prefix, url, result, offline: String?
    let seq: UInt64?
    let layout: PortLayout?
}

/// 生命周期由主窗口持有。回调闭包捕获安装时的绑定，不从异步完成时的视图取代次。
@MainActor
class ReaderPort {
    private static weak var installed: ReaderPort?
    static private(set) var delivering = false

    private weak var host: UIView?
    private let rules: WKContentRuleList
    private let shell: ReaderShell
    private let generation: UInt64
    private var ticker: Task<Void, Never>?
    private var prepared: (seq: UInt64, placement: ReaderPlacement?)?
    private var firstNavigation = false
    private var number: UInt64 = 0
    private(set) var key: ReaderKey?
    private(set) var adapter: ReaderAdapter?
    private(set) var container: ReaderContainer?
    var onSystem: ((String) -> Void)?

    init(host: UIView, generation: UInt64, shell: ReaderShell, rules: WKContentRuleList) throws {
        guard Self.installed == nil else { throw ReaderFailure.refused }
        self.host = host
        self.generation = generation
        self.shell = shell
        self.rules = rules
        Self.installed = self
        var window = ReaderKey()
        window.generation = generation
        ticker = Task { [weak self, window] in
            while self != nil && !Task.isCancelled {
                _ = ReaderOp.tick.send(window)
                try? await Task.sleep(for: .milliseconds(25))
            }
        }
    }

    /// 先由 Rust 撤销并收到 destroyed，再停止时钟，等待旧工作线程退出。
    func finish() async throws {
        guard key == nil, Self.installed === self else { throw ReaderFailure.refused }
        ticker?.cancel()
        ticker = nil
        try await readerBackground { _ = try ReaderOp.join.call(ReaderKey()) }
        Self.installed = nil
    }

    static func accept(_ key: ReaderKey, _ data: Data) -> Bool {
        guard let port = installed, !delivering, key.generation == port.generation,
              let control = try? JSONDecoder().decode(ReaderControl.self, from: data) else { return false }
        delivering = true
        defer { delivering = false }
        return port.deliver(key, control)
    }

    func deliver(_ incoming: ReaderKey, _ control: ReaderControl) -> Bool {
        switch control.kind {
        case "system":
            guard let result = control.result else { return false }
            // 在本轮交接之后通知主窗口，系统回执不依赖正文。
            DispatchQueue.main.async { [weak self] in
                guard let self, Self.installed === self else { return }
                onSystem?(result)
            }
            return true
        case "init":
            guard key == nil else { return false }
            key = incoming
            return create(incoming, control)
        case "rebind":
            guard let old = key, old.instance == incoming.instance, let adapter,
                  adapter.loader.active, adapter.loader.view != nil else { return false }
            hide()
            let reload = old.document == incoming.document
            adapter.loader.replace(with: reload ? adapter.loader.page : nil)
            firstNavigation = false
            key = incoming
            bind(adapter, incoming)
            return true
        default: break
        }
        guard key?.matches(incoming) == true else { return false }
        switch control.kind {
        case "hide":
            hide()
            return true
        case "destroy":
            hide()
            adapter?.close()
            container?.removeFromSuperview()
            guard adapter?.loader.view?.superview == nil, container?.superview == nil else { return false }
            adapter = nil
            container = nil
            acknowledge(incoming)
            return true
        case "prepare", "apply":
            return place(incoming, control)
        case "post":
            guard let adapter, let text = control.text else { return false }
            if let url = control.url {
                guard adapter.loader.scope.suffix(url) != nil else { return false }
                firstNavigation = true
                adapter.loader.replace(with: url)
            }
            return send(text, adapter, incoming)
        default: return false
        }
    }

    func acknowledge(_ old: ReaderKey) {
        DispatchQueue.main.async { [weak self] in
            guard let self, key?.matches(old) == true, adapter == nil, container == nil else { return }
            if ReaderOp.destroyed.send(old) { key = nil }
        }
    }

    private func create(_ key: ReaderKey, _ control: ReaderControl) -> Bool {
        guard let host, let prefix = control.prefix, let text = control.text else { return false }
        let loader = OfflineScheme(
            scope: ReaderScope(prefix: prefix, bind: ""), read: { [shell] url in shell.files[url] },
            submit: { [weak self] url, method, range in
                guard let self else { throw ReaderFailure.expired }
                return try submit(url, method, range)
            })
        let adapter = ReaderAdapter(loader: loader)
        self.adapter = adapter
        bind(adapter, key)
        adapter.checkBoot = { ReaderOp.boot.send(key, $0) }
        adapter.onReady = { [weak self, weak adapter] in
            guard let self, let adapter else { return }
            if !send(text, adapter, key) { _ = ReaderOp.lost.send(key) }
        }
        guard let web = adapter.makeView(rules: rules, script: shell.script, frame: host.bounds),
              !web.configuration.websiteDataStore.isPersistent else { return false }
        guard let offline = control.offline, !offline.isEmpty else { return false }
        // 与承载专用消息处理器的隔离世界分开，在首次加载前注册。
        web.configuration.userContentController.addUserScript(WKUserScript(
            source: offline, injectionTime: .atDocumentStart, forMainFrameOnly: false, in: .page))
        let container = ReaderContainer(frame: host.bounds)
        self.container = container
        container.hide(web)
        web.accessibilityLabel = "正文"
        container.addSubview(web)
        host.addSubview(container)
        DispatchQueue.main.async { [weak adapter] in adapter?.start() }
        return true
    }

    func submit(_ url: String, _ method: String, _ range: String?) throws -> PortStream {
        guard let key, number < .max, !Self.delivering else { throw ReaderFailure.refused }
        number += 1
        return try PortStream(key.numbered(number), url, method, range)
    }

    private func bind(_ adapter: ReaderAdapter, _ key: ReaderKey) {
        adapter.onFailure = { _ in
            DispatchQueue.main.async { _ = ReaderOp.lost.send(key) }
        }
        adapter.onRaw = { text in
            if !ReaderOp.receive.send(key, text) { _ = ReaderOp.lost.send(key) }
        }
        adapter.allowNavigation = { [weak self] url in
            guard let self, self.key?.matches(key) == true else { return false }
            if firstNavigation {
                firstNavigation = false
                return true
            }
            guard ReaderOp.navigating.send(key, url), let next = self.key else { return false }
            return next.instance == key.instance && next.document == key.document && next.load > key.load
        }
        adapter.observeDocument = { [weak self] actual in
            guard let self else { return false }
            return observe(key, actual)
        }
    }

    func observe(_ key: ReaderKey, _ actual: String) -> Bool {
        if ReaderOp.document.send(key, actual) { return true }
        _ = ReaderOp.lost.send(key)
        return false
    }

    private func send(_ text: String, _ adapter: ReaderAdapter, _ key: ReaderKey) -> Bool {
        guard let web = adapter.loader.view, adapter.loader.active, web.url?.absoluteString == ReaderScope.top,
              text.utf16.count <= 1024 * 1024 else { return false }
        adapter.post(text, to: web) { accepted in
            if !accepted { DispatchQueue.main.async { _ = ReaderOp.lost.send(key) } }
        }
        return true
    }

    private func hide() {
        prepared = nil
        if let web = adapter?.loader.view { container?.hide(web) }
    }

    private func place(_ key: ReaderKey, _ control: ReaderControl) -> Bool {
        guard let seq = control.seq, let host, let web = adapter?.loader.view,
              let container, container.superview === host, web.superview === container else { return false }
        var measured: ReaderPlacement?
        if let layout = control.layout {
            guard let placement = ReaderPlacement(layout, in: host) else { return false }
            measured = placement
        }
        if control.kind == "prepare" {
            prepared = (seq, measured)
            DispatchQueue.main.async { [weak self] in
                guard let self, self.key?.matches(key) == true, prepared?.seq == seq else { return }
                _ = ReaderOp.layoutReady.send(key.numbered(seq))
            }
            return true
        }
        guard let pending = prepared, pending.seq == seq, pending.placement == measured else { return false }
        prepared = nil
        container.apply(measured, web: web)
        return true
    }
}

// Rust 固定符号只在 UIKit 主线程同步调用。指针的借用期止于本函数返回。
@_cdecl("chimera_reader_deliver")
@MainActor
func chimeraReaderDeliver(_ key: ReaderKey, _ bytes: UnsafePointer<UInt8>, _ len: Int) -> Int32 {
    guard Thread.isMainThread, (1...8 * 1024 * 1024).contains(len) else { return 0 }
    return ReaderPort.accept(key, Data(bytes: bytes, count: len)) ? 1 : 0
}
