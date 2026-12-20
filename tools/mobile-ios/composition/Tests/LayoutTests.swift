import CoreGraphics

@main
enum LayoutTests {
    static func main() {
        var count = 0
        func expect(_ result: Bool, line: Int = #line) {
            precondition(result, "布局断言失败，行号 \(line)")
            count += 1
        }

        let viewport = CGRect(x: 20, y: 30, width: 400, height: 200)
        let host = CGRect(x: 0, y: 40, width: 800, height: 600)
        let safe = CGRect(x: 0, y: 60, width: 800, height: 550)
        func measure(_ reading: CGRect, clip: CGRect? = nil) -> ReaderLayout? {
            ReaderLayout(viewport: viewport, reading: reading, clip: clip ?? viewport,
                         host: host, safeArea: safe)
        }

        let normal = measure(viewport)
        expect(normal?.frame == host)
        expect(normal?.visible == CGRect(x: 0, y: 20, width: 800, height: 550))
        let area = CGRect(x: 40, y: 70, width: 300, height: 180)
        let clipped = measure(area, clip: CGRect(x: 60, y: 90, width: 100, height: 60))
        expect(clipped?.frame == CGRect(x: 40, y: 160, width: 600, height: 540))
        expect(clipped?.visible == CGRect(x: 40, y: 60, width: 200, height: 180))
        expect(measure(area)?.frame == clipped?.frame)
        expect(measure(area)?.visible.height == 450)
        expect(measure(area, clip: CGRect(x: 0, y: 0, width: 40, height: 200)) == nil)
        expect(measure(.zero) == nil)
        expect(measure(.null) == nil)
        expect(measure(.infinite) == nil)
        expect(measure(CGRect(x: 100, y: 100, width: -10, height: 20)) == nil)
        expect(measure(CGRect(x: CGFloat.nan, y: 0, width: 60, height: 20)) == nil)
        expect(measure(CGRect(x: 0, y: 0, width: CGFloat.greatestFiniteMagnitude, height: 40)) == nil)
        expect(ReaderLayout(viewport: .zero, reading: area, clip: area, host: host, safeArea: safe) == nil)

        var state = ReaderPresentation()
        expect(state.apply(normal, revision: 1) && state.layout == nil)
        state.documentReady = true
        expect(!state.apply(normal, revision: 1) && state.layout == nil)
        expect(state.apply(normal, revision: 2) && state.layout == normal)
        expect(state.apply(nil, revision: 4) && state.layout == nil)
        expect(!state.apply(clipped, revision: 3) && state.layout == nil)
        expect(state.apply(clipped, revision: 5) && state.layout == clipped)
        state.retire()
        expect(!state.apply(normal, revision: 6) && state.layout == nil)
        print("ReaderLayout: \(count) assertions passed")
    }
}
