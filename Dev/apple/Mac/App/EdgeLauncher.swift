import AppKit
import SelfEchoKit

/// A nonactivating panel keeps the front app focused until a click opens selfEcho.
@MainActor
final class EdgeLauncher: NSView {
    private let panel = NSPanel(contentRect: .zero, styleMask: [.borderless, .nonactivatingPanel],
                                backing: .buffered, defer: true)
    private let icon = NSWorkspace.shared.icon(forFile: Bundle.main.bundlePath)
    private let size: CGFloat = 52
    private weak var delegate: AppDelegate?
    private var anchor: EdgeAnchor
    private var pressedAt: CGPoint?
    private var dragging = false

    init(delegate: AppDelegate, anchor: EdgeAnchor, menu: NSMenu) {
        self.delegate = delegate
        self.anchor = anchor
        super.init(frame: .zero)
        self.menu = menu
        setAccessibilityElement(true)
        setAccessibilityRole(.button)
        setAccessibilityLabel("Open selfEcho")
        addTrackingArea(NSTrackingArea(rect: .zero, options: [.mouseEnteredAndExited, .activeAlways, .inVisibleRect],
                                       owner: self, userInfo: nil))
        panel.isOpaque = false
        panel.backgroundColor = .clear
        panel.hasShadow = false
        panel.hidesOnDeactivate = false
        panel.canHide = false
        panel.isExcludedFromWindowsMenu = true
        panel.level = .floating
        panel.collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary, .ignoresCycle]
        panel.contentView = self
        NotificationCenter.default.addObserver(self, selector: #selector(place),
            name: NSApplication.didChangeScreenParametersNotification, object: nil)
        place()
    }

    required init?(coder: NSCoder) { nil }

    func remove() {
        NotificationCenter.default.removeObserver(self)
        panel.orderOut(nil)
        panel.contentView = nil
    }

    private func displayID(_ screen: NSScreen) -> UInt32? {
        screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? UInt32
    }

    @objc private func place() {
        // NSScreen.main follows the focused window, which can change during a hover.
        let screens = NSScreen.screens
        guard let screen = screens.first(where: { displayID($0) == anchor.display }) ?? screens.first else { return }
        let area = screen.visibleFrame
        let full = anchor.frame(in: area, size: size, expanded: true)
        let expanded = dragging || full.contains(NSEvent.mouseLocation)
        let frame = anchor.frame(in: area, size: size, expanded: expanded)
        if frame != panel.frame {
            panel.setFrame(frame, display: true)
            needsDisplay = true
        }
        if !panel.isVisible { panel.orderFrontRegardless() }
    }

    override func draw(_ dirtyRect: NSRect) {
        // Keep the transparent margin clickable after expansion, especially at the very edge.
        NSColor.black.withAlphaComponent(0.01).setFill()
        bounds.fill()
        let origin = CGPoint(x: anchor.side == .left ? bounds.width - size : 0,
                             y: anchor.side == .bottom ? bounds.height - size : 0)
        icon.draw(in: NSRect(origin: origin, size: NSSize(width: size, height: size)))
    }

    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
    override func mouseEntered(with event: NSEvent) { place() }
    override func mouseExited(with event: NSEvent) { place() }

    override func mouseDown(with event: NSEvent) {
        pressedAt = NSEvent.mouseLocation
    }

    override func mouseDragged(with event: NSEvent) {
        let point = NSEvent.mouseLocation
        guard let start = pressedAt, dragging || hypot(point.x - start.x, point.y - start.y) >= 4,
              let screen = NSScreen.screens.first(where: { $0.frame.contains(point) }),
              let id = displayID(screen) else { return }
        dragging = true
        anchor = EdgeAnchor(nearest: point, in: screen.visibleFrame, display: id)
        place()
    }

    override func mouseUp(with event: NSEvent) {
        guard pressedAt != nil else { return }
        pressedAt = nil
        if dragging {
            dragging = false
            delegate?.moveLauncher(to: anchor)
            place()
        } else {
            delegate?.showMain()
        }
    }

    override func accessibilityPerformPress() -> Bool {
        delegate?.showMain()
        return true
    }
}
