import UIKit

struct PortLayout: Decodable {
    struct Rect: Decodable {
        let x, y, width, height: CGFloat
        var frame: CGRect { CGRect(x: x, y: y, width: width, height: height) }
    }
    let viewport, rect: Rect
    let overlays: [Rect]
    let visible: Bool
}

/// 绘制和命中共用不相交的矩形。逐个扣除遮罩，重叠区域不能重新露出正文。
struct ReaderPlacement: Equatable {
    let frame: CGRect
    let regions: [CGRect]
    let visible: Bool

    @MainActor
    init?(_ layout: PortLayout, in host: UIView) {
        let v = layout.viewport.frame
        let bounds = host.bounds
        guard layout.overlays.count <= 16,
              let measured = ReaderLayout(viewport: v, reading: layout.rect.frame, clip: v,
                                          host: bounds, safeArea: host.safeAreaLayoutGuide.layoutFrame)
        else { return nil }
        frame = measured.frame
        visible = layout.visible
        var pieces = [measured.visible]
        for overlay in layout.overlays {
            let cut = overlay.frame.intersection(v).intersection(layout.rect.frame)
            if cut.isNull || cut.isEmpty { continue }
            guard let mask = ReaderLayout(viewport: v, reading: cut, clip: v, host: bounds, safeArea: bounds)
            else { return nil }
            let local = mask.frame.offsetBy(dx: -frame.minX, dy: -frame.minY)
            pieces = pieces.flatMap { Self.subtract(local, from: $0) }
        }
        guard !pieces.isEmpty else { return nil }
        regions = pieces
    }

    private static func subtract(_ mask: CGRect, from r: CGRect) -> [CGRect] {
        let hit = mask.intersection(r)
        guard !hit.isNull, !hit.isEmpty else { return [r] }
        return [
            CGRect(x: r.minX, y: r.minY, width: r.width, height: hit.minY - r.minY),
            CGRect(x: r.minX, y: hit.maxY, width: r.width, height: r.maxY - hit.maxY),
            CGRect(x: r.minX, y: hit.minY, width: hit.minX - r.minX, height: hit.height),
            CGRect(x: hit.maxX, y: hit.minY, width: r.maxX - hit.maxX, height: hit.height)
        ].filter { !$0.isEmpty }
    }
}

@MainActor
final class ReaderContainer: UIView {
    private var regions = [CGRect]()

    override func point(inside point: CGPoint, with event: UIEvent?) -> Bool {
        regions.contains { $0.contains(point) }
    }

    func hide(_ web: UIView) {
        for v in [self, web] {
            v.isHidden = true
            v.isUserInteractionEnabled = false
            v.accessibilityElementsHidden = true
        }
    }

    func apply(_ placement: ReaderPlacement?, web: UIView) {
        hide(web)
        guard let placement else { return }
        UIView.performWithoutAnimation {
            frame = placement.frame
            web.frame = bounds
            regions = placement.regions
            let path = CGMutablePath()
            for rect in regions { path.addRect(rect) }
            let mask = CAShapeLayer()
            mask.path = path
            layer.mask = mask
            web.layoutIfNeeded()
            if placement.visible {
                for v in [self, web] {
                    v.isHidden = false
                    v.isUserInteractionEnabled = true
                    v.accessibilityElementsHidden = false
                }
            }
        }
    }
}
