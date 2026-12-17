import AppKit
import SelfEchoCore
import SelfEchoKit
import SwiftUI

/// Coordinates multi-display frozen screenshot overlays, selection, floating Liquid Glass toolbar,
/// instant offline OCR/Markdown, and quality switching.
@MainActor
final class CaptureOverlayController {
    private var panels: [CapturePanel] = []
    private let settings: ScreenshotSettings
    private let devices: [Device]
    private let defaultConversation: Conversation
    private let onSendImage: (CGImage, CGFloat, ScreenshotSettings, Conversation, OCRResult?) -> Void
    private let onSendText: (String, Conversation) -> Void
    private let onCopyImage: (CGImage, CGFloat, ScreenshotSettings) -> Void
    private let onCopyText: (String) -> Void
    private let onSettingsChanged: (ScreenshotSettings) -> Void
    private let onDismiss: () -> Void

    init(
        captures: [DisplayCapture],
        settings: ScreenshotSettings,
        devices: [Device],
        defaultConversation: Conversation,
        onSendImage: @escaping (CGImage, CGFloat, ScreenshotSettings, Conversation, OCRResult?) -> Void,
        onSendText: @escaping (String, Conversation) -> Void,
        onCopyImage: @escaping (CGImage, CGFloat, ScreenshotSettings) -> Void,
        onCopyText: @escaping (String) -> Void,
        onSettingsChanged: @escaping (ScreenshotSettings) -> Void,
        onDismiss: @escaping () -> Void
    ) {
        self.settings = settings
        self.devices = devices
        self.defaultConversation = defaultConversation
        self.onSendImage = onSendImage
        self.onSendText = onSendText
        self.onCopyImage = onCopyImage
        self.onCopyText = onCopyText
        self.onSettingsChanged = onSettingsChanged
        self.onDismiss = onDismiss

        for capture in captures {
            let panel = CapturePanel(
                capture: capture,
                settings: settings,
                devices: devices,
                defaultConversation: defaultConversation,
                onActivateDisplay: { [weak self] active in self?.clearOtherSelections(except: active) },
                onSendImage: { [weak self] image, scale, cfg, conv, ocr in
                    guard let self else { return }
                    let handler = self.onSendImage
                    self.close()
                    handler(image, scale, cfg, conv, ocr)
                },
                onSendText: { [weak self] text, conv in
                    guard let self else { return }
                    let handler = self.onSendText
                    self.close()
                    handler(text, conv)
                },
                onCopyImage: { [weak self] image, scale, cfg in
                    guard let self else { return }
                    let handler = self.onCopyImage
                    self.close()
                    handler(image, scale, cfg)
                },
                onCopyText: { [weak self] text in
                    self?.onCopyText(text)
                },
                onSettingsChanged: { [weak self] updated in
                    self?.onSettingsChanged(updated)
                },
                onCancel: { [weak self] in
                    self?.close()
                }
            )
            panels.append(panel)
        }
    }

    func show() {
        NSApp.activate(ignoringOtherApps: true)
        let mouse = NSEvent.mouseLocation
        var keyPanel: CapturePanel?
        for panel in panels {
            panel.orderFrontRegardless()
            if panel.frame.contains(mouse) {
                keyPanel = panel
                panel.refreshHover(atGlobalPoint: mouse)
            }
        }
        (keyPanel ?? panels.first)?.makeKey()
    }

    func close() {
        guard !panels.isEmpty else { return }
        for panel in panels {
            panel.orderOut(nil)
            panel.contentView = nil
        }
        panels.removeAll()
        onDismiss()
    }

    private func clearOtherSelections(except active: CapturePanel) {
        for panel in panels where panel !== active {
            panel.clearSelection()
        }
    }
}

@MainActor
private final class CapturePanel: NSPanel {
    private var canvas: CaptureCanvasView?

    init(
        capture: DisplayCapture,
        settings: ScreenshotSettings,
        devices: [Device],
        defaultConversation: Conversation,
        onActivateDisplay: @escaping (CapturePanel) -> Void,
        onSendImage: @escaping (CGImage, CGFloat, ScreenshotSettings, Conversation, OCRResult?) -> Void,
        onSendText: @escaping (String, Conversation) -> Void,
        onCopyImage: @escaping (CGImage, CGFloat, ScreenshotSettings) -> Void,
        onCopyText: @escaping (String) -> Void,
        onSettingsChanged: @escaping (ScreenshotSettings) -> Void,
        onCancel: @escaping () -> Void
    ) {
        super.init(
            contentRect: capture.screenFrame,
            styleMask: [.borderless],
            backing: .buffered,
            defer: false
        )
        isOpaque = true
        backgroundColor = .black
        hasShadow = false
        hidesOnDeactivate = false
        isExcludedFromWindowsMenu = true
        level = .screenSaver
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary]
        acceptsMouseMovedEvents = true

        let view = CaptureCanvasView(
            capture: capture,
            settings: settings,
            devices: devices,
            defaultConversation: defaultConversation,
            onActivate: { [weak self] in
                guard let self else { return }
                self.makeKey()
                onActivateDisplay(self)
            },
            onSendImage: onSendImage,
            onSendText: onSendText,
            onCopyImage: onCopyImage,
            onCopyText: onCopyText,
            onSettingsChanged: onSettingsChanged,
            onCancel: onCancel
        )
        canvas = view
        contentView = view
    }

    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { true }

    func clearSelection() {
        canvas?.clearSelection()
    }

    func refreshHover(atGlobalPoint globalPoint: CGPoint) {
        let local = CGPoint(x: globalPoint.x - frame.minX, y: globalPoint.y - frame.minY)
        canvas?.updateHover(at: local)
    }
}

@MainActor
@Observable
private final class ToolbarModel {
    var settings: ScreenshotSettings
    let backingScale: CGFloat
    var pixelSize: CGSize = .zero
    var estimatedBytes: Int?
    var openPopover: PopoverKind?
    var ocrLoading = false
    var ocrResult: OCRResult?
    var ocrError: String?
    var ocrMode: OCRViewMode = .markdown
    let devices: [Device]
    let defaultConversation: Conversation

    enum PopoverKind { case quality, ocr }
    enum OCRViewMode: String, CaseIterable { case markdown = "Markdown", plain = "Plain" }

    init(settings: ScreenshotSettings, backingScale: CGFloat, devices: [Device], defaultConversation: Conversation) {
        self.settings = settings
        self.backingScale = backingScale
        self.devices = devices
        self.defaultConversation = defaultConversation
    }
}

@MainActor
private final class CaptureCanvasView: NSView {
    private enum DragMode {
        case none
        case draw(start: CGPoint)
        case move(origin: CGPoint, initial: CGRect)
        case resize(handle: Handle, initial: CGRect)
    }

    private enum Handle: CaseIterable {
        case topLeft, top, topRight, left, right, bottomLeft, bottom, bottomRight
    }

    private let capture: DisplayCapture
    private let toolbarModel: ToolbarModel
    private let onActivate: () -> Void
    private let onSendImage: (CGImage, CGFloat, ScreenshotSettings, Conversation, OCRResult?) -> Void
    private let onSendText: (String, Conversation) -> Void
    private let onCopyImage: (CGImage, CGFloat, ScreenshotSettings) -> Void
    private let onCopyText: (String) -> Void
    private let onSettingsChanged: (ScreenshotSettings) -> Void
    private let onCancel: () -> Void

    private var selection: CGRect?
    private var hoveredWindow: CGRect?
    private var dragMode: DragMode = .none
    private var pointerLocation: CGPoint = .zero
    private var isDragging = false

    private var toolbarHost: NSHostingView<CaptureFloatingToolbar>?
    private var ocrTask: Task<Void, Never>?
    private var estimateTask: Task<Void, Never>?

    init(
        capture: DisplayCapture,
        settings: ScreenshotSettings,
        devices: [Device],
        defaultConversation: Conversation,
        onActivate: @escaping () -> Void,
        onSendImage: @escaping (CGImage, CGFloat, ScreenshotSettings, Conversation, OCRResult?) -> Void,
        onSendText: @escaping (String, Conversation) -> Void,
        onCopyImage: @escaping (CGImage, CGFloat, ScreenshotSettings) -> Void,
        onCopyText: @escaping (String) -> Void,
        onSettingsChanged: @escaping (ScreenshotSettings) -> Void,
        onCancel: @escaping () -> Void
    ) {
        self.capture = capture
        self.toolbarModel = ToolbarModel(
            settings: settings,
            backingScale: capture.backingScale,
            devices: devices,
            defaultConversation: defaultConversation
        )
        self.onActivate = onActivate
        self.onSendImage = onSendImage
        self.onSendText = onSendText
        self.onCopyImage = onCopyImage
        self.onCopyText = onCopyText
        self.onSettingsChanged = onSettingsChanged
        self.onCancel = onCancel
        super.init(frame: CGRect(origin: .zero, size: capture.screenFrame.size))

        let tracking = NSTrackingArea(
            rect: .zero,
            options: [.mouseMoved, .activeAlways, .inVisibleRect],
            owner: self,
            userInfo: nil
        )
        addTrackingArea(tracking)
    }

    required init?(coder: NSCoder) { nil }

    override var acceptsFirstResponder: Bool { true }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    func clearSelection() {
        selection = nil
        hoveredWindow = nil
        dragMode = .none
        isDragging = false
        toolbarModel.openPopover = nil
        toolbarModel.ocrResult = nil
        toolbarModel.ocrError = nil
        ocrTask?.cancel()
        estimateTask?.cancel()
        toolbarHost?.removeFromSuperview()
        toolbarHost = nil
        needsDisplay = true
    }

    override func keyDown(with event: NSEvent) {
        if event.keyCode == 53 { // Escape
            if toolbarModel.openPopover != nil {
                toolbarModel.openPopover = nil
                layoutToolbar()
            } else {
                onCancel()
            }
            return
        }
        if (event.keyCode == 36 || event.keyCode == 76), selection != nil { // Return / Enter
            triggerSend(to: toolbarModel.defaultConversation)
            return
        }
        if event.modifierFlags.contains(.command), event.charactersIgnoringModifiers?.lowercased() == "c",
           selection != nil {
            triggerCopy()
            return
        }
        super.keyDown(with: event)
    }

    func updateHover(at point: CGPoint) {
        pointerLocation = point
        guard selection == nil else { return }
        let next = capture.windowRects.first { $0.contains(point) }
        if next != hoveredWindow {
            hoveredWindow = next
            needsDisplay = true
        }
    }

    override func mouseMoved(with event: NSEvent) {
        let point = convert(event.locationInWindow, from: nil)
        pointerLocation = point
        guard selection == nil else {
            updateCursor(at: point)
            return
        }
        updateHover(at: point)
        NSCursor.crosshair.set()
    }

    override func mouseDown(with event: NSEvent) {
        onActivate()
        let point = convert(event.locationInWindow, from: nil)
        pointerLocation = point

        if let host = toolbarHost, host.frame.contains(point) {
            return
        }

        if let current = selection {
            if let handle = hitHandle(at: point, in: current) {
                dragMode = .resize(handle: handle, initial: current)
                isDragging = true
                toolbarModel.openPopover = nil
                hideToolbarDuringDrag()
                return
            }
            if current.contains(point) {
                dragMode = .move(origin: point, initial: current)
                isDragging = true
                toolbarModel.openPopover = nil
                hideToolbarDuringDrag()
                return
            }
        }

        // Start a fresh drag selection (or click to snap to hovered window).
        invalidateOCR()
        dragMode = .draw(start: point)
        isDragging = true
        toolbarModel.openPopover = nil
        hideToolbarDuringDrag()
        needsDisplay = true
    }

    override func mouseDragged(with event: NSEvent) {
        let point = clampToBounds(convert(event.locationInWindow, from: nil))
        pointerLocation = point
        switch dragMode {
        case .none:
            return
        case .draw(let start):
            let rect = CGRect(
                x: min(start.x, point.x),
                y: min(start.y, point.y),
                width: abs(point.x - start.x),
                height: abs(point.y - start.y)
            )
            if rect.width >= 4 || rect.height >= 4 {
                selection = rect
                hoveredWindow = nil
            }
        case .move(let origin, let initial):
            let dx = point.x - origin.x
            let dy = point.y - origin.y
            let clampedX = min(bounds.width - initial.width, max(0, initial.minX + dx))
            let clampedY = min(bounds.height - initial.height, max(0, initial.minY + dy))
            selection = CGRect(x: clampedX, y: clampedY, width: initial.width, height: initial.height)
        case .resize(let handle, let initial):
            selection = resizedRect(initial: initial, handle: handle, to: point)
        }
        needsDisplay = true
    }

    override func mouseUp(with event: NSEvent) {
        let point = clampToBounds(convert(event.locationInWindow, from: nil))
        pointerLocation = point
        defer {
            dragMode = .none
            isDragging = false
            needsDisplay = true
        }

        if case .draw(let start) = dragMode, hypot(point.x - start.x, point.y - start.y) < 5 {
            if let windowRect = hoveredWindow {
                selection = windowRect
                hoveredWindow = nil
            } else {
                selection = nil
                return
            }
        }

        guard let current = selection, current.width >= 6, current.height >= 6 else {
            selection = nil
            return
        }
        invalidateOCR()
        showToolbar()
        refreshEstimate()
    }

    override func rightMouseDown(with event: NSEvent) {
        if selection != nil {
            clearSelection()
        } else {
            onCancel()
        }
    }

    override func draw(_ dirtyRect: NSRect) {
        guard let ctx = NSGraphicsContext.current?.cgContext else { return }
        ctx.draw(capture.image, in: bounds)

        // Dim everything outside the active selection or hovered window.
        let activeRect = selection ?? hoveredWindow
        ctx.setFillColor(NSColor.black.withAlphaComponent(0.42).cgColor)
        if let activeRect {
            let path = CGMutablePath()
            path.addRect(bounds)
            path.addRect(activeRect)
            ctx.addPath(path)
            ctx.fillPath(using: .evenOdd)

            // Crisp border.
            let accent = NSColor.controlAccentColor.cgColor
            ctx.setStrokeColor(accent)
            ctx.setLineWidth(selection != nil ? 2.0 : 1.5)
            ctx.stroke(activeRect.insetBy(dx: -0.5, dy: -0.5))

            if selection != nil {
                drawHandles(in: activeRect, ctx: ctx)
                drawDimensionBadge(above: activeRect)
            }
        } else {
            ctx.fill(bounds)
            drawHintBanner()
        }

        if isDragging {
            drawLoupe(near: pointerLocation, ctx: ctx)
        }
    }

    private func drawHandles(in rect: CGRect, ctx: CGContext) {
        for handle in Handle.allCases {
            let center = handlePoint(handle, in: rect)
            let circle = CGRect(x: center.x - 4.5, y: center.y - 4.5, width: 9, height: 9)
            ctx.setFillColor(NSColor.white.cgColor)
            ctx.fillEllipse(in: circle)
            ctx.setStrokeColor(NSColor.controlAccentColor.cgColor)
            ctx.setLineWidth(1.8)
            ctx.strokeEllipse(in: circle)
        }
    }

    private func drawDimensionBadge(above rect: CGRect) {
        let factor: CGFloat = toolbarModel.settings.scale == .native ? capture.backingScale : 1
        let pxW = max(1, Int((rect.width * factor).rounded()))
        let pxH = max(1, Int((rect.height * factor).rounded()))
        let scaleLabel = toolbarModel.settings.scale == .native
            ? "\(Int(max(1, capture.backingScale.rounded())))x Retina"
            : "1x Logical"
        let text = "\(pxW) × \(pxH) px · \(scaleLabel)"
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
        guard let cropped = ScreenCaptureSession.crop(capture, localRect: sampleRect) else { return }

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
        if toolbarHost == nil {
            let root = CaptureFloatingToolbar(
                model: toolbarModel,
                onQualityChanged: { [weak self] next in
                    guard let self else { return }
                    self.toolbarModel.settings = next
                    self.onSettingsChanged(next)
                    self.needsDisplay = true
                    self.refreshEstimate()
                    self.layoutToolbar()
                },
                onToggleOCR: { [weak self] in self?.toggleOCRPopover() },
                onCopyImage: { [weak self] in self?.triggerCopy() },
                onSendImage: { [weak self] target in self?.triggerSend(to: target) },
                onCopyText: { [weak self] text in self?.onCopyText(text) },
                onSendText: { [weak self] text in
                    guard let self else { return }
                    self.onSendText(text, self.toolbarModel.defaultConversation)
                },
                onCancel: { [weak self] in self?.onCancel() },
                onLayoutChanged: { [weak self] in self?.layoutToolbar() }
            )
            let host = NSHostingView(rootView: root)
            addSubview(host)
            toolbarHost = host
        }
        toolbarHost?.isHidden = false
        layoutToolbar()
    }

    private func hideToolbarDuringDrag() {
        toolbarHost?.isHidden = true
    }

    private func layoutToolbar() {
        applyToolbarFrame()
        // SwiftUI @Observable popover changes apply on the next layout turn; re-measure once settled.
        DispatchQueue.main.async { [weak self] in
            self?.applyToolbarFrame()
        }
    }

    private func applyToolbarFrame() {
        guard let selection, let host = toolbarHost else { return }
        host.layoutSubtreeIfNeeded()
        let size = host.fittingSize
        let x = min(bounds.maxX - size.width - 10, max(10, selection.maxX - size.width))
        let belowY = selection.minY - size.height - 10
        let aboveY = selection.maxY + 10
        let y: CGFloat
        if belowY >= 10 {
            y = belowY
        } else if aboveY + size.height <= bounds.maxY - 10 {
            y = aboveY
        } else {
            y = max(10, selection.minY + 10)
        }
        host.frame = CGRect(origin: CGPoint(x: x, y: y), size: size)
    }

    private func invalidateOCR() {
        ocrTask?.cancel()
        toolbarModel.ocrLoading = false
        toolbarModel.ocrResult = nil
        toolbarModel.ocrError = nil
    }

    private func toggleOCRPopover() {
        if toolbarModel.openPopover == .ocr {
            toolbarModel.openPopover = nil
            layoutToolbar()
            return
        }
        toolbarModel.openPopover = .ocr
        layoutToolbar()
        if toolbarModel.ocrResult == nil, !toolbarModel.ocrLoading {
            runInstantOCR()
        }
    }

    private func runInstantOCR() {
        guard let selection, let cropped = ScreenCaptureSession.crop(capture, localRect: selection) else { return }
        toolbarModel.ocrLoading = true
        toolbarModel.ocrError = nil
        ocrTask?.cancel()
        ocrTask = Task {
            do {
                let result = try await Task.detached {
                    try await VisionRecognizer.recognize(cgImage: cropped)
                }.value
                guard !Task.isCancelled else { return }
                toolbarModel.ocrLoading = false
                if let result {
                    toolbarModel.ocrResult = result
                } else {
                    toolbarModel.ocrError = "No text was detected in this selection."
                }
                layoutToolbar()
            } catch {
                guard !Task.isCancelled else { return }
                toolbarModel.ocrLoading = false
                toolbarModel.ocrError = error.localizedDescription
                layoutToolbar()
            }
        }
    }

    private func refreshEstimate() {
        guard let selection, let cropped = ScreenCaptureSession.crop(capture, localRect: selection) else { return }
        let settings = toolbarModel.settings
        let scale = capture.backingScale
        toolbarModel.pixelSize = CGSize(width: cropped.width, height: cropped.height)
        estimateTask?.cancel()
        estimateTask = Task {
            let bytes = await Task.detached {
                try? ScreenshotEncoder.encode(cropped, backingScale: scale, settings: settings).data.count
            }.value
            guard !Task.isCancelled else { return }
            toolbarModel.estimatedBytes = bytes
        }
    }

    private func triggerSend(to conversation: Conversation) {
        guard let selection, let cropped = ScreenCaptureSession.crop(capture, localRect: selection) else { return }
        onSendImage(cropped, capture.backingScale, toolbarModel.settings, conversation, toolbarModel.ocrResult)
    }

    private func triggerCopy() {
        guard let selection, let cropped = ScreenCaptureSession.crop(capture, localRect: selection) else { return }
        onCopyImage(cropped, capture.backingScale, toolbarModel.settings)
    }

    private func clampToBounds(_ point: CGPoint) -> CGPoint {
        CGPoint(x: min(bounds.maxX, max(0, point.x)), y: min(bounds.maxY, max(0, point.y)))
    }

    private func handlePoint(_ handle: Handle, in rect: CGRect) -> CGPoint {
        switch handle {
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

    private func hitHandle(at point: CGPoint, in rect: CGRect) -> Handle? {
        Handle.allCases.first { hypot(point.x - handlePoint($0, in: rect).x, point.y - handlePoint($0, in: rect).y) <= 10 }
    }

    private func resizedRect(initial: CGRect, handle: Handle, to point: CGPoint) -> CGRect {
        var minX = initial.minX
        var maxX = initial.maxX
        var minY = initial.minY
        var maxY = initial.maxY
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
        return CGRect(
            x: min(minX, maxX),
            y: min(minY, maxY),
            width: max(8, abs(maxX - minX)),
            height: max(8, abs(maxY - minY))
        )
    }

    private func updateCursor(at point: CGPoint) {
        guard let selection else { NSCursor.crosshair.set(); return }
        if hitHandle(at: point, in: selection) != nil {
            NSCursor.crosshair.set()
        } else if selection.contains(point) {
            NSCursor.openHand.set()
        } else {
            NSCursor.arrow.set()
        }
    }
}

private struct CaptureFloatingToolbar: View {
    let model: ToolbarModel
    let onQualityChanged: (ScreenshotSettings) -> Void
    let onToggleOCR: () -> Void
    let onCopyImage: () -> Void
    let onSendImage: (Conversation) -> Void
    let onCopyText: (String) -> Void
    let onSendText: (String) -> Void
    let onCancel: () -> Void
    let onLayoutChanged: () -> Void

    var body: some View {
        VStack(alignment: .trailing, spacing: 8) {
            if model.openPopover == .quality {
                qualityPopover
            } else if model.openPopover == .ocr {
                ocrPopover
            }

            HStack(spacing: 6) {
                Button {
                    model.openPopover = model.openPopover == .quality ? nil : .quality
                    onLayoutChanged()
                } label: {
                    HStack(spacing: 5) {
                        Circle()
                            .fill(Color.green)
                            .frame(width: 6, height: 6)
                        Text(model.settings.shortLabel(backingScale: model.backingScale))
                            .font(.callout.monospacedDigit().weight(.medium))
                        Image(systemName: "chevron.down")
                            .font(.caption2)
                            .foregroundStyle(.secondary)
                    }
                    .padding(.horizontal, 10)
                    .padding(.vertical, 6)
                }
                .buttonStyle(.borderless)

                Divider().frame(height: 18)

                Button(action: onToggleOCR) {
                    Label("OCR / MD", systemImage: "text.viewfinder")
                        .font(.callout.weight(.medium))
                        .padding(.horizontal, 8)
                        .padding(.vertical, 6)
                }
                .buttonStyle(.borderless)

                Button(action: onCopyImage) {
                    Label("Copy", systemImage: "doc.on.doc")
                        .font(.callout.weight(.medium))
                        .padding(.horizontal, 8)
                        .padding(.vertical, 6)
                }
                .buttonStyle(.borderless)

                Divider().frame(height: 18)

                // Concise "Send" button + split menu for direct single-device sends.
                HStack(spacing: 0) {
                    Button {
                        onSendImage(model.defaultConversation)
                    } label: {
                        Label("Send", systemImage: "arrow.up")
                            .font(.callout.weight(.semibold))
                            .padding(.leading, 12)
                            .padding(.trailing, otherDevices.isEmpty ? 12 : 8)
                            .padding(.vertical, 6)
                    }
                    .buttonStyle(.borderedProminent)
                    .buttonBorderShape(.capsule)

                    if !otherDevices.isEmpty {
                        Menu {
                            Button("Everyone") { onSendImage(.all) }
                            Divider()
                            ForEach(otherDevices, id: \.id) { device in
                                Button(device.online ? "\(device.name) (online)" : device.name) {
                                    onSendImage(.with(device: device.id))
                                }
                            }
                        } label: {
                            Image(systemName: "chevron.down")
                                .font(.caption.weight(.semibold))
                                .padding(.horizontal, 6)
                                .padding(.vertical, 6)
                        }
                        .menuStyle(.borderlessButton)
                        .menuIndicator(.hidden)
                        .fixedSize()
                        .help("Send directly to a device")
                    }
                }

                Button(action: onCancel) {
                    Image(systemName: "xmark")
                        .font(.callout.weight(.medium))
                        .foregroundStyle(.secondary)
                        .padding(6)
                }
                .buttonStyle(.borderless)
                .help("Cancel (Esc)")
            }
            .padding(.horizontal, 10)
            .padding(.vertical, 6)
            .glassEffect(.regular, in: .capsule)
        }
        .padding(4)
    }

    private var otherDevices: [Device] {
        model.devices.filter { !$0.isThis }
    }

    private var qualityPopover: some View {
        let shape = RoundedRectangle(cornerRadius: 16, style: .continuous)
        return VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("Screenshot quality")
                    .font(.headline)
                Spacer()
                if let bytes = model.estimatedBytes {
                    Text("~\(Format.size(UInt64(bytes)))")
                        .font(.callout.monospacedDigit())
                        .foregroundStyle(.secondary)
                }
            }
            Picker("Resolution", selection: Binding(
                get: { model.settings.scale },
                set: { next in
                    var updated = model.settings
                    updated.scale = next
                    onQualityChanged(updated)
                }
            )) {
                ForEach(ScreenshotScale.allCases, id: \.self) { scale in
                    Text(scale.title).tag(scale)
                }
            }
            .pickerStyle(.segmented)

            Picker("Format", selection: Binding(
                get: { model.settings.preset },
                set: { next in
                    var updated = model.settings
                    updated.applyPreset(next)
                    onQualityChanged(updated)
                }
            )) {
                ForEach(ScreenshotPreset.allCases, id: \.self) { preset in
                    Text(preset.title).tag(preset)
                }
            }

            VStack(alignment: .leading, spacing: 4) {
                HStack {
                    Text("JPEG quality")
                        .font(.callout)
                        .foregroundStyle(.secondary)
                    Spacer()
                    Text(model.settings.isLossless ? "Lossless PNG" : "\(model.settings.effectiveJpegQuality)%")
                        .font(.callout.monospacedDigit())
                }
                Slider(
                    value: Binding(
                        get: { Double(model.settings.effectiveJpegQuality) },
                        set: { value in
                            var updated = model.settings
                            updated.setCustomQuality(Int(value.rounded()))
                            onQualityChanged(updated)
                        }
                    ),
                    in: Double(ScreenshotSettings.minJpegQuality)...Double(ScreenshotSettings.maxJpegQuality),
                    step: 1
                )
            }
        }
        .padding(14)
        .frame(width: 280)
        .glassEffect(.regular, in: shape)
    }

    private var ocrPopover: some View {
        let shape = RoundedRectangle(cornerRadius: 16, style: .continuous)
        return VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("Recognized text")
                    .font(.headline)
                Spacer()
                Picker("", selection: Binding(
                    get: { model.ocrMode },
                    set: { model.ocrMode = $0 }
                )) {
                    ForEach(ToolbarModel.OCRViewMode.allCases, id: \.self) { mode in
                        Text(mode.rawValue).tag(mode)
                    }
                }
                .pickerStyle(.segmented)
                .labelsHidden()
                .frame(width: 150)
            }

            if model.ocrLoading {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text("Recognizing offline with Apple Vision…")
                        .font(.callout)
                        .foregroundStyle(.secondary)
                }
                .frame(maxWidth: .infinity, minHeight: 80)
            } else if let error = model.ocrError {
                Text(error)
                    .font(.callout)
                    .foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, alignment: .leading)
            } else if let result = model.ocrResult {
                let shown = model.ocrMode == .markdown ? result.markdown : result.text
                ScrollView {
                    Text(shown)
                        .font(.system(.callout, design: .monospaced))
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                .frame(maxHeight: 170)
                .padding(8)
                .background(.background.secondary, in: RoundedRectangle(cornerRadius: 10, style: .continuous))

                HStack(spacing: 8) {
                    Button("Copy Markdown") { onCopyText(result.markdown) }
                        .buttonStyle(.borderedProminent)
                        .buttonBorderShape(.capsule)
                        .controlSize(.small)
                    Button("Copy text") { onCopyText(result.text) }
                        .buttonStyle(.bordered)
                        .buttonBorderShape(.capsule)
                        .controlSize(.small)
                    Spacer()
                    Button("Send text") { onSendText(shown) }
                        .buttonStyle(.borderless)
                        .font(.callout)
                }
            }
        }
        .padding(14)
        .frame(width: 340)
        .glassEffect(.regular, in: shape)
    }
}
