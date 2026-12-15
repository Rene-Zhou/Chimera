import Foundation

enum ReaderFailure: Error { case refused, expired }

extension ReaderKey {
    func numbered(_ value: UInt64) -> Self {
        var key = self
        key.number = value
        return key
    }

    func matches(_ other: Self) -> Bool {
        generation == other.generation && instance == other.instance &&
            document == other.document && load == other.load
    }
}

// 值与 ios/abi.rs 配对。除 wait 和 join 外均由主线程串行调用。
enum ReaderOp: UInt32 {
    case boot = 1, receive, document, navigating, layoutReady, lost, destroyed, removalReady
    case tick, focus, save, join, back
    #if CHIMERA_READING_FLOW
    case install = 14, retire
    #endif
    case submit = 20, wait, head, read, cancel, release

    func call(_ key: ReaderKey, _ input: Data = Data(), capacity: Int = 1) throws -> Data? {
        let size = max(capacity, input.count)
        guard size <= (self == .receive ? 12 * 1024 * 1024 : 64 * 1024) else { throw ReaderFailure.refused }
        var bytes = input
        bytes.count = size
        let n = bytes.withUnsafeMutableBytes {
            Int(chimera_reader_event(key, rawValue, $0.bindMemory(to: UInt8.self).baseAddress, input.count, size))
        }
        if self == .read && n == -2 { return nil }
        guard (0...size).contains(n) else { throw ReaderFailure.refused }
        return bytes.prefix(n)
    }

    func send(_ key: ReaderKey, _ text: String = "") -> Bool {
        (try? call(key, Data(text.utf8))) != nil
    }
}

func readerBackground<T: Sendable>(_ action: @escaping @Sendable () throws -> T) async throws -> T {
    try await withCheckedThrowingContinuation { continuation in
        DispatchQueue.global(qos: .userInitiated).async {
            continuation.resume(with: Result(catching: action))
        }
    }
}

/// 每个请求持有提交当时的完整绑定。后台只等待通知，主线程才领取响应。
@MainActor
final class PortStream: ReaderStream {
    let ticket: ReaderKey
    private let refusal: ReaderHead?
    private var ended = false

    init(_ key: ReaderKey, _ url: String, _ method: String, _ range: String?) throws {
        guard url.utf8.count <= 16 * 1024 + 512, method.utf8.count <= 16,
              (range?.utf8.count ?? 0) <= 128 else { throw ReaderFailure.refused }
        var fields = ["uri": url, "method": method]
        fields["range"] = range
        let input = try JSONEncoder().encode(fields)
        guard let result = try ReaderOp.submit.call(key, input, capacity: 4096) else { throw ReaderFailure.refused }
        refusal = result.isEmpty ? nil : try JSONDecoder().decode(ReaderHead.self, from: result)
        ticket = key
    }

    func wait() async throws {
        let key = ticket
        try await readerBackground { _ = try ReaderOp.wait.call(key) }
        try Task.checkCancellation()
        guard !ended else { throw ReaderFailure.expired }
    }

    func claim() throws -> ReaderHead {
        guard !ended, let data = try ReaderOp.head.call(ticket, capacity: 65536) else { throw ReaderFailure.expired }
        return try JSONDecoder().decode(ReaderHead.self, from: data)
    }

    func head(hold: Bool) async throws -> ReaderHead {
        if let refusal { return refusal }
        try await wait()
        return try claim()
    }

    func next() async throws -> Data? { try await next(limit: 16 * 1024) }

    func next(limit: Int) async throws -> Data? {
        guard (1...65536).contains(limit) else { throw ReaderFailure.refused }
        if refusal != nil { return nil }
        while !ended {
            if let data = try ReaderOp.read.call(ticket, capacity: limit) {
                return data.isEmpty ? nil : data
            }
            try await wait()
        }
        throw ReaderFailure.expired
    }

    func end(cancel: Bool) {
        guard !ended else { return }
        ended = true
        guard refusal == nil else { return }
        // WebKit 可在同步布局或销毁期间发出 stop。先使任务失效，交接后再按原票据释放。
        // Rebind / Destroy 返回前 Rust 也会摘除旧流，重复释放无副作用。
        let op: ReaderOp = cancel ? .cancel : .release
        if ReaderPort.delivering {
            DispatchQueue.main.async { [ticket] in _ = op.send(ticket) }
        } else {
            _ = op.send(ticket)
        }
    }
}
