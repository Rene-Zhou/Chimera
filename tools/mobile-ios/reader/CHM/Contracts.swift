import Foundation

/// 直接经过 Swift / C / Rust，未经过 WKWebView。独立会话，不计入视图交付统计。
@MainActor
enum Contracts {
    static func run() async throws -> Int {
        let book = try await RustBook.open(.readerCss)
        do {
            let count = try await check(book)
            try await book.shutdown()
            return count
        } catch {
            try? await book.shutdown()
            throw error
        }
    }

    private static func check(_ book: RustBook) async throws -> Int {
        var count = 0
        func expect(_ ok: Bool) throws {
            guard ok else { throw ProbeError.invalid }
            count += 1
        }
        let prefix = book.scope.prefix
        func request(_ suffix: String, _ method: String = "GET", _ range: String? = nil) throws -> RustStream {
            try book.submit(prefix + suffix, method, range)
        }
        let partial = try request("tall.png", "GET", "bytes=7-789")
        let response = try await partial.head()
        try expect(response.status == 206 && response.headers["content-range"] == "bytes 7-789/2427")
        try expect(response.headers["content-length"] == "783" && response.headers["accept-ranges"] == "bytes")
        let first = try await partial.next()
        let second = try await partial.next()
        try expect(first?.count == 512 && second?.count == 271)
        try expect(try await partial.next() == nil)
        partial.end(cancel: false)

        let full = try request("tall.png")
        try expect(try await full.head().status == 200)
        let block = try await full.next()
        let next = try await full.next()
        guard let first, let second, let block, let next else { throw ProbeError.invalid }
        try expect(first + second == (block + next)[7...789])
        full.end(cancel: true)
        full.end(cancel: true)
        try expect(!full.canReadAfterRevocation())

        let head = try request("tall.png", "HEAD", "bytes=7-789")
        let headOnly = try await head.head()
        try expect(headOnly.status == 206 && headOnly.headers == response.headers)
        try expect(try await head.next() == nil)
        head.end(cancel: false)
        let invalid = try request("tall.png", "GET", "bytes=9-2")
        let error = try await invalid.head()
        try expect(error.status == 416 && error.headers["content-range"] == "bytes */2427")
        try expect(try await invalid.next() == nil)
        invalid.end(cancel: false)

        let old = try request("index.htm")
        try await old.wait()
        try book.navigate(prefix + "index.htm?")
        try expect(book.page.query == "" && !old.canClaimAfterRevocation())
        old.end(cancel: true)
        let pending = try request("tall.png")
        try expect(try await pending.head().status == 200)
        try book.reload(2)
        try expect(!pending.canReadAfterRevocation())
        pending.end(cancel: true)
        let denied = try book.submit("chm://localhost/outside", "GET", nil)
        try expect(try await denied.head().status == 403)
        denied.end(cancel: false)
        return count
    }
}
