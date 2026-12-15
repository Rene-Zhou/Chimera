import Foundation

/// 固定父页及验收用主题。仅原合成目标额外包含按精确地址匹配的 anchors 响应。
struct SampleBook: Sendable {
    // 最后一条只对照包内的同一张图片，不用外网探测规则。
    static let rules = #"""
        [
          {"trigger":{"url-filter":"^https?://"},"action":{"type":"block"}},
          {"trigger":{"url-filter":"^wss?://"},"action":{"type":"block"}},
          {"trigger":{"url-filter":"^ftp://"},"action":{"type":"block"}},
          {"trigger":{"url-filter":"^chm://localhost/.*/blocked\\.png$"},"action":{"type":"block"}}
        ]
        """#

    static let home = ReaderTarget(path: "/index.htm", query: nil)
    static let empty = ReaderTarget(path: "/index.htm", query: "")
    static let chapter = ReaderTarget(path: "/chapter.htm", query: "view=2&x=a%23b")
    static let slow = ReaderTarget(path: "/slow.htm", query: nil)
    static let fragment = "after-image"
    static let link = chapter.suffix + "#" + fragment
    static let title = "sandbox + image + rule + CSP"
    let script: String
    let resources: [String: OfflineResponse]

    init(scope: ReaderScope) throws {
        func bytes(_ name: String) throws -> Data {
            guard let url = Bundle.main.url(forResource: name, withExtension: nil) else {
                throw CocoaError(.fileNoSuchFile)
            }
            return try Data(contentsOf: url)
        }
        let top = "default-src 'none'; script-src 'none'; style-src 'self'; frame-src chm://localhost; "
            + "worker-src 'none'; base-uri 'none'; form-action 'none'; object-src 'none'; frame-ancestors 'none'"
        script = String(decoding: try bytes("reader.js"), as: UTF8.self)
        let shell = [
            ReaderScope.top: OfflineResponse(type: "text/html; charset=utf-8", policy: top, data: try bytes("index.ios.html")),
            ReaderScope.style: OfflineResponse(type: "text/css; charset=utf-8", policy: top, data: try bytes("reader.css"))
        ]
        #if !CHM_PROBE
        let prefix = scope.prefix
        let book = "default-src \(prefix) data: blob: 'unsafe-inline' 'unsafe-eval'; connect-src 'none'; "
            + "object-src 'none'; form-action 'none'; base-uri 'none'; "
            + "frame-ancestors chimera-reader://localhost chm://localhost; "
            + "sandbox allow-scripts; worker-src 'none'; frame-src \(prefix)"
        func page(_ name: String) throws -> OfflineResponse {
            let html = String(decoding: try bytes(name), as: UTF8.self)
                .replacingOccurrences(of: "<head>", with: """
                    <head><script src="\(prefix)_chimera/bridge.js"></script>
                    <meta name="viewport" content="width=device-width, initial-scale=1">
                    """)
                .replacingOccurrences(of: "chapter.htm#after-image", with: "chapter.htm?view=2&amp;x=a%23b#after-image")
                .replacingOccurrences(of: "</body>", with: """
                    <button onclick="location.reload()">重新加载正文</button>
                    <script>
                    let isolated = false, positive = false, blocked = false, policy = false;
                    try { void parent.document; } catch (e) { isolated = e.name === 'SecurityError'; }
                    function report() {
                      if (!isolated || self.origin !== 'null' || document.referrer || globalThis.chimeraReaderReceive ||
                          globalThis.webkit?.messageHandlers?.chimeraReader || globalThis.__TAURI_INTERNALS__)
                        document.title = 'isolation';
                      else if (!positive) document.title = 'positive';
                      else if (!blocked) document.title = 'rule';
                      else if (!policy) document.title = 'policy';
                      else document.title = '\(Self.title)';
                    }
                    addEventListener('securitypolicyviolation', event => {
                      if (event.isTrusted && event.disposition === 'enforce' &&
                          event.effectiveDirective === 'img-src') policy = true;
                      report();
                    });
                    addEventListener('load', report);
                    </script>
                    <img hidden src="positive.png" onload="positive = true">
                    <img hidden src="blocked.png" onerror="blocked = true">
                    <img hidden src="chm://localhost/outside.png">
                    </body>
                    """)
            return OfflineResponse(type: "text/html; charset=utf-8", policy: book, data: Data(html.utf8))
        }
        let index = try page("index.htm")
        let image = OfflineResponse(type: "image/png", policy: book, data: try bytes("tall.png"))
        resources = shell.merging([
            prefix + "_chimera/bridge.js": OfflineResponse(type: "text/javascript; charset=utf-8", policy: book,
                                                          data: try bytes("bridge.js")),
            prefix + "tall.png": image,
            prefix + "positive.png": image,
            prefix + "blocked.png": image,
            prefix + Self.home.suffix: index,
            prefix + Self.empty.suffix: index,
            prefix + Self.chapter.suffix: try page("chapter.htm"),
            prefix + Self.slow.suffix: index
        ]) { first, _ in first }
        #else
        resources = shell
        #endif
    }

    /// CHMProbe 只从这里读取父页和父页样式。
    func read(_ address: String) async throws -> OfflineResponse? {
        try Task.checkCancellation()
        return resources[address]
    }

    static func theme(_ id: Int, dark: Bool) -> [String: Any] {
        let paper = dark ? "#2e3440" : "#f4f7fb"
        let ink = dark ? "#eceff4" : "#2e3440"
        let link = dark ? "#88c0d0" : "#345c94"
        let css = """
            html { background: \(paper); color: \(ink); }
            body { font: 22px/1.55 system-ui; margin: 0; padding: 32px 8% 100vh; }
            h1 { margin: 0 0 1em; } h2 { margin: 1.4em 0 0.4em; }
            a[href], button { display: block; width: fit-content; padding: 12px 0; color: \(link); }
            button { margin-top: 1.5em; background: transparent; border: 1px solid; border-radius: 8px;
                     padding: 10px 18px; font: inherit; }
            img:not([hidden]) { display: block; width: 160px; height: 720px; margin: 24px 0; }
            [data-chimera-flash] { outline: 3px solid \(link); }
            [data-chimera-flash=done] { outline: none; }
            """
        let remap: [String: Any] = ["paper": paper, "ink": ink, "link": link, "dark": dark]
        return ["background": paper, "theme": ["requestId": id, "css": css, "remap": remap] as [String: Any]]
    }
}
