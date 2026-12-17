#if os(macOS)
import CoreGraphics
import Foundation
@testable import SelfEchoKit
import Testing

struct MacLaunchersTests {
    @Test func selections() throws {
        typealias Location = MacLaunchers.Location
        let cases: [Set<Location>] = [
            [.dock], [.menuBar], [.screenEdge], [.dock, .menuBar], [.dock, .screenEdge],
            [.menuBar, .screenEdge], [.dock, .menuBar, .screenEdge],
        ]
        for chosen in cases {
            var settings = MacLaunchers()
            #expect(settings.locations == [.dock, .menuBar])
            for location in chosen { settings.set(location, enabled: true) }
            for location in Location.allCases where !chosen.contains(location) {
                settings.set(location, enabled: false)
            }
            #expect(settings.locations == chosen)
            settings.anchor = EdgeAnchor(nearest: CGPoint(x: 2, y: 40),
                                         in: CGRect(x: 0, y: 0, width: 100, height: 160), display: 3)
            let data = try PropertyListEncoder().encode(settings)
            #expect(try PropertyListDecoder().decode(MacLaunchers.self, from: data) == settings)
            for location in chosen {
                var copy = settings
                #expect(copy.canToggle(location) == (chosen.count > 1))
                copy.set(location, enabled: false)
                #expect(!copy.locations.isEmpty)
            }
        }
    }

    @Test func edgeFrames() {
        let area = CGRect(x: -800, y: 20, width: 800, height: 600)
        let cases: [(CGPoint, EdgeAnchor.Side, CGRect)] = [
            (CGPoint(x: -799, y: 170), .left, CGRect(x: -800, y: 144, width: 26, height: 52)),
            (CGPoint(x: -1, y: 606), .right, CGRect(x: -26, y: 568, width: 26, height: 52)),
            (CGPoint(x: -400, y: 640), .top, CGRect(x: -426, y: 594, width: 52, height: 26)),
            (CGPoint(x: -785, y: 2), .bottom, CGRect(x: -800, y: 20, width: 52, height: 26)),
        ]
        for (point, side, half) in cases {
            let anchor = EdgeAnchor(nearest: point, in: area, display: 7)
            #expect(anchor.side == side)
            #expect(anchor.frame(in: area, size: 52, expanded: false) == half)
            let full = anchor.frame(in: area, size: 52, expanded: true)
            #expect(full.contains(half) && area.contains(full))
            #expect(full.size == CGSize(width: 52, height: 52))
            let smaller = CGRect(x: 0, y: 0, width: 400, height: 300)
            #expect(smaller.contains(anchor.frame(in: smaller, size: 52, expanded: false)))
        }
    }
}
#endif
