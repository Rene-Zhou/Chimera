import WebKit

struct ReaderHead: Decodable {
    let status: Int
    let headers: [String: String]
}

@MainActor
protocol ReaderStream: AnyObject {
    func head(hold: Bool) async throws -> ReaderHead
    func next() async throws -> Data?
    func end(cancel: Bool)
}

struct OfflineResponse: Sendable {
    let type: String
    let policy: String
    let data: Data
}

/// 仅用于固定外壳、合成响应和本地拒绝。CHM 模式的正文直接使用 RustStream。
@MainActor
private final class LocalStream: ReaderStream {
    let address: String
    let status: Int
    let read: OfflineScheme.Read
    private var data = Data()
    private var offset = 0

    init(_ address: String, status: Int, read: @escaping OfflineScheme.Read) {
        self.address = address
        self.status = status
        self.read = read
    }

    func head(hold: Bool) async throws -> ReaderHead {
        if hold { try await Task.sleep(for: .seconds(12)) }
        let response = status == 200 ? try await read(address) : nil
        data = response?.data ?? Data()
        return ReaderHead(status: response == nil && status == 200 ? 403 : status, headers: [
            "content-type": response?.type ?? "text/plain", "content-length": String(data.count),
            "cache-control": "no-store", "x-content-type-options": "nosniff",
            "referrer-policy": "no-referrer",
            "content-security-policy": response?.policy ?? "default-src 'none'; frame-ancestors 'none'"
        ])
    }

    func next() -> Data? {
        guard offset < data.count else { return nil }
        let start = offset
        offset = min(offset + 16 * 1024, data.count)
        return data.subdata(in: start..<offset)
    }

    func end(cancel: Bool) {}
}

/// 一份视图一个加载器。所有任务登记、stop、撤销和 WebKit 回调串行在主线程。
@MainActor
final class OfflineScheme: NSObject, WKURLSchemeHandler {
    typealias Read = @Sendable (String) async throws -> OfflineResponse?
    typealias Submit = @MainActor (String, String, String?) throws -> any ReaderStream
    let scope: ReaderScope
    weak var view: WKWebView?
    private let read: Read
    private let submit: Submit?
    private struct Work {
        let stream: any ReaderStream
        let task: Task<Void, Never>
        @MainActor func cancel() {
            task.cancel()
            stream.end(cancel: true)
        }
    }
    private var pending: [ObjectIdentifier: Work] = [:]
    private var topStarted = false
    private var approvedDocument: (key: ObjectIdentifier, address: String)?
    private(set) var active = true
    private(set) var page: String?
    private(set) var delivered = 0
    private(set) var stopped = 0
    private(set) var cancelled = 0
    private(set) var denied = 0
    private(set) var chunks = 0
    private(set) var resources: [String: Int] = [:]
    private(set) var dropped = 0
    var holdPage = false
    var inflight: Int { pending.count }
    var onChange: (() -> Void)?

    init(scope: ReaderScope, read: @escaping Read, submit: Submit? = nil) {
        self.scope = scope
        self.read = read
        self.submit = submit
    }

    func replace(with address: String?) {
        approvedDocument = nil
        let removed = pending
        pending.removeAll()
        cancelled += removed.count
        for work in removed.values { work.cancel() }
        page = address
        holdPage = false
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
        let method = task.request.httpMethod ?? ""
        let top = address == ReaderScope.top && !topStarted && page == nil
        let shell = top || (topStarted && address == ReaderScope.style)
        let content = page != nil && scope.suffix(address) != nil
        if top { topStarted = true }
        let stream: any ReaderStream
        if content, let submit {
            do {
                stream = try submit(address, method, task.request.value(forHTTPHeaderField: "Range"))
            } catch {
                task.didFailWithError(URLError(.badServerResponse))
                return
            }
        } else {
            let status = method != "GET" && method != "HEAD" ? 405 : (shell || content ? 200 : 403)
            stream = LocalStream(address, status: status, read: read)
        }
        let hold = holdPage && address == page
        let work = Task { [weak self] in
            guard let self else { return }
            @MainActor func live() -> Bool {
                active && !Task.isCancelled && pending[key]?.stream === stream && view === webView
            }
            guard live() else { return }
            do {
                let head = try await stream.head(hold: hold)
                guard live() else { return }
                guard let headers = HTTPURLResponse(url: url, statusCode: head.status, httpVersion: "HTTP/1.1",
                                                    headerFields: head.headers) else { throw URLError(.badServerResponse) }
                if head.status >= 400 { denied += 1 }
                if head.status == 200, method == "GET", top || address == page, headers.mimeType == "text/html" {
                    approvedDocument = (key, address)
                }
                task.didReceive(headers)
                if method == "GET" {
                    while live() {
                        await Task.yield()
                        guard live(), let data = try await stream.next() else { break }
                        guard live() else { return }
                        if content { chunks += 1 }
                        task.didReceive(data)
                    }
                }
                guard live() else { return }
                pending.removeValue(forKey: key)
                stream.end(cancel: false)
                delivered += 1
                if content, method == "GET", head.status == 200, let type = headers.mimeType {
                    resources[type, default: 0] += 1
                }
                task.didFinish()
            } catch {
                guard live() else { dropped += 1; onChange?(); return }
                pending.removeValue(forKey: key)
                if approvedDocument?.key == key { approvedDocument = nil }
                stream.end(cancel: true)
                task.didFailWithError(URLError(.badServerResponse))
            }
            onChange?()
        }
        pending[key] = Work(stream: stream, task: work)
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
