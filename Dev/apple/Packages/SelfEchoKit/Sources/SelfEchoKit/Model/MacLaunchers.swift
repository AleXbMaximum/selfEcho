#if os(macOS)
import CoreGraphics
import Foundation

public struct MacLaunchers: Codable, Equatable {
    public enum Location: String, Codable, CaseIterable {
        case dock, menuBar, screenEdge
    }

    public private(set) var locations: Set<Location> = [.dock, .menuBar]
    public var anchor = EdgeAnchor()

    public init() {}

    public func canToggle(_ location: Location) -> Bool {
        locations != [location]
    }

    public mutating func set(_ location: Location, enabled: Bool) {
        if enabled {
            locations.insert(location)
        } else if canToggle(location) {
            locations.remove(location)
        }
    }
}

/// The position along an edge survives changes to the display's resolution and work area.
public struct EdgeAnchor: Codable, Equatable {
    public enum Side: String, Codable { case left, right, top, bottom }

    public private(set) var display: UInt32?
    public private(set) var side: Side = .right
    public private(set) var fraction: CGFloat = 0.5

    public init() {}

    public init(nearest point: CGPoint, in area: CGRect, display: UInt32) {
        self.display = display
        let left = point.x - area.minX, right = area.maxX - point.x
        let bottom = point.y - area.minY, top = area.maxY - point.y
        if min(left, right) <= min(bottom, top) {
            side = left < right ? .left : .right
            fraction = bottom / area.height
        } else {
            side = bottom < top ? .bottom : .top
            fraction = left / area.width
        }
        fraction = min(1, max(0, fraction))
    }

    /// Only the visible part occupies a window, even at a seam between two screens.
    public func frame(in area: CGRect, size: CGFloat, expanded: Bool) -> CGRect {
        let depth = expanded ? size : size / 2
        func offset(_ length: CGFloat) -> CGFloat {
            min(length - size, max(0, (length * fraction - size / 2).rounded()))
        }
        switch side {
        case .left, .right:
            return CGRect(x: side == .left ? area.minX : area.maxX - depth,
                          y: area.minY + offset(area.height), width: depth, height: size)
        case .top, .bottom:
            return CGRect(x: area.minX + offset(area.width),
                          y: side == .bottom ? area.minY : area.maxY - depth, width: size, height: depth)
        }
    }
}
#endif
