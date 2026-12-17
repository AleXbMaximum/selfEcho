import CoreGraphics
@testable import SelfEchoKit
import Testing

struct CaptureTests {
    @Test func pixelRects() {
        let cases: [(name: String, rect: CGRect, scale: CGFloat, image: (Int, Int), pixels: CGRect?)] = [
            ("1x, measured from the bottom", CGRect(x: 10, y: 20, width: 30, height: 40), 1, (100, 80),
             CGRect(x: 10, y: 20, width: 30, height: 40)),
            ("2x", CGRect(x: 10, y: 20, width: 30, height: 40), 2, (200, 160),
             CGRect(x: 20, y: 40, width: 60, height: 80)),
            ("2x, fractional points", CGRect(x: 10.3, y: 20.2, width: 30.5, height: 40.25), 2, (200, 160),
             CGRect(x: 20, y: 39, width: 61, height: 81)),
            ("past the top-right corner", CGRect(x: 90, y: 70, width: 20, height: 20), 1, (100, 80),
             CGRect(x: 90, y: 0, width: 10, height: 10)),
            ("past the bottom-left corner", CGRect(x: -5, y: -5, width: 20, height: 20), 2, (200, 160),
             CGRect(x: 0, y: 130, width: 30, height: 30)),
            ("under 2 pixels", CGRect(x: 0, y: 0, width: 0.5, height: 0.5), 2, (200, 160), nil),
            ("outside the image", CGRect(x: 300, y: 0, width: 20, height: 20), 1, (100, 80), nil),
        ]
        for item in cases {
            let pixels = CaptureGeometry.pixelRect(of: item.rect, scale: item.scale,
                                                   imageWidth: item.image.0, imageHeight: item.image.1)
            #expect(pixels == item.pixels, "\(item.name)")
        }
    }

    @Test func selections() {
        enum Step {
            case press(CGPoint)
            case drag(CGPoint)
            case release(CGPoint, window: CGRect?)
        }
        let bounds = CGRect(x: 0, y: 0, width: 400, height: 300)
        let existing = CGRect(x: 10, y: 10, width: 100, height: 50)
        let window = CGRect(x: 40, y: 40, width: 200, height: 120)
        let p: (CGFloat, CGFloat) -> CGPoint = { CGPoint(x: $0, y: $1) }
        let cases: [(name: String, start: CGRect?, steps: [Step], result: CGRect?)] = [
            ("draw", nil, [.press(p(10, 10)), .drag(p(60, 30)), .drag(p(110, 60)), .release(p(110, 60), window: nil)],
             existing),
            ("draw backwards", nil, [.press(p(110, 60)), .drag(p(10, 10)), .release(p(10, 10), window: nil)], existing),
            ("draw past the edge", nil, [.press(p(390, 290)), .drag(p(500, 500)), .release(p(500, 500), window: nil)],
             CGRect(x: 390, y: 290, width: 10, height: 10)),
            ("too small to keep", nil, [.press(p(10, 10)), .drag(p(15, 13)), .release(p(15, 13), window: nil)], nil),
            ("click picks the window", nil, [.press(p(50, 50)), .release(p(52, 51), window: window)], window),
            ("click on nothing clears", existing, [.press(p(300, 200)), .release(p(301, 200), window: nil)], nil),
            ("click inside keeps it", existing, [.press(p(50, 30)), .release(p(50, 30), window: nil)], existing),
            ("move", existing, [.press(p(50, 30)), .drag(p(70, 50)), .release(p(70, 50), window: nil)],
             CGRect(x: 30, y: 30, width: 100, height: 50)),
            ("move stops at the edge", existing, [.press(p(50, 30)), .drag(p(1000, 30)), .release(p(1000, 30), window: nil)],
             CGRect(x: 300, y: 10, width: 100, height: 50)),
            ("resize from the bottom-right handle", existing,
             [.press(p(110, 10)), .drag(p(200, 40)), .release(p(200, 40), window: nil)],
             CGRect(x: 10, y: 40, width: 190, height: 20)),
            ("resize over the opposite edge", existing,
             [.press(p(10, 60)), .drag(p(150, 5)), .release(p(150, 5), window: nil)],
             CGRect(x: 110, y: 5, width: 40, height: 8)),
            ("redraw elsewhere", existing, [.press(p(200, 100)), .drag(p(260, 180)), .release(p(260, 180), window: nil)],
             CGRect(x: 200, y: 100, width: 60, height: 80)),
        ]
        for item in cases {
            var selection = CaptureSelection(bounds: bounds)
            if let start = item.start {
                selection.press(at: CGPoint(x: start.minX, y: start.minY))
                selection.drag(to: CGPoint(x: start.maxX, y: start.maxY))
                selection.release(at: CGPoint(x: start.maxX, y: start.maxY), window: nil)
            }
            for step in item.steps {
                switch step {
                case .press(let point): selection.press(at: point)
                case .drag(let point): selection.drag(to: point)
                case .release(let point, let window): selection.release(at: point, window: window)
                }
            }
            #expect(selection.rect == item.result, "\(item.name)")
            #expect(selection.gesture == nil, "\(item.name)")
        }
    }

    @Test func handles() {
        var selection = CaptureSelection(bounds: CGRect(x: 0, y: 0, width: 400, height: 300))
        selection.press(at: CGPoint(x: 10, y: 10))
        selection.drag(to: CGPoint(x: 110, y: 60))
        selection.release(at: CGPoint(x: 110, y: 60), window: nil)
        let cases: [(point: CGPoint, handle: CaptureSelection.Handle?)] = [
            (CGPoint(x: 10, y: 60), .topLeft),
            (CGPoint(x: 118, y: 4), .bottomRight),
            (CGPoint(x: 60, y: 69), .top),
            (CGPoint(x: 60, y: 35), nil),
            (CGPoint(x: 125, y: 35), nil),
        ]
        for item in cases {
            #expect(selection.handle(at: item.point) == item.handle, "\(item.point)")
        }
    }
}
