#if os(macOS)
import ColorSync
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

    /// The display's UUID. Its `CGDirectDisplayID` can change across restarts and reconnections.
    public private(set) var display: String?
    public private(set) var side: Side = .right
    public private(set) var fraction: CGFloat = 0.5

    public init() {}

    public init(nearest point: CGPoint, in area: CGRect, display: String) {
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

    private enum CodingKeys: String, CodingKey {
        case displayUUID, side, fraction
        /// What earlier builds saved: the display's `CGDirectDisplayID`.
        case display
    }

    public init(from decoder: any Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        side = try container.decode(Side.self, forKey: .side)
        fraction = try container.decode(CGFloat.self, forKey: .fraction)
        if let uuid = try container.decodeIfPresent(String.self, forKey: .displayUUID) {
            display = uuid
        } else if let id = try container.decodeIfPresent(UInt32.self, forKey: .display) {
            // A display that is not attached now has no UUID to find; the edge then falls back to
            // the main display until the icon is moved.
            display = DisplayIdentity.uuid(of: id)
        }
    }

    public func encode(to encoder: any Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encodeIfPresent(display, forKey: .displayUUID)
        try container.encode(side, forKey: .side)
        try container.encode(fraction, forKey: .fraction)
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

public enum DisplayIdentity {
    /// `nil` for a display that is not attached.
    public static func uuid(of display: CGDirectDisplayID) -> String? {
        guard let uuid = CGDisplayCreateUUIDFromDisplayID(display)?.takeRetainedValue() else { return nil }
        return CFUUIDCreateString(nil, uuid) as String
    }
}
#endif
