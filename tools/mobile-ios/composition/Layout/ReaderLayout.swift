import CoreGraphics

/// 前三个矩形共用 CSS 坐标系，后两个矩形共用父视图点坐标系。
struct ReaderLayout: Equatable {
    let frame: CGRect
    let visible: CGRect

    init?(viewport: CGRect, reading: CGRect, clip: CGRect, host: CGRect, safeArea: CGRect) {
        guard [viewport, reading, clip, host, safeArea].allSatisfy(\.usable) else { return nil }

        let sx = host.width / viewport.width
        let sy = host.height / viewport.height
        func convert(_ rect: CGRect) -> CGRect {
            CGRect(x: host.minX + (rect.minX - viewport.minX) * sx,
                   y: host.minY + (rect.minY - viewport.minY) * sy,
                   width: rect.width * sx, height: rect.height * sy)
        }
        let full = convert(reading)
        let limit = convert(clip)
        // 在调用 UIKit 前排除溢出与异常大的合成图层。
        guard full.usable, limit.usable, full.width <= 32768, full.height <= 32768 else { return nil }
        let exposed = full.intersection(limit).intersection(host).intersection(safeArea)
        guard exposed.usable else { return nil }
        frame = full
        visible = exposed.offsetBy(dx: -full.minX, dy: -full.minY)
    }
}

private extension CGRect {
    var usable: Bool {
        !isInfinite && size.width > 0 && size.height > 0 &&
            [origin.x, origin.y, size.width, size.height, maxX, maxY].allSatisfy(\.isFinite) &&
            maxX > minX && maxY > minY
    }
}

/// 每个阅读视图独享。隐藏和无效布局也推进序号，文档完成后须重新测量。
struct ReaderPresentation {
    private var revision: UInt64 = 0
    private(set) var layout: ReaderLayout?
    private(set) var retired = false
    var documentReady = false

    mutating func apply(_ next: ReaderLayout?, revision: UInt64) -> Bool {
        guard !retired, revision > self.revision else { return false }
        self.revision = revision
        layout = documentReady ? next : nil
        return true
    }

    mutating func retire() {
        retired = true
        layout = nil
    }
}
