import WebKit

struct OfflineResponse: Sendable {
    let type: String
    let policy: String
    let data: Data

    func headers(_ url: URL, status: Int) -> HTTPURLResponse? {
        HTTPURLResponse(url: url, statusCode: status, httpVersion: "HTTP/1.1", headerFields: [
            "Content-Type": type, "Content-Length": String(data.count),
            "Cache-Control": "no-store", "X-Content-Type-Options": "nosniff",
            "Referrer-Policy": "no-referrer", "Content-Security-Policy": policy
        ])
    }
}

/// 一份视图一个加载器。所有任务登记、stop、撤销和 WebKit 回调串行在主线程。
@MainActor
final class OfflineScheme: NSObject, WKURLSchemeHandler {
    typealias Read = @Sendable (String) async throws -> OfflineResponse?
    let scope: ReaderScope
    weak var view: WKWebView?
    private let read: Read
    private var pending: [ObjectIdentifier: Task<Void, Never>] = [:]
    private var topStarted = false
    private var approvedDocument: (key: ObjectIdentifier, address: String)?
    private(set) var active = true
    private(set) var page: String?
    private(set) var delivered = 0
    private(set) var stopped = 0
    private(set) var cancelled = 0
    private(set) var denied = 0
    var inflight: Int { pending.count }
    var onChange: (() -> Void)?

    init(scope: ReaderScope, read: @escaping Read) {
        self.scope = scope
        self.read = read
    }

    func replace(with target: ReaderTarget?) {
        approvedDocument = nil
        for task in pending.values { task.cancel() }
        cancelled += pending.count
        pending.removeAll()
        page = target.map { scope.prefix + $0.suffix }
    }

    func revoke() {
        active = false
        onChange = nil
        replace(with: nil)
    }

    /// iPadOS 自定义协议的导航回调可能只带 URLResponse。以本加载器刚交付的 200 为准。
    func consumeDocument(_ address: String) -> Bool {
        guard active, approvedDocument?.address == address else { return false }
        approvedDocument = nil
        return true
    }

    func webView(_ webView: WKWebView, start task: any WKURLSchemeTask) {
        guard active, view === webView, let url = task.request.url else {
            task.didFailWithError(URLError(.cancelled))
            return
        }
        let address = url.absoluteString
        let key = ObjectIdentifier(task)
        let method = task.request.httpMethod
        let top = address == ReaderScope.top && !topStarted && page == nil
        let allowed = top || (topStarted && address == ReaderScope.style)
            || (page != nil && scope.suffix(address) != nil)
        if top { topStarted = true }
        pending[key] = Task { [weak self, read] in
            guard !Task.isCancelled else { return }
            let response: OfflineResponse?
            do {
                if allowed, method == "GET" || method == "HEAD" {
                    response = try await read(address)
                } else {
                    response = nil
                }
            } catch {
                response = nil
            }
            guard let self else { return }
            // ObjectIdentifier 只在对象活着时唯一。旧任务本身的取消位也必须检查。
            @MainActor func live() -> Bool { active && !Task.isCancelled && pending[key] != nil && view === webView }
            guard live() else { return }
            let status = method != "GET" && method != "HEAD" ? 405 : (response == nil ? 403 : 200)
            let result = response ?? OfflineResponse(type: "text/plain", policy: "default-src 'none'; frame-ancestors 'none'", data: Data())
            if response == nil { denied += 1 }
            guard let headers = result.headers(url, status: status) else {
                pending.removeValue(forKey: key)
                task.didFailWithError(URLError(.badServerResponse))
                return
            }
            if status == 200, method == "GET", top || address == page,
               result.type == "text/html; charset=utf-8" {
                approvedDocument = (key, address)
            }
            task.didReceive(headers)
            if method == "GET" {
                for offset in stride(from: 0, to: result.data.count, by: 16 * 1024) {
                    await Task.yield()
                    guard live() else { return }
                    task.didReceive(result.data.subdata(in: offset..<min(offset + 16 * 1024, result.data.count)))
                }
            }
            guard live() else { return }
            pending.removeValue(forKey: key)
            delivered += 1
            task.didFinish()
            onChange?()
        }
        onChange?()
    }

    func webView(_ webView: WKWebView, stop task: any WKURLSchemeTask) {
        let key = ObjectIdentifier(task)
        guard webView === view, let work = pending.removeValue(forKey: key) else { return }
        if approvedDocument?.key == key { approvedDocument = nil }
        work.cancel()
        stopped += 1
        onChange?()
    }
}
