import Foundation

enum ProbeError: Error { case invalid }

/// nil 仅表示 Read 尚未就绪，空 Data 表示成功或 EOF。缓冲区不跨调用借用。
private func invoke(_ key: ProbeKey, _ op: String, _ fields: [String: Any] = [:]) throws -> Data? {
    var command = fields
    command["op"] = op
    let input = try JSONSerialization.data(withJSONObject: command, options: .withoutEscapingSlashes)
    let size = op == "Read" ? 512 : 64 * 1024
    guard input.count <= size else { throw ProbeError.invalid }
    var buffer = Data(count: size)
    buffer.replaceSubrange(0..<input.count, with: input)
    let n = buffer.withUnsafeMutableBytes { bytes in
        Int(chimera_ios_probe(key, bytes.bindMemory(to: UInt8.self).baseAddress, input.count, size))
    }
    if n == -2 && op == "Read" { return nil }
    guard (0...size).contains(n) else { throw ProbeError.invalid }
    return buffer.prefix(n)
}

private func control(_ key: ProbeKey, _ op: String, _ fields: [String: Any] = [:]) throws -> Data {
    guard let value = try invoke(key, op, fields) else { throw ProbeError.invalid }
    return value
}

/// 只有值类型身份进入后台。阻塞等待不占用主线程或 Swift 协作线程池。
private func background<T: Sendable>(_ action: @escaping @Sendable () throws -> T) async throws -> T {
    try await withCheckedThrowingContinuation { continuation in
        DispatchQueue.global(qos: .userInitiated).async {
            continuation.resume(with: Result(catching: action))
        }
    }
}

@MainActor
final class RustBook {
    enum Fixture: String { case readerCss = "ReaderCss", anchors = "Anchors" }
    struct Page: Decodable {
        let doc: UInt64
        var load: UInt64
        let url: String
        let path: String
        let query: String?
        let fragment: String?
        var target: ReaderTarget { ReaderTarget(path: path, query: query) }
        // #fragment 只用于 reveal，交给 WebKit 的资源地址保留原始问号和转义。
        var address: String { String(url.prefix { $0 != "#" }) }
    }
    private struct Mount: Decodable {
        let instance: UInt64
        let prefix: String
        let bind: String
        let page: Page
        let toc: [String]
    }

    let scope: ReaderScope
    let toc: [String]
    private(set) var page: Page
    private let instance: UInt64
    private var number: UInt64 = 0
    private var closed = false
    private var key: ProbeKey { ProbeKey(instance: instance, doc: page.doc, load: page.load, number: number) }

    private init(_ mount: Mount) {
        scope = ReaderScope(prefix: mount.prefix, bind: mount.bind)
        instance = mount.instance
        page = mount.page
        toc = mount.toc
    }

    static func open(_ fixture: Fixture) async throws -> RustBook {
        let mount = try await background {
            let bytes = try control(ProbeKey(), "Open", ["fixture": fixture.rawValue])
            return try JSONDecoder().decode(Mount.self, from: bytes)
        }
        return RustBook(mount)
    }

    func navigate(_ href: String) throws {
        guard scope.suffix(href) != nil else { throw ProbeError.invalid }
        let bytes = try control(key, "Navigate", ["href": href])
        page = try JSONDecoder().decode(Page.self, from: bytes)
    }

    func reload(_ next: UInt64) throws {
        _ = try control(key, "Reload", ["next": next])
        page.load = next
    }

    func submit(_ uri: String, _ method: String, _ range: String?) throws -> RustStream {
        guard !closed, number < .max, uri.utf8.count <= scope.prefix.utf8.count + 16384,
              method.utf8.count <= 16, (range?.utf8.count ?? 0) <= 128 else { throw ProbeError.invalid }
        number += 1
        var fields = ["method": method, "uri": uri]
        fields["range"] = range
        let bytes = try control(key, "Submit", fields)
        return RustStream(key: key, refusal: bytes)
    }

    /// 先同步撤销，旧视图不再能取数据。必须等后台 join 后才能打开另一本书。
    func unmount() throws {
        guard !closed else { return }
        _ = try control(key, "Unmount")
        closed = true
    }

    func shutdown() async throws {
        try unmount()
        let closing = key
        _ = try await background { try control(closing, "Shutdown") }
    }
}

@MainActor
final class RustStream: ReaderStream {
    private let key: ProbeKey
    private let refusal: Data
    private var ended = false

    init(key: ProbeKey, refusal: Data) {
        self.key = key
        self.refusal = refusal
    }

    func wait(hold: Bool = false) async throws {
        let ticket = key
        _ = try await background { try control(ticket, "Wait") }
        // 专项对照让真实就绪通知在新页揭开后才返回。即便 stop 先到，排队的回调
        // 也会执行，必须在领取响应头和触碰 WebKit 之前丢弃。
        if hold {
            await withCheckedContinuation { continuation in
                DispatchQueue.main.asyncAfter(deadline: .now() + 4) { continuation.resume() }
            }
        }
        try Task.checkCancellation()
        guard !ended else { throw ProbeError.invalid }
    }

    func head(hold: Bool = false) async throws -> ReaderHead {
        if !refusal.isEmpty { return try JSONDecoder().decode(ReaderHead.self, from: refusal) }
        try await wait(hold: hold)
        return try JSONDecoder().decode(ReaderHead.self, from: control(key, "Head"))
    }

    func next() async throws -> Data? {
        guard refusal.isEmpty else { return nil }
        while !ended {
            if let chunk = try invoke(key, "Read") { return chunk.isEmpty ? nil : chunk }
            try await wait()
        }
        throw ProbeError.invalid
    }

    func end(cancel: Bool) {
        guard !ended else { return }
        ended = true
        if refusal.isEmpty { _ = try? control(key, cancel ? "Cancel" : "Release") }
    }

    // 专项检查直接用旧编号穿过 ABI，避免只验证 Swift 的 ended 标记。
    func canReadAfterRevocation() -> Bool {
        do { _ = try invoke(key, "Read"); return true } catch { return false }
    }
    func canClaimAfterRevocation() -> Bool {
        (try? control(key, "Head")) != nil
    }
}
