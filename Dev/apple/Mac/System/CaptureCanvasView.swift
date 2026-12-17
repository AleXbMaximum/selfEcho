import AppKit
import Carbon.HIToolbox
import SelfEchoKit
import SwiftUI

/// One display's frozen picture: it draws the selection, takes the mouse and keyboard, and holds
/// the toolbar while its display is the active one.
@MainActor
final class CaptureCanvasView: NSView {
    let capture: DisplayCapture
    private weak var controller: CaptureOverlayController?
    private var selection: CaptureSelection
    /// The window under the pointer while nothing is selected, which a click selects.
    private var hoveredWindow: CGRect?
    private var pointer: CGPoint = .zero
    /// The selection when the press began, to tell whether the press changed it.
    private var rectAtPress: CGRect?
    private var toolbarHost: NSHostingView<CaptureToolbar>?

    init(capture: DisplayCapture, controller: CaptureOverlayController) {
        self.capture = capture
        self.controller = controller
        let bounds = CGRect(origin: .zero, size: capture.screenFrame.size)
        selection = CaptureSelection(bounds: bounds)
        super.init(frame: bounds)
        addTrackingArea(NSTrackingArea(rect: .zero, options: [.mouseMoved, .activeAlways, .inVisibleRect],
                                       owner: self, userInfo: nil))
    }

    required init?(coder: NSCoder) { nil }

    override var acceptsFirstResponder: Bool { true }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    /// The selected pixels of the capture; `nil` without a selection.
    func selectedImage() -> CGImage? {
        guard let rect = selection.rect else { return nil }
        return CaptureGeometry.crop(capture.image, to: rect, scale: capture.backingScale)
    }

    func clearSelection() {
        selection.clear()
        hoveredWindow = nil
        removeToolbar()
        needsDisplay = true
    }

    /// The shared toolbar state changed: the size badge and the toolbar follow it.
    func modelChanged() {
        needsDisplay = true
        layoutToolbar()
    }

    func updateHover(atScreenPoint point: CGPoint) {
        updateHover(at: CGPoint(x: point.x - capture.screenFrame.minX, y: point.y - capture.screenFrame.minY))
    }

    private func updateHover(at point: CGPoint) {
        pointer = point
        guard selection.rect == nil else { return }
        let next = capture.windowRects.first { $0.contains(point) }
        if next != hoveredWindow {
            hoveredWindow = next
            needsDisplay = true
        }
    }

    override func keyDown(with event: NSEvent) {
        let selected = selection.rect != nil
        if event.keyCode == UInt16(kVK_Escape) {
            controller?.escape()
        } else if selected, event.keyCode == UInt16(kVK_Return) || event.keyCode == UInt16(kVK_ANSI_KeypadEnter),
                  let controller {
            controller.sendImage(to: controller.model.defaultConversation)
        } else if selected, event.modifierFlags.contains(.command),
                  event.charactersIgnoringModifiers?.lowercased() == "c" {
            controller?.copyImage()
        } else {
            super.keyDown(with: event)
        }
    }

    override func mouseMoved(with event: NSEvent) {
        let point = convert(event.locationInWindow, from: nil)
        pointer = point
        guard let rect = selection.rect else {
            updateHover(at: point)
            NSCursor.crosshair.set()
            return
        }
        if selection.handle(at: point) != nil {
            NSCursor.crosshair.set()
        } else if rect.contains(point) {
            NSCursor.openHand.set()
        } else {
            NSCursor.arrow.set()
        }
    }

    override func mouseDown(with event: NSEvent) {
        controller?.activate(self)
        let point = convert(event.locationInWindow, from: nil)
        if let host = toolbarHost, !host.isHidden, host.frame.contains(point) { return }
        pointer = point
        rectAtPress = selection.rect
        controller?.closePopover()
        selection.press(at: point)
        toolbarHost?.isHidden = true
        needsDisplay = true
    }

    override func mouseDragged(with event: NSEvent) {
        pointer = selection.clamped(convert(event.locationInWindow, from: nil))
        selection.drag(to: pointer)
        if selection.rect != nil { hoveredWindow = nil }
        needsDisplay = true
    }

    override func mouseUp(with event: NSEvent) {
        guard selection.gesture != nil else { return }
        pointer = selection.clamped(convert(event.locationInWindow, from: nil))
        let selected = selection.release(at: pointer, window: hoveredWindow)
        hoveredWindow = nil
        needsDisplay = true
        if selected {
            showToolbar()
        } else {
            removeToolbar()
            updateHover(at: pointer)
        }
        if selection.rect != rectAtPress {
            controller?.selectionChanged()
        }
    }

    override func rightMouseDown(with event: NSEvent) {
        if selection.rect != nil {
            clearSelection()
            controller?.selectionChanged()
        } else {
            controller?.close()
        }
    }

    override func draw(_ dirtyRect: NSRect) {
        guard let ctx = NSGraphicsContext.current?.cgContext else { return }
        ctx.draw(capture.image, in: bounds)

        // Dim everything outside the selection or the window under the pointer.
        let shown = selection.rect ?? hoveredWindow
        ctx.setFillColor(NSColor.black.withAlphaComponent(0.42).cgColor)
        if let shown {
            let path = CGMutablePath()
            path.addRect(bounds)
            path.addRect(shown)
            ctx.addPath(path)
            ctx.fillPath(using: .evenOdd)

            ctx.setStrokeColor(NSColor.controlAccentColor.cgColor)
            ctx.setLineWidth(selection.rect != nil ? 2.0 : 1.5)
            ctx.stroke(shown.insetBy(dx: -0.5, dy: -0.5))

            if selection.rect != nil {
                drawHandles(in: shown, ctx: ctx)
                drawSizeBadge(above: shown)
            }
        } else {
            ctx.fill(bounds)
            drawHintBanner()
        }

        if selection.gesture != nil {
            drawLoupe(near: pointer, ctx: ctx)
        }
    }

    private func drawHandles(in rect: CGRect, ctx: CGContext) {
        for handle in CaptureSelection.Handle.allCases {
            let center = handle.point(in: rect)
            let circle = CGRect(x: center.x - 4.5, y: center.y - 4.5, width: 9, height: 9)
            ctx.setFillColor(NSColor.white.cgColor)
            ctx.fillEllipse(in: circle)
            ctx.setStrokeColor(NSColor.controlAccentColor.cgColor)
            ctx.setLineWidth(1.8)
            ctx.strokeEllipse(in: circle)
        }
    }

    /// The size the screenshot will have, in the resolution the toolbar has chosen.
    private func drawSizeBadge(above rect: CGRect) {
        guard let settings = controller?.model.settings else { return }
        let native = settings.scale == .native
        let factor: CGFloat = native ? capture.backingScale : 1
        let width = max(1, Int((rect.width * factor).rounded()))
        let height = max(1, Int((rect.height * factor).rounded()))
        let scaleLabel = native ? "\(Int(max(1, capture.backingScale.rounded())))x Retina" : "1x Logical"
        let text = "\(width) × \(height) px · \(scaleLabel)"
        let attrs: [NSAttributedString.Key: Any] = [
            .font: NSFont.monospacedSystemFont(ofSize: 12, weight: .medium),
            .foregroundColor: NSColor.white,
        ]
        let size = (text as NSString).size(withAttributes: attrs)
        let pillSize = CGSize(width: size.width + 18, height: size.height + 8)
        let originY = rect.maxY + 8 + pillSize.height <= bounds.maxY ? rect.maxY + 8 : max(8, rect.maxY - pillSize.height - 8)
        let originX = min(bounds.maxX - pillSize.width - 8, max(8, rect.minX))
        let pillRect = CGRect(origin: CGPoint(x: originX, y: originY), size: pillSize)
        let path = NSBezierPath(roundedRect: pillRect, xRadius: pillSize.height / 2, yRadius: pillSize.height / 2)
        NSColor.black.withAlphaComponent(0.72).setFill()
        path.fill()
        NSColor.white.withAlphaComponent(0.22).setStroke()
        path.lineWidth = 0.75
        path.stroke()
        (text as NSString).draw(at: CGPoint(x: pillRect.minX + 9, y: pillRect.minY + 4), withAttributes: attrs)
    }

    private func drawHintBanner() {
        let text = "Drag to select a region or click a window · Esc to cancel"
        let attrs: [NSAttributedString.Key: Any] = [
            .font: NSFont.systemFont(ofSize: 13, weight: .medium),
            .foregroundColor: NSColor.white,
        ]
        let size = (text as NSString).size(withAttributes: attrs)
        let pill = CGRect(
            x: (bounds.width - size.width - 28) / 2,
            y: bounds.height - 76,
            width: size.width + 28,
            height: size.height + 14
        )
        let path = NSBezierPath(roundedRect: pill, xRadius: pill.height / 2, yRadius: pill.height / 2)
        NSColor.black.withAlphaComponent(0.68).setFill()
        path.fill()
        (text as NSString).draw(at: CGPoint(x: pill.minX + 14, y: pill.minY + 7), withAttributes: attrs)
    }

    private func drawLoupe(near point: CGPoint, ctx: CGContext) {
        let loupeSize: CGFloat = 104
        let samplePoints: CGFloat = 26
        let sampleRect = CGRect(
            x: point.x - samplePoints / 2,
            y: point.y - samplePoints / 2,
            width: samplePoints,
            height: samplePoints
        )
        guard let cropped = CaptureGeometry.crop(capture.image, to: sampleRect, scale: capture.backingScale) else {
            return
        }

        let lx = point.x + 24 + loupeSize <= bounds.maxX ? point.x + 24 : max(8, point.x - 24 - loupeSize)
        let ly = point.y - 24 - loupeSize >= 8 ? point.y - 24 - loupeSize : min(bounds.maxY - loupeSize - 8, point.y + 24)
        let box = CGRect(x: lx, y: ly, width: loupeSize, height: loupeSize)

        ctx.saveGState()
        let clip = CGPath(roundedRect: box, cornerWidth: 12, cornerHeight: 12, transform: nil)
        ctx.addPath(clip)
        ctx.clip()
        ctx.interpolationQuality = .none
        ctx.draw(cropped, in: box)

        ctx.setStrokeColor(NSColor.controlAccentColor.withAlphaComponent(0.85).cgColor)
        ctx.setLineWidth(1)
        ctx.move(to: CGPoint(x: box.minX, y: box.midY))
        ctx.addLine(to: CGPoint(x: box.maxX, y: box.midY))
        ctx.move(to: CGPoint(x: box.midX, y: box.minY))
        ctx.addLine(to: CGPoint(x: box.midX, y: box.maxY))
        ctx.strokePath()
        ctx.restoreGState()

        let border = NSBezierPath(roundedRect: box, xRadius: 12, yRadius: 12)
        NSColor.white.withAlphaComponent(0.85).setStroke()
        border.lineWidth = 1.5
        border.stroke()
    }

    private func showToolbar() {
        if toolbarHost == nil, let controller {
            let host = NSHostingView(rootView: CaptureToolbar(controller: controller, backingScale: capture.backingScale))
            addSubview(host)
            toolbarHost = host
        }
        toolbarHost?.isHidden = false
        layoutToolbar()
    }

    private func removeToolbar() {
        toolbarHost?.removeFromSuperview()
        toolbarHost = nil
    }

    private func layoutToolbar() {
        placeToolbar()
        // SwiftUI applies a popover opened or closed through the model on its next update.
        DispatchQueue.main.async { [weak self] in
            self?.placeToolbar()
        }
    }

    /// Under the selection's right edge, else above it, else inside it.
    private func placeToolbar() {
        guard let rect = selection.rect, let host = toolbarHost else { return }
        host.layoutSubtreeIfNeeded()
        let size = host.fittingSize
        let x = min(bounds.maxX - size.width - 10, max(10, rect.maxX - size.width))
        let below = rect.minY - size.height - 10
        let above = rect.maxY + 10
        let y = if below >= 10 {
            below
        } else if above + size.height <= bounds.maxY - 10 {
            above
        } else {
            max(10, rect.minY + 10)
        }
        host.frame = CGRect(origin: CGPoint(x: x, y: y), size: size)
    }
}
