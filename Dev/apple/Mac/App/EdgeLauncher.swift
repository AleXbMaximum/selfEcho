import AppKit
import QuartzCore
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
    private var grabOffset = CGPoint.zero
    private var dragging = false
    private var acceptingFiles = false { didSet { needsDisplay = true } }
    private var link: CADisplayLink?
    private var startFrame = CGRect.zero
    private var destination = CGRect.zero
    private var began: CFTimeInterval = 0

    init(delegate: AppDelegate, anchor: EdgeAnchor, menu: NSMenu) {
        self.delegate = delegate
        self.anchor = anchor
        super.init(frame: .zero)
        self.menu = menu
        registerForDraggedTypes([.fileURL])
        panel.animationBehavior = .none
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
        stopMotion()
        NotificationCenter.default.removeObserver(self)
        panel.orderOut(nil)
        panel.contentView = nil
    }

    private func displayUUID(_ screen: NSScreen) -> String? {
        (screen.deviceDescription[NSDeviceDescriptionKey("NSScreenNumber")] as? UInt32).flatMap(DisplayIdentity.uuid(of:))
    }

    private func stopMotion() {
        link?.invalidate()
        link = nil
    }

    private func move(to frame: CGRect, animated: Bool) {
        if animated, link != nil, destination == frame { return }
        stopMotion()
        guard frame != panel.frame else { return }
        if !animated || !panel.isVisible || NSWorkspace.shared.accessibilityDisplayShouldReduceMotion {
            panel.setFrame(frame, display: true)
            needsDisplay = true
            return
        }
        startFrame = panel.frame
        destination = frame
        began = CACurrentMediaTime()
        link = displayLink(target: self, selector: #selector(step))
        link?.add(to: .main, forMode: .common)
    }

    @objc private func step() {
        let t = min(1, (CACurrentMediaTime() - began) / 0.18)
        let progress = 1 - pow(1 - t, 3)
        func interpolate(_ a: CGFloat, _ b: CGFloat) -> CGFloat {
            (a + (b - a) * progress).rounded()
        }
        let frame = CGRect(x: interpolate(startFrame.minX, destination.minX),
                           y: interpolate(startFrame.minY, destination.minY),
                           width: interpolate(startFrame.width, destination.width),
                           height: interpolate(startFrame.height, destination.height))
        if t == 1 { stopMotion() }
        if panel.frame != frame {
            needsDisplay = true
            panel.setFrame(frame, display: true)
        }
        // A fast pointer can leave the growing panel before it reaches its destination.
        if t == 1, destination.width == size, destination.height == size,
           !destination.contains(NSEvent.mouseLocation) { place() }
    }

    @objc private func place() {
        guard !dragging else { return }
        // NSScreen.main follows the focused window, which can change during a hover.
        let screens = NSScreen.screens
        guard let screen = screens.first(where: { displayUUID($0) == anchor.display }) ?? screens.first else { return }
        let area = screen.visibleFrame
        let full = anchor.frame(in: area, size: size, expanded: true)
        let expanded = acceptingFiles || full.contains(NSEvent.mouseLocation)
        let frame = anchor.frame(in: area, size: size, expanded: expanded)
        move(to: frame, animated: true)
        if !panel.isVisible { panel.orderFrontRegardless() }
    }

    override func draw(_ dirtyRect: NSRect) {
        // Keep the transparent margin clickable after expansion, especially at the very edge.
        NSColor.black.withAlphaComponent(0.01).setFill()
        bounds.fill()
        let origin = CGPoint(x: anchor.side == .left ? bounds.width - size : 0,
                             y: anchor.side == .bottom ? bounds.height - size : 0)
        let rect = NSRect(origin: origin, size: NSSize(width: size, height: size))
        icon.draw(in: rect)
        if acceptingFiles {
            NSColor.controlAccentColor.setStroke()
            let ring = NSBezierPath(roundedRect: rect.insetBy(dx: 2, dy: 2), xRadius: 12, yRadius: 12)
            ring.lineWidth = 3
            ring.stroke()
        }
    }

    private func files(_ sender: NSDraggingInfo) -> [URL] {
        sender.draggingPasteboard.readObjects(forClasses: [NSURL.self],
            options: [.urlReadingFileURLsOnly: true]) as? [URL] ?? []
    }

    override func draggingEntered(_ sender: NSDraggingInfo) -> NSDragOperation {
        guard sender.draggingSourceOperationMask.contains(.copy), !files(sender).isEmpty else { return [] }
        acceptingFiles = true
        place()
        return .copy
    }

    override func draggingExited(_ sender: NSDraggingInfo?) {
        acceptingFiles = false
        place()
    }

    override func performDragOperation(_ sender: NSDraggingInfo) -> Bool {
        defer { draggingExited(sender) }
        let urls = files(sender)
        guard !urls.isEmpty, let delegate else { return false }
        guard delegate.model.store != nil else {
            delegate.showMain()
            return false
        }
        guard delegate.actions.confirmSend(urls.count == 1 ? urls[0].lastPathComponent : "\(urls.count) files", to: .all) else {
            return false
        }
        delegate.actions.send(urls, to: .all)
        return true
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
              let id = displayUUID(screen) else { return }
        if !dragging {
            let frame = panel.frame
            let x = anchor.side == .left ? frame.maxX - size : frame.minX
            let y = anchor.side == .bottom ? frame.maxY - size : frame.minY
            grabOffset = CGPoint(x: start.x - x, y: start.y - y)
            dragging = true
        }
        anchor = EdgeAnchor(nearest: point, in: screen.visibleFrame, display: id)
        move(to: CGRect(x: (point.x - grabOffset.x).rounded(), y: (point.y - grabOffset.y).rounded(),
                        width: size, height: size), animated: false)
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
