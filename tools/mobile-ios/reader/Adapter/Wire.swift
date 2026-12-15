import Foundation

/// 仅作内存匹配。每份视图持有独立的地址前缀和消息绑定。
struct ReaderScope: Sendable {
    static let top = "chimera-reader://localhost/index.html"
    static let style = "chimera-reader://localhost/reader.css"
    let prefix: String
    let bind: String

    init(prefix: String, bind: String) {
        self.prefix = prefix
        self.bind = bind
    }

    init(book: String) {
        bind = UUID().uuidString
        precondition(book.utf8.count == 64 && book.utf8.allSatisfy { (48...57).contains($0) || (97...102).contains($0) })
        let bytes = Data((0..<32).map { _ in UInt8.random(in: 0...255) })
        let token = bytes.base64EncodedString().replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "+", with: "-").replacingOccurrences(of: "=", with: "")
        prefix = "chm://localhost/\(book)/\(token)/"
    }

    /// 只接受宿主解析后的完整、原样地址。由调用方的固定资源表决定允许的后缀。
    func suffix(_ url: String) -> String? {
        guard url.utf8.count <= 16 * 1024 + 512, url.hasPrefix(prefix) else { return nil }
        return String(url.dropFirst(prefix.count))
    }
}

struct ReaderTarget: Equatable {
    let path: String
    let query: String?
    var suffix: String { String(path.dropFirst()) + (query.map { "?" + $0 } ?? "") }
}

/// 只解码实验宿主实际消费的字段，不把正文消息交给原生命令分派。
struct ReaderEvent: Decodable {
    let r: Int
    let kind: String
    let bind: String?
    let seq: Int?
    let bridge: Int?
    let doc: Int?
    let load: Int?
    let phase: String?
    let match: Bool?
    let via: String?
    let reveal: String?
    let position: String?
    let reason: String?
    let message: Message?

    enum Message: Decodable {
        case ready(ReaderTarget, String)
        case theme(Int)
        case reveal(Int, Bool, String)
        case navigate(String, Bool)
        case position(String)
        case ignored

        private enum Field: CodingKey {
            case type, payload, path, query, title, requestId, found, resolvedBy, href, newTab, locator, book
        }

        init(from decoder: Decoder) throws {
            let message = try decoder.container(keyedBy: Field.self)
            let p = try message.nestedContainer(keyedBy: Field.self, forKey: .payload)
            switch try message.decode(String.self, forKey: .type) {
            case "ready":
                // 缺字段不能等同于显式 null，空查询也必须保留。
                let query = try p.decodeNil(forKey: .query) ? nil : p.decode(String.self, forKey: .query)
                self = .ready(ReaderTarget(path: try p.decode(String.self, forKey: .path), query: query),
                              try p.decode(String.self, forKey: .title))
            case "themeApplied":
                self = .theme(try p.decode(Int.self, forKey: .requestId))
            case "revealResult":
                self = .reveal(try p.decode(Int.self, forKey: .requestId), try p.decode(Bool.self, forKey: .found),
                               try p.decode(String.self, forKey: .resolvedBy))
            case "navigate":
                self = .navigate(try p.decode(String.self, forKey: .href), try p.decode(Bool.self, forKey: .newTab))
            case "position":
                let locator = try p.nestedContainer(keyedBy: Field.self, forKey: .locator)
                self = locator.contains(.book) ? .ignored : .position(try locator.decode(String.self, forKey: .path))
            default: self = .ignored
            }
        }
    }
}

/// 每个 WebView 新建一个实例。序号只在当前绑定内有效，doc 与 load 各自单调推进。
struct ReaderWire {
    let scope: ReaderScope
    private(set) var booted = false
    private(set) var attached = false
    private(set) var doc = 0
    private(set) var load = 0
    private var awaitingReload = false
    private var incoming = 0
    private var outgoing = 0
    private let maxID = 9_007_199_254_740_991

    init(scope: ReaderScope) { self.scope = scope }

    // WebKit 已开始重载，父页要等 iframe load 才能切换端口和加载代次。
    mutating func beginReload() {
        awaitingReload = true
    }

    /// 原生下行的异步完成也可能在重载或换页后才到达。
    func current(doc: Int, load: Int) -> Bool {
        !awaitingReload && self.doc == doc && self.load == load
    }

    mutating func command(_ kind: String, _ fields: [String: Any]) -> String? {
        guard booted, outgoing < maxID else { return nil }
        var object = fields
        switch kind {
        case "init":
            guard outgoing == 0 else { return nil }
            object["prefix"] = scope.prefix
        case "load":
            guard attached, doc < maxID else { return nil }
            object["doc"] = doc + 1
        case "theme", "unload", "confirm", "content":
            guard attached, doc > 0 else { return nil }
            object["doc"] = doc
            if kind == "confirm" || kind == "content" { object["load"] = load }
        default: return nil
        }
        object["bind"] = scope.bind
        object["kind"] = kind
        object["r"] = 1
        object["seq"] = outgoing + 1
        guard JSONSerialization.isValidJSONObject(object),
              let data = try? JSONSerialization.data(withJSONObject: object),
              let text = String(data: data, encoding: .utf8), text.utf16.count <= 1 << 20 else { return nil }
        outgoing += 1
        if kind == "load" { doc += 1; load = 1; awaitingReload = false }
        return text
    }

    mutating func accept(_ text: String) -> ReaderEvent? {
        guard text.utf16.count <= 4 << 20,
              let e = try? JSONDecoder().decode(ReaderEvent.self, from: Data(text.utf8)), e.r == 1 else { return nil }
        if e.kind == "boot" {
            guard !booted, e.bind == nil, e.seq == nil, e.doc == nil else { return nil }
            booted = true
            return e
        }
        guard outgoing > 0, e.bind == scope.bind, let seq = e.seq, seq > incoming, seq <= maxID else { return nil }
        if !attached {
            guard e.kind == "attached", seq == 1, e.bridge == 1, e.doc == nil else { return nil }
            attached = true
        } else {
            guard doc > 0, e.doc == doc else { return nil }
            switch e.kind {
            case "content":
                guard !awaitingReload, e.message != nil, e.load == load else { return nil }
            case "state":
                switch e.phase {
                case "loading":
                    if let next = e.load {
                        guard next == load + 1 else { return nil }
                        load = next
                        awaitingReload = false
                    } else if load != 1 { return nil }
                case "failed", "unloaded":
                    guard e.load == nil || e.load == load else { return nil }
                case "ready", "shown", "degraded":
                    guard !awaitingReload, e.load == load else { return nil }
                default: return nil
                }
            default: return nil
            }
        }
        incoming = seq
        return e
    }
}
