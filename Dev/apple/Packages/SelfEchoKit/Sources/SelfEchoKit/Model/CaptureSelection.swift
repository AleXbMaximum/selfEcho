import CoreGraphics

/// The region chosen on one frozen display, and the press that is drawing, moving or resizing
/// it. Points are the display's, from its bottom-left corner, as the canvas that shows it
/// measures them.
public struct CaptureSelection: Equatable, Sendable {
    public enum Handle: CaseIterable, Sendable {
        case topLeft, top, topRight, left, right, bottomLeft, bottom, bottomRight

        public func point(in rect: CGRect) -> CGPoint {
            switch self {
            case .topLeft: CGPoint(x: rect.minX, y: rect.maxY)
            case .top: CGPoint(x: rect.midX, y: rect.maxY)
            case .topRight: CGPoint(x: rect.maxX, y: rect.maxY)
            case .left: CGPoint(x: rect.minX, y: rect.midY)
            case .right: CGPoint(x: rect.maxX, y: rect.midY)
            case .bottomLeft: CGPoint(x: rect.minX, y: rect.minY)
            case .bottom: CGPoint(x: rect.midX, y: rect.minY)
            case .bottomRight: CGPoint(x: rect.maxX, y: rect.minY)
            }
        }
    }

    public enum Gesture: Equatable, Sendable {
        case draw(from: CGPoint)
        case move(from: CGPoint, original: CGRect)
        case resize(Handle, original: CGRect)
    }

    /// How far from a handle a press still takes it.
    static let handleReach: CGFloat = 10
    /// A press that travels less than this is a click, which picks the window under it.
    static let clickTravel: CGFloat = 5
    /// A drawn region replaces the old one once it is this wide or high, so a click does not.
    static let drawThreshold: CGFloat = 4
    static let smallestSelection: CGFloat = 6
    static let smallestResize: CGFloat = 8

    public let bounds: CGRect
    public private(set) var rect: CGRect?
    public private(set) var gesture: Gesture?

    public init(bounds: CGRect) {
        self.bounds = bounds
    }

    public func handle(at point: CGPoint) -> Handle? {
        guard let rect else { return nil }
        return Handle.allCases.first { handle in
            let center = handle.point(in: rect)
            return hypot(point.x - center.x, point.y - center.y) <= Self.handleReach
        }
    }

    /// A press on a handle resizes the selection, one inside it moves it, and any other draws a
    /// new one.
    public mutating func press(at point: CGPoint) {
        if let rect {
            if let handle = handle(at: point) {
                gesture = .resize(handle, original: rect)
                return
            }
            if rect.contains(point) {
                gesture = .move(from: point, original: rect)
                return
            }
        }
        gesture = .draw(from: point)
    }

    public mutating func drag(to point: CGPoint) {
        let point = clamped(point)
        switch gesture {
        case nil:
            return
        case .draw(let start):
            let drawn = CGRect(x: min(start.x, point.x), y: min(start.y, point.y),
                               width: abs(point.x - start.x), height: abs(point.y - start.y))
            if drawn.width >= Self.drawThreshold || drawn.height >= Self.drawThreshold { rect = drawn }
        case .move(let start, let original):
            let x = min(bounds.maxX - original.width, max(bounds.minX, original.minX + point.x - start.x))
            let y = min(bounds.maxY - original.height, max(bounds.minY, original.minY + point.y - start.y))
            rect = CGRect(origin: CGPoint(x: x, y: y), size: original.size)
        case .resize(let handle, let original):
            rect = Self.resized(original, handle, to: point)
        }
    }

    /// Ends the press. A click picks `window`, the window under the pointer, or clears the
    /// selection when there is none. `true` when a selection remains.
    @discardableResult
    public mutating func release(at point: CGPoint, window: CGRect?) -> Bool {
        let point = clamped(point)
        if case .draw(let start) = gesture, hypot(point.x - start.x, point.y - start.y) < Self.clickTravel {
            rect = window
        }
        gesture = nil
        guard let rect, rect.width >= Self.smallestSelection, rect.height >= Self.smallestSelection else {
            rect = nil
            return false
        }
        return true
    }

    public mutating func clear() {
        rect = nil
        gesture = nil
    }

    public func clamped(_ point: CGPoint) -> CGPoint {
        CGPoint(x: min(bounds.maxX, max(bounds.minX, point.x)), y: min(bounds.maxY, max(bounds.minY, point.y)))
    }

    /// Dragging a handle past the opposite edge turns the selection over rather than stopping.
    private static func resized(_ original: CGRect, _ handle: Handle, to point: CGPoint) -> CGRect {
        var minX = original.minX, maxX = original.maxX, minY = original.minY, maxY = original.maxY
        switch handle {
        case .topLeft: minX = point.x; maxY = point.y
        case .top: maxY = point.y
        case .topRight: maxX = point.x; maxY = point.y
        case .left: minX = point.x
        case .right: maxX = point.x
        case .bottomLeft: minX = point.x; minY = point.y
        case .bottom: minY = point.y
        case .bottomRight: maxX = point.x; minY = point.y
        }
        return CGRect(x: min(minX, maxX), y: min(minY, maxY),
                      width: max(smallestResize, abs(maxX - minX)), height: max(smallestResize, abs(maxY - minY)))
    }
}
