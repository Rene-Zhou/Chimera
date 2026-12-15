import WebKit

/// 与主视图同级。完整 frame 决定排版，局部遮挡仅改变遮片与命中范围。
@MainActor
final class ReadingWebView: WKWebView {
    private let crop = CALayer()
    private var presentation = ReaderPresentation()

    var visibleRect: CGRect? { presentation.layout?.visible }

    init(rules: WKContentRuleList) {
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        config.userContentController = WKUserContentController()
        config.userContentController.add(rules)
        config.defaultWebpagePreferences.allowsContentJavaScript = false
        super.init(frame: .zero, configuration: config)
        crop.backgroundColor = UIColor.black.cgColor
        layer.mask = crop
        isOpaque = false
        backgroundColor = .clear
        scrollView.backgroundColor = .clear
        scrollView.contentInsetAdjustmentBehavior = .never
        allowsBackForwardNavigationGestures = false
        allowsLinkPreview = false
        accessibilityLabel = "阅读区域"
        hide()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError() }

    func confirmDocument() {
        presentation.documentReady = true
    }

    /// nil 立即隐藏，旧序号不能使阅读视图重新出现。
    func apply(_ next: ReaderLayout?, revision: UInt64) {
        guard presentation.apply(next, revision: revision) else { return }
        guard let layout = presentation.layout else {
            hide()
            return
        }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        if frame != layout.frame { frame = layout.frame }
        crop.frame = layout.visible
        CATransaction.commit()
        isHidden = false
        accessibilityElementsHidden = false
        isUserInteractionEnabled = true
    }

    override func point(inside point: CGPoint, with event: UIEvent?) -> Bool {
        visibleRect?.contains(point) == true && super.point(inside: point, with: event)
    }

    private func hide() {
        isUserInteractionEnabled = false
        accessibilityElementsHidden = true
        endEditing(true)
        isHidden = true
    }

    func retire() {
        presentation.retire()
        hide()
        navigationDelegate = nil
        stopLoading()
        removeFromSuperview()
    }
}
