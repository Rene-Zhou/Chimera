import WebKit

@MainActor
final class ProbeController: UIViewController, WKNavigationDelegate {
    private let stage = UIView()
    private let stripe = UIView()
    private let controls = UIStackView()
    private let status = UIButton(type: .system)
    private let maskButton = UIButton(type: .system)
    private let lifecycle = UIButton(type: .system)
    private let cover = UIControl()
    private let close = UIButton(type: .system)
    private let count = UILabel()
    private var shell: WKWebView?
    private var reader: ReadingWebView?
    private weak var retired: ReadingWebView?
    private var rules: WKContentRuleList?
    private var revision: UInt64 = 0
    private var generation = 0
    private var clipped = false
    private var small = false
    private var active = false
    private var transitioning = false
    private var transitionID: UInt64 = 0
    private var coverTaps = 0
    private var savedY: CGFloat = 0
    private var offsetObservation: NSKeyValueObservation?

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemBackground
        stage.backgroundColor = UIColor(red: 0.89, green: 0.95, blue: 1, alpha: 1)
        stripe.backgroundColor = UIColor(red: 0.73, green: 0.94, blue: 0.86, alpha: 1)
        stripe.isUserInteractionEnabled = false
        stage.addSubview(stripe)
        controls.distribution = .fillEqually
        addButton(UIButton(type: .system), "裁剪", #selector(toggleClip))
        addButton(UIButton(type: .system), "尺寸", #selector(toggleSize))
        addButton(maskButton, "遮罩", #selector(showCover))
        addButton(lifecycle, "销毁", #selector(toggleReader))
        [controls, status, stage, cover].forEach(view.addSubview)
        status.titleLabel?.font = .monospacedSystemFont(ofSize: 15, weight: .medium)
        status.titleLabel?.adjustsFontSizeToFitWidth = true
        status.addTarget(self, action: #selector(checkHits), for: .touchUpInside)
        cover.backgroundColor = UIColor(white: 0.1, alpha: 0.92)
        cover.accessibilityViewIsModal = true
        cover.isAccessibilityElement = false
        cover.isHidden = true
        cover.addTarget(self, action: #selector(tapCover), for: .touchUpInside)
        count.textColor = .white
        count.textAlignment = .center
        close.setTitle("关闭遮罩", for: .normal)
        close.configuration = .filled()
        close.addTarget(self, action: #selector(hideCover), for: .touchUpInside)
        cover.addSubview(count)
        cover.addSubview(close)

        WKContentRuleListStore.default().compileContentRuleList(
            forIdentifier: "probe-offline", encodedContentRuleList: Fixture.blockNetwork
        ) { [weak self] rules, _ in
            guard let self else { return }
            guard let rules else {
                status.setTitle("离线规则失败，未加载", for: .normal)
                return
            }
            self.rules = rules
            let configuration = WKWebViewConfiguration()
            configuration.websiteDataStore = .nonPersistent()
            configuration.userContentController.add(rules)
            configuration.defaultWebpagePreferences.allowsContentJavaScript = false
            let shell = WKWebView(frame: stage.bounds, configuration: configuration)
            shell.isOpaque = false
            shell.backgroundColor = .clear
            shell.scrollView.backgroundColor = .clear
            shell.scrollView.contentInsetAdjustmentBehavior = .never
            shell.scrollView.isScrollEnabled = false
            stage.addSubview(shell)
            self.shell = shell
            shell.loadHTMLString(Fixture.shell, baseURL: nil)
            toggleReader()
        }
    }

    private func addButton(_ button: UIButton, _ title: String, _ action: Selector) {
        button.setTitle(title, for: .normal)
        button.addTarget(self, action: action, for: .touchUpInside)
        controls.addArrangedSubview(button)
    }

    @objc private func toggleReader() {
        guard let rules else { return }
        if let old = reader {
            offsetObservation = nil
            old.retire()
            retired = old
            reader = nil
            lifecycle.setTitle("重建", for: .normal)
        } else {
            generation += 1
            let web = ReadingWebView(rules: rules)
            stage.addSubview(web)
            reader = web
            offsetObservation = web.scrollView.observe(\.contentOffset) { [weak self] _, _ in
                Task { @MainActor in self?.updateStatus() }
            }
            web.navigationDelegate = self
            web.loadHTMLString(Fixture.reading, baseURL: nil)
            lifecycle.setTitle("销毁", for: .normal)
        }
        place()
    }

    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        guard webView === reader else { return }
        reader?.confirmDocument()
        place()
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        if webView === reader { toggleReader() }
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        let safe = view.safeAreaLayoutGuide.layoutFrame
        // 浮动 iPad 窗口的系统按钮可能位于安全区内。
        let inset: CGFloat = traitCollection.userInterfaceIdiom == .pad && safe.minY < 30 ? 64 : 0
        controls.frame = CGRect(x: safe.minX + inset, y: safe.minY,
                                width: max(0, safe.width - inset), height: 50)
        status.frame = CGRect(x: safe.minX, y: controls.frame.maxY, width: safe.width, height: 32)
        let height = max(0, safe.maxY - status.frame.maxY)
        stage.frame = CGRect(x: safe.minX, y: status.frame.maxY, width: safe.width, height: height)
        stripe.frame = CGRect(x: stage.bounds.width * 0.88, y: 0,
                              width: stage.bounds.width * 0.12, height: height)
        shell?.frame = stage.bounds
        cover.frame = view.bounds
        count.frame = CGRect(x: safe.minX, y: safe.midY - 68, width: safe.width, height: 44)
        close.frame = CGRect(x: safe.midX - 85, y: safe.midY, width: 170, height: 50)
        place()
    }

    override func viewWillTransition(to size: CGSize, with coordinator: UIViewControllerTransitionCoordinator) {
        transitionID += 1
        let current = transitionID
        transitioning = true
        place()
        super.viewWillTransition(to: size, with: coordinator)
        let scheduled = coordinator.animate(alongsideTransition: nil) { [weak self] _ in
            self?.finishTransition(current)
        }
        if !scheduled { finishTransition(current) }
    }

    private func finishTransition(_ current: UInt64) {
        guard current == transitionID else { return }
        transitioning = false
        view.setNeedsLayout()
    }

    @objc private func toggleClip() {
        let previous = reader?.bounds.size
        clipped.toggle()
        place()
        assert(previous == reader?.bounds.size)
    }

    @objc private func toggleSize() {
        revision += 1
        reader?.apply(nil, revision: revision)
        small.toggle()
        additionalSafeAreaInsets = small ? UIEdgeInsets(top: 18, left: 30, bottom: 90, right: 100) : .zero
        view.setNeedsLayout()
    }

    func setActive(_ active: Bool) {
        self.active = active
        if active {
            view.setNeedsLayout()
        } else {
            place()
        }
    }

    private func place() {
        guard let shell else { return }
        guard let reader else {
            assert(stage.subviews.compactMap { $0 as? WKWebView }.count == 1)
            status.setTitle("已移除阅读视图 · 仅外壳", for: .normal)
            return
        }
        let bounds = shell.bounds
        let rect = CGRect(x: bounds.width * 0.3, y: 0, width: bounds.width * 0.7, height: bounds.height)
        let clip = clipped ? bounds.divided(atDistance: 88, from: .minYEdge).remainder : bounds
        let layout = ReaderLayout(viewport: bounds, reading: rect, clip: clip, host: shell.frame,
                                  safeArea: stage.convert(view.safeAreaLayoutGuide.layoutFrame, from: view))
        revision += 1
        reader.apply(active && cover.isHidden && !transitioning ? layout : nil, revision: revision)
        guard !reader.isHidden, let layout else {
            assert(!reader.isUserInteractionEnabled && reader.accessibilityElementsHidden)
            status.setTitle("阅读视图已隐藏", for: .normal)
            return
        }
        let visible = stage.convert(layout.visible, from: reader)
        let inside = CGPoint(x: visible.midX, y: visible.midY)
        let outside = CGPoint(x: clipped ? visible.midX : rect.minX / 2, y: 30)
        assert(reader.point(inside: reader.convert(inside, from: stage), with: nil))
        assert(!reader.point(inside: reader.convert(outside, from: stage), with: nil))
        assert(stage.subviews.compactMap { $0 as? WKWebView }.count == 2)
        assert(reader.configuration.userContentController !== shell.configuration.userContentController)
        assert(reader.configuration.websiteDataStore !== shell.configuration.websiteDataStore)
        assert(reader.configuration.userContentController.userScripts.isEmpty)
        assert(!reader.configuration.websiteDataStore.isPersistent)
        updateStatus()
    }

    // 窗口拖动期间 UIKit 可暂停命中分派。由真实按键事件触发完整视图树检查。
    @objc private func checkHits() {
        guard let reader, let shell, let area = reader.visibleRect else { return }
        let rect = stage.convert(area, from: reader)
        let inside = CGPoint(x: rect.midX, y: rect.midY)
        let outside = CGPoint(x: clipped ? rect.midX : rect.minX / 2, y: 30)
        let inner = stage.hitTest(inside, with: nil)?.isDescendant(of: reader) == true
        let outer = stage.hitTest(outside, with: nil)?.isDescendant(of: shell) == true
        updateStatus(inner && outer ? "命中通过" : "命中失败")
    }

    private func updateStatus(_ result: String = "核验命中") {
        guard let reader, !reader.isHidden, let visible = reader.visibleRect else { return }
        let release = generation > 1 && retired == nil ? " · 旧视图已释放" : ""
        let info = String(format: "第 %d 次 · %.1f × %.1f pt · y %.1f", generation,
                          visible.width, visible.height, reader.scrollView.contentOffset.y)
        status.setTitle(info + release + " · " + result, for: .normal)
    }

    @objc private func showCover() {
        savedY = reader?.scrollView.contentOffset.y ?? 0
        revision += 1
        reader?.apply(nil, revision: revision)
        if let reader {
            assert(reader.isHidden && !reader.isUserInteractionEnabled && reader.accessibilityElementsHidden)
        }
        for item in [stage, controls, status] {
            item.accessibilityElementsHidden = true
            item.isUserInteractionEnabled = false
        }
        coverTaps = 0
        updateCount()
        cover.isHidden = false
        let center = CGPoint(x: stage.frame.midX, y: stage.frame.midY)
        assert(view.hitTest(center, with: nil)?.isDescendant(of: cover) == true)
        UIAccessibility.post(notification: .screenChanged, argument: close)
    }

    @objc private func tapCover() {
        coverTaps += 1
        updateCount()
    }

    private func updateCount() {
        count.text = String(format: "遮罩命中 %d 次 · y %.1f", coverTaps, savedY)
    }

    @objc private func hideCover() {
        cover.isHidden = true
        [stage, controls, status].forEach { $0.accessibilityElementsHidden = false }
        stage.isUserInteractionEnabled = true
        controls.isUserInteractionEnabled = true
        status.isUserInteractionEnabled = true
        place()
        UIAccessibility.post(notification: .screenChanged, argument: maskButton)
    }
}
