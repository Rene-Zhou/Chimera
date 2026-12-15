import WebKit

// 只编入验收应用，不能从书页或固定父页触达。
enum ProbeOp: UInt32 {
    case prepare = 1, start, mount, update, poll, unmount, wait, clear, shutdown

    @discardableResult
    func call(_ value: [String: Any] = [:]) throws -> Data {
        let input = try JSONSerialization.data(withJSONObject: value)
        var buffer = input
        let capacity = 256 * 1024
        buffer.count = capacity
        let n = buffer.withUnsafeMutableBytes {
            Int(chimera_reader_port_probe(rawValue, $0.bindMemory(to: UInt8.self).baseAddress, input.count, capacity))
        }
        guard (0...capacity).contains(n) else { throw ReaderFailure.refused }
        return buffer.prefix(n)
    }

    func background() async throws -> Data {
        try await readerBackground { try call() }
    }
}

/// 故障只在 Swift 交接边界注入，父页、正文、Rust 调度和期限均不改动。
@MainActor
final class CheckedPort: ReaderPort {
    var rejectNext = false
    var rejectPartialInit = false
    var wrongDocument = false
    var holdRemoval = false
    var holdContent = false
    var heldURL: String?
    var held: ReaderKey?
    var oldOnRefusal: ReaderKey?
    var removed: ReaderKey?
    var observed = 0, applied = 0, destroyed = 0, created = 0
    var onMain = true
    var results = [String]()

    override func deliver(_ key: ReaderKey, _ control: ReaderControl) -> Bool {
        onMain = onMain && Thread.isMainThread
        // 迟到信封专项保留真实主帧握手。截住 load，避免真实正文与合成序列竞争。
        if holdContent, control.kind == "post", let url = control.url {
            heldURL = url
            return true
        }
        if rejectNext && control.kind == "rebind" {
            rejectNext = false
            oldOnRefusal = self.key
            return false
        }
        let accepted = super.deliver(key, control)
        if accepted {
            if control.kind == "init" {
                created += 1
                if rejectPartialInit { return false }
            }
            if control.kind == "apply" { applied += 1 }
        }
        return accepted
    }

    override func observe(_ key: ReaderKey, _ actual: String) -> Bool {
        observed += 1
        return super.observe(key, wrongDocument ? actual + "?mismatch" : actual)
    }

    override func acknowledge(_ key: ReaderKey) {
        if holdRemoval {
            held = key
        } else {
            if removed?.matches(key) != true { destroyed += 1 }
            removed = key
            super.acknowledge(key)
        }
    }

    func releaseRemoval() {
        holdRemoval = false
        if let held {
            self.held = nil
            acknowledge(held)
        }
    }
}

typealias Object = [String: Any]

@MainActor
final class ProbeWindow {
    let port: CheckedPort
    let window: ReaderKey
    private let session: String
    private let book: String
    private var current = Object()
    private var seq = 0
    private var closing: Task<Void, Error>?

    static func open(in stage: UIView, shell: ReaderShell, rules: WKContentRuleList) async throws -> ProbeWindow {
        let data = try await ProbeOp.prepare.background()
        do {
            let value = try JSONSerialization.jsonObject(with: data)
            guard let fields = value as? Object, let session = fields["session"] as? String,
                  let book = fields["book"] as? String, let generation = fields["generation"] as? UInt64
            else { throw ReaderFailure.refused }
            let port = try CheckedPort(host: stage, generation: generation, shell: shell, rules: rules)
            try ProbeOp.start.call()
            return ProbeWindow(port, generation, session, book)
        } catch {
            _ = try? await ProbeOp.clear.background()
            throw error
        }
    }

    private init(_ port: CheckedPort, _ generation: UInt64, _ session: String, _ book: String) {
        self.port = port
        self.session = session
        self.book = book
        var key = ReaderKey()
        key.generation = generation
        window = key
        port.onSystem = { [weak port] in port?.results.append($0) }
    }

    func close() async throws {
        if let closing { return try await closing.value }
        // 场景断开会取消验收流程。清空、移除和 join 独立完成，重复退出共用结果。
        let task = Task { [port, window] in
            port.releaseRemoval()
            _ = try await ProbeOp.clear.background()
            _ = ReaderOp.tick.send(window)
            let deadline = ContinuousClock.now + .seconds(2)
            while port.key != nil {
                guard ContinuousClock.now < deadline else { throw ReaderFailure.expired }
                try await Task.sleep(for: .milliseconds(10))
            }
            try ProbeOp.shutdown.call()
            try await port.finish()
        }
        closing = task
        try await task.value
    }

    func page(chapter: Bool = false) -> Object {
        var locator = ["book": book, "path": chapter ? "/chapter.htm" : "/index.htm"]
        if chapter { locator["fragment"] = "after-image" }
        let query: Any = chapter ? "view=2&x=a%23b" : NSNull()
        let reveal: Any = chapter ? ["requestId": 3, "highlight": true] : NSNull()
        return ["locator":locator, "query":query, "background":"#ffffff", "reveal":reveal,
                "theme":["requestId":chapter ? 2 : 1, "css":"body { font-size: 22px; padding: 20px; }", "remap":NSNull()]]
    }

    func mount() async throws {
        try ProbeOp.mount.call(["session": session, "page":page()])
        let result = try await ProbeOp.wait.background()
        guard let id = try JSONSerialization.jsonObject(with: result) as? Object,
              id["doc"] as? Int == 1, id["load"] as? Int == 1 else { throw ReaderFailure.refused }
        current = id
        seq = 0
    }

    func update(_ change: Object) throws {
        seq += 1
        let data = try ProbeOp.update.call(["current":current, "seq":seq, "change":change])
        guard let id = try JSONSerialization.jsonObject(with: data) as? Object else { throw ReaderFailure.refused }
        current = id
    }

    func layout(_ visible: Bool?) throws {
        guard let visible else { try update(["kind":"layout","layout":NSNull()]); return }
        let viewport = ["x":10, "y":20, "width":600, "height":900]
        let masks = [["x":490,"y":20,"width":60,"height":90], ["x":520,"y":20,"width":90,"height":90]]
        let layout: Object = ["viewport":viewport, "rect":viewport, "visible":visible, "overlays":masks]
        try update(["kind":"layout","layout":layout])
    }

    func poll(_ reply: Object? = nil) throws -> [Object] {
        let data = try ProbeOp.poll.call(["reply":reply as Any? ?? NSNull()])
        guard let events = try JSONSerialization.jsonObject(with: data) as? [Object] else { throw ReaderFailure.refused }
        return events
    }

    func until(_ test: (Object) -> Bool) async throws {
        let deadline = ContinuousClock.now + .seconds(8)
        while ContinuousClock.now < deadline {
            for event in try poll() {
                if test(event) { return }
                if event["kind"] as? String == "closed" { throw ReaderFailure.refused }
            }
            try await Task.sleep(for: .milliseconds(20))
        }
        throw ReaderFailure.expired
    }

    func present() async throws {
        try layout(false)
        var ready = false, theme = false, measured = false
        try await until {
            if $0["kind"] as? String == "layout" { measured = $0["visible"] as? Bool == false }
            switch ($0["message"] as? Object)?["type"] as? String {
            case "ready": ready = true
            case "themeApplied": theme = true
            default: break
            }
            return ($0["state"] as? Object)?["phase"] as? String == "shown"
        }
        guard ready, theme, measured else { throw ReaderFailure.refused }
        try layout(true)
        try await until { $0["kind"] as? String == "layout" && $0["visible"] as? Bool == true }
    }

    func unmount() async throws -> String {
        try ProbeOp.unmount.call(["current":current, "capture":true])
        let data = try await ProbeOp.wait.background()
        let result = try JSONSerialization.jsonObject(with: data, options: .fragmentsAllowed)
        if let value = result as? String { return value }
        guard let value = (result as? Object)?["position"] as? String else { throw ReaderFailure.refused }
        return value
    }
}

extension ProbeWindow {
    /// 只排队原文。每次交付重新取当前入口，模拟 WebKit 在换绑后才通知同一处理器。
    func delayedReady(reload: Bool) async throws -> Bool {
        port.holdContent = true
        defer {
            port.holdContent = false
            port.heldURL = nil
        }
        try await mount()
        try layout(false)
        try await until { $0["kind"] as? String == "layout" }
        guard let initial = port.key, let bind = current["bind"] as? String,
              let url = port.heldURL else { throw ReaderFailure.refused }
        func envelope(_ seq: Int, _ fields: Object) throws -> String {
            var event: Object = ["r": 1, "bind": bind, "seq": seq]
            event.merge(fields) { _, new in new }
            let data = try JSONSerialization.data(withJSONObject: event, options: .withoutEscapingSlashes)
            return String(decoding: data, as: UTF8.self)
        }
        let heading: Object = ["level": 2, "text": String(repeating: "目录", count: 120),
                               "locator": ["path": "/index.htm", "css": "body>h2"]]
        let payload: Object = ["path": "/index.htm", "query": NSNull(), "title": "Anchors",
                               "headings": Array(repeating: heading, count: 400)]
        let ready = try envelope(3, ["kind": "content", "doc": 1, "load": 1,
                                     "message": ["type": "ready", "payload": payload]])
        let state = try envelope(4, ["kind": "state", "doc": 1, "load": 1, "phase": "ready", "match": true])
        port.adapter?.onRaw?(try envelope(2, ["kind": "state", "doc": 1, "phase": "loading"]))
        guard (310_000...330_000).contains(ready.utf8.count),
              try poll().first?["seq"] as? Int == 2 else { throw ReaderFailure.refused }
        var loading: Object = ["kind": "state", "doc": reload ? 1 : 2, "phase": "loading"]
        if reload {
            guard ReaderOp.navigating.send(initial, url) else { throw ReaderFailure.refused }
            loading["load"] = 2
        } else {
            try update(["kind": "load", "page": page(chapter: true)])
            try layout(false)
            try await until { $0["kind"] as? String == "layout" }
        }
        guard let next = port.key, next.instance == initial.instance,
              next.document == (reload ? 1 : 2), next.load == (reload ? 2 : 1),
              port.adapter?.onRaw != nil else { throw ReaderFailure.refused }
        port.adapter?.onRaw?(ready)
        port.adapter?.onRaw?(state)
        port.adapter?.onRaw?(try envelope(5, loading))
        let batch = try poll()
        let event = batch.first
        let id = event?["current"] as? Object
        let passed = batch.count == 1 && event?["seq"] as? Int == 5 &&
            (event?["state"] as? Object)?["phase"] as? String == "loading" &&
            id?["doc"] as? UInt64 == next.document && id?["load"] as? UInt64 == next.load
        if port.adapter != nil { _ = ReaderOp.lost.send(next) }
        try await until { $0["kind"] as? String == "closed" }
        return passed
    }
}
