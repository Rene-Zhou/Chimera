import WebKit

/// 每个实例只有一个固定主文档。持有 WebView 的是宿主，避免处理器经配置形成保留环。
@MainActor
final class ReaderAdapter: NSObject, WKNavigationDelegate, WKUIDelegate, WKScriptMessageHandler {
    private static let handler = "chimeraReader"
    private let world = WKContentWorld.world(name: "chimera.reader." + UUID().uuidString)
    private var started = false
    private var checkedPage = false
    private var initialized = false
    private var deadline: Task<Void, Never>?
    private(set) var wire: ReaderWire
    let loader: OfflineScheme
    var onReady: (() -> Void)?
    var onEvent: ((ReaderEvent) -> Void)?
    var onFailure: ((String) -> Void)?
    var onNavigation: (() -> Void)?

    func beginReload() {
        wire.beginReload()
    }

    init(loader: OfflineScheme) {
        self.loader = loader
        wire = ReaderWire(scope: loader.scope)
    }

    func makeView(rules: WKContentRuleList, script: String, frame: CGRect) -> WKWebView? {
        guard loader.active, loader.view == nil, !started, !script.isEmpty,
              !WKWebView.handlesURLScheme("chimera-reader"), !WKWebView.handlesURLScheme("chm") else { return nil }
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        config.preferences.javaScriptCanOpenWindowsAutomatically = false
        config.mediaTypesRequiringUserActionForPlayback = .all
        let controller = WKUserContentController()
        config.userContentController = controller
        controller.add(rules)
        controller.add(self, contentWorld: world, name: Self.handler)
        controller.addUserScript(WKUserScript(source: script, injectionTime: .atDocumentEnd,
                                              forMainFrameOnly: true, in: world))
        config.setURLSchemeHandler(loader, forURLScheme: "chimera-reader")
        config.setURLSchemeHandler(loader, forURLScheme: "chm")
        let web = WKWebView(frame: frame, configuration: config)
        loader.view = web
        web.navigationDelegate = self
        web.uiDelegate = self
        web.allowsBackForwardNavigationGestures = false
        web.allowsLinkPreview = false
        web.scrollView.contentInsetAdjustmentBehavior = .never
        web.scrollView.isScrollEnabled = false
        web.isHidden = true
        web.accessibilityElementsHidden = true
        web.isUserInteractionEnabled = false
        return web
    }

    func start() {
        guard let web = loader.view, loader.active, !started, let url = URL(string: ReaderScope.top) else { return }
        watch("主帧握手超时")
        web.load(URLRequest(url: url, cachePolicy: .reloadIgnoringLocalCacheData))
    }

    func watch(_ failure: String?) {
        deadline?.cancel()
        guard let failure else { return }
        deadline = Task { [weak self] in
            try? await Task.sleep(for: .seconds(9))
            guard !Task.isCancelled else { return }
            self?.onFailure?(failure)
        }
    }

    func close() {
        watch(nil)
        loader.revoke()
        onReady = nil
        onEvent = nil
        onFailure = nil
        onNavigation = nil
        guard let web = loader.view else { return }
        web.isHidden = true
        web.isUserInteractionEnabled = false
        web.accessibilityElementsHidden = true
        web.navigationDelegate = nil
        web.uiDelegate = nil
        let controller = web.configuration.userContentController
        controller.removeScriptMessageHandler(forName: Self.handler, contentWorld: world)
        controller.removeAllUserScripts()
        web.stopLoading()
        web.removeFromSuperview()
    }

    private func initializeIfReady() {
        guard wire.booted, checkedPage, !initialized else { return }
        initialized = true
        onReady?()
    }

    func send(_ kind: String, _ fields: [String: Any]) {
        guard loader.active, let web = loader.view, web.url?.absoluteString == ReaderScope.top,
              let text = wire.command(kind, fields) else { onFailure?("下行信封错误"); return }
        let doc = wire.doc, load = wire.load
        web.callAsyncJavaScript("return globalThis.chimeraReaderReceive(text)",
                                arguments: ["text": text], in: nil, in: world) { [weak self] result in
            guard let self, loader.active, wire.current(doc: doc, load: load) else { return }
            guard case let .success(accepted) = result, accepted as? Bool == true else {
                onFailure?("下行未确认 · " + kind)
                return
            }
        }
    }

    func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
        guard loader.active, let web = loader.view, web === message.webView,
              controller === web.configuration.userContentController, message.world === world,
              message.name == Self.handler, message.frameInfo.isMainFrame,
              message.frameInfo.request.url?.absoluteString == ReaderScope.top, web.url?.absoluteString == ReaderScope.top,
              let text = message.body as? String, let event = wire.accept(text) else { return }
        if event.kind == "boot" { initializeIfReady() }
        else { onEvent?(event) }
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        guard webView === loader.view, webView.url?.absoluteString == ReaderScope.top else { return }
        // 仅调试断言，page world 只读布尔值，不在其中注册任何接口。
        let check = """
            return !globalThis.chimeraReaderReceive && !globalThis.webkit?.messageHandlers?.chimeraReader
              && !globalThis.__TAURI_INTERNALS__ && window.length === 0
              && getComputedStyle(document.querySelector('#stage')).position === 'fixed'
            """
        webView.callAsyncJavaScript(check, arguments: [:], in: nil, in: .page) { [weak self] result in
            guard let self, loader.active else { return }
            guard case let .success(value) = result, value as? Bool == true else {
                onFailure?("主帧隔离或样式检查失败")
                return
            }
            checkedPage = true
            initializeIfReady()
        }
    }

    func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction,
                 decisionHandler: @escaping @MainActor (WKNavigationActionPolicy) -> Void) {
        guard webView === loader.view, loader.active, let frame = action.targetFrame, !action.shouldPerformDownload,
              action.request.httpMethod == "GET", let address = action.request.url?.absoluteString else {
            decisionHandler(.cancel)
            return
        }
        if frame.isMainFrame {
            guard !started, address == ReaderScope.top else { decisionHandler(.cancel); return }
            started = true
        } else {
            guard wire.attached, address == loader.page else { decisionHandler(.cancel); return }
            // 自发重载在父页的 load 事件之前就隐藏，撤销上一份文档的在途读取。
            onNavigation?()
        }
        decisionHandler(.allow)
    }

    func webView(_ webView: WKWebView, decidePolicyFor response: WKNavigationResponse,
                 decisionHandler: @escaping @MainActor (WKNavigationResponsePolicy) -> Void) {
        let expected = response.isForMainFrame ? ReaderScope.top : loader.page
        if let http = response.response as? HTTPURLResponse, http.statusCode != 200 {
            decisionHandler(.cancel)
            return
        }
        guard webView === loader.view, let expected, response.canShowMIMEType,
              response.response.url?.absoluteString == expected, response.response.mimeType == "text/html",
              loader.consumeDocument(expected) else {
            decisionHandler(.cancel)
            return
        }
        decisionHandler(.allow)
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        if webView === loader.view { onFailure?("渲染进程退出") }
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        if webView === loader.view { onFailure?("主帧加载失败 \((error as NSError).code)") }
    }

    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
        if webView === loader.view { onFailure?("主帧提交失败") }
    }

    func webView(_ webView: WKWebView, createWebViewWith configuration: WKWebViewConfiguration,
                 for navigationAction: WKNavigationAction, windowFeatures: WKWindowFeatures) -> WKWebView? { nil }

    func webView(_ webView: WKWebView, requestMediaCapturePermissionFor origin: WKSecurityOrigin,
                 initiatedByFrame frame: WKFrameInfo, type: WKMediaCaptureType,
                 decisionHandler: @escaping @MainActor (WKPermissionDecision) -> Void) { decisionHandler(.deny) }

    func webView(_ webView: WKWebView, requestDeviceOrientationAndMotionPermissionFor origin: WKSecurityOrigin,
                 initiatedByFrame frame: WKFrameInfo,
                 decisionHandler: @escaping @MainActor (WKPermissionDecision) -> Void) { decisionHandler(.deny) }
}
