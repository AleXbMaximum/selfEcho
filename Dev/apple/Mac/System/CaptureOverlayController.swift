import AppKit
import SelfEchoCore
import SelfEchoKit

/// A capture taken from the overlay, with what it is to be encoded as.
struct CapturedImage: Sendable {
    let image: CGImage
    let backingScale: CGFloat
    let settings: ScreenshotSettings
}

/// What a capture's result becomes, outside the overlay.
struct CaptureActions {
    let sendImage: @MainActor (CapturedImage, Conversation, OcrDocument?) -> Void
    let copyImage: @MainActor (CapturedImage) -> Void
    let sendText: @MainActor (String, Conversation) -> Void
    let copyText: @MainActor (String) -> Void
    let saveSettings: @MainActor (ScreenshotSettings) -> Void
    let dismissed: @MainActor () -> Void
}

/// One capture across every display: a frozen panel per display, one selection at a time, and
/// the toolbar state they share.
@MainActor
final class CaptureOverlayController {
    let model: CaptureToolbarModel
    private let actions: CaptureActions
    private var panels: [CapturePanel] = []
    /// The canvas whose selection the toolbar acts on.
    private weak var active: CaptureCanvasView?
    /// The app that was in front, which gets the focus back when the overlay closes.
    private var previousApp: NSRunningApplication?
    private var recognitionTask: Task<Void, Never>?
    private var estimateTask: Task<Void, Never>?
    /// A quality being dragged, saved once the slider rests.
    private var settingsTask: Task<Void, Never>?

    init(
        captures: [DisplayCapture], settings: ScreenshotSettings, otherDevices: [Device],
        defaultConversation: Conversation, actions: CaptureActions
    ) {
        model = CaptureToolbarModel(settings: settings, otherDevices: otherDevices,
                                    defaultConversation: defaultConversation)
        self.actions = actions
        panels = captures.map { CapturePanel(capture: $0, controller: self) }
    }

    func show() {
        let frontmost = NSWorkspace.shared.frontmostApplication
        previousApp = frontmost == .current ? nil : frontmost
        NSApp.activate()
        let mouse = NSEvent.mouseLocation
        for panel in panels {
            panel.orderFrontRegardless()
        }
        let underPointer = panels.first { $0.frame.contains(mouse) }
        underPointer?.canvas.updateHover(atScreenPoint: mouse)
        (underPointer ?? panels.first)?.makeKey()
    }

    /// Dropping the panels also ends the cycle from each toolbar back to this controller.
    func close() {
        guard !panels.isEmpty else { return }
        recognitionTask?.cancel()
        estimateTask?.cancel()
        if settingsTask != nil {
            settingsTask?.cancel()
            actions.saveSettings(model.settings)
        }
        for panel in panels {
            panel.orderOut(nil)
            panel.contentView = nil
        }
        panels.removeAll()
        if let previousApp, !previousApp.isTerminated {
            previousApp.activate(from: .current, options: [])
        }
        actions.dismissed()
    }

    /// Escape closes an open popover first, then the overlay.
    func escape() {
        if model.popover != nil {
            model.popover = nil
            active?.modelChanged()
        } else {
            close()
        }
    }

    /// A press on `canvas` makes its display the one the toolbar acts on.
    func activate(_ canvas: CaptureCanvasView) {
        canvas.window?.makeKey()
        guard active !== canvas else { return }
        for panel in panels where panel.canvas !== canvas {
            panel.canvas.clearSelection()
        }
        active = canvas
    }

    func closePopover() {
        model.popover = nil
    }

    /// What was worked out for the selection before no longer holds.
    func selectionChanged() {
        recognitionTask?.cancel()
        model.recognition = .idle
        estimateSize()
    }

    func toggle(_ popover: CaptureToolbarModel.Popover) {
        model.popover = model.popover == popover ? nil : popover
        if model.popover == .text, case .idle = model.recognition {
            recognize()
        }
        active?.modelChanged()
    }

    /// Applies a change at once and saves it.
    func changeSettings(_ edit: (inout ScreenshotSettings) throws -> Void) {
        guard apply(edit) else { return }
        settingsTask?.cancel()
        settingsTask = nil
        active?.modelChanged()
        estimateSize()
        actions.saveSettings(model.settings)
    }

    /// Shows a change at once; its size is worked out and it is saved once changes rest, so a
    /// dragged slider does not encode the capture at every step.
    func adjustSettings(_ edit: (inout ScreenshotSettings) throws -> Void) {
        guard apply(edit) else { return }
        estimateTask?.cancel()
        model.estimate = .pending
        active?.modelChanged()
        settingsTask?.cancel()
        settingsTask = Task {
            do {
                try await Task.sleep(for: .milliseconds(350))
            } catch {
                return
            }
            settingsTask = nil
            estimateSize()
            actions.saveSettings(model.settings)
        }
    }

    /// A change the core refuses leaves the settings as they were, and the quality popover says why.
    private func apply(_ edit: (inout ScreenshotSettings) throws -> Void) -> Bool {
        var next = model.settings
        do {
            try edit(&next)
        } catch {
            estimateTask?.cancel()
            model.estimate = .failed(userMessage(for: error))
            return false
        }
        model.settings = next
        return true
    }

    func sendImage(to conversation: Conversation) {
        guard let captured = activeCapture() else { return }
        let recognized = model.recognized
        close()
        actions.sendImage(captured, conversation, recognized)
    }

    func copyImage() {
        guard let captured = activeCapture() else { return }
        close()
        actions.copyImage(captured)
    }

    func sendText(_ text: String) {
        let conversation = model.defaultConversation
        close()
        actions.sendText(text, conversation)
    }

    func copyText(_ text: String) {
        actions.copyText(text)
    }

    private func activeCapture() -> CapturedImage? {
        guard let canvas = active, let image = canvas.selectedImage() else { return nil }
        return CapturedImage(image: image, backingScale: canvas.capture.backingScale, settings: model.settings)
    }

    private func recognize() {
        guard let image = active?.selectedImage() else { return }
        recognitionTask?.cancel()
        model.recognition = .running
        recognitionTask = Task {
            let recognition: CaptureToolbarModel.Recognition
            do {
                let result = try await VisionRecognizer.recognize(.image(image))
                recognition = result.map { .done($0) } ?? .failed("No text was found in this selection.")
            } catch {
                recognition = .failed(userMessage(for: error))
            }
            guard !Task.isCancelled else { return }
            model.recognition = recognition
            active?.modelChanged()
        }
    }

    private func estimateSize() {
        estimateTask?.cancel()
        model.estimate = .pending
        guard let captured = activeCapture() else { return }
        estimateTask = Task {
            let estimate: CaptureToolbarModel.Estimate
            do {
                let encoded = try await ScreenshotEncoder.encode(
                    captured.image, backingScale: captured.backingScale, settings: captured.settings
                )
                estimate = .bytes(encoded.data.count)
            } catch {
                estimate = .failed(userMessage(for: error))
            }
            guard !Task.isCancelled else { return }
            model.estimate = estimate
        }
    }
}

@MainActor
final class CapturePanel: NSPanel {
    /// Above the menu bar and the Dock, and below the menus, pickers and tooltips the toolbar
    /// opens, which `.screenSaver` would hide.
    private static let overlayLevel = NSWindow.Level(rawValue: NSWindow.Level.popUpMenu.rawValue - 1)

    let canvas: CaptureCanvasView

    init(capture: DisplayCapture, controller: CaptureOverlayController) {
        canvas = CaptureCanvasView(capture: capture, controller: controller)
        super.init(contentRect: capture.screenFrame, styleMask: [.borderless], backing: .buffered, defer: false)
        isOpaque = true
        backgroundColor = .black
        hasShadow = false
        hidesOnDeactivate = false
        isExcludedFromWindowsMenu = true
        level = Self.overlayLevel
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary]
        acceptsMouseMovedEvents = true
        contentView = canvas
    }

    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { true }
}
