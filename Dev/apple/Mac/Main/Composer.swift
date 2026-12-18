import AppKit
import SelfEchoKit
import SelfEchoCore
import SwiftUI

struct Composer: View {
    let store: SelfEchoStore
    let navigation: MainNavigation
    let actions: MacActions
    let conversation: Conversation
    private var text: String {
        get { navigation.drafts[conversation] }
        nonmutating set { navigation.drafts[conversation] = newValue }
    }
    @State private var height: CGFloat = ComposerField.lineHeight
    @State private var error: String?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.accessibilityShowBorders) private var showBorders

    var body: some View {
        let canSend = !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        let inputShape = RoundedRectangle(cornerRadius: SelfEchoMetrics.composerRadius, style: .continuous)

        VStack(alignment: .leading, spacing: 8) {
            if let error {
                ErrorLine(text: error, placement: .floating) { self.error = nil }
            }
            HStack(alignment: .bottom, spacing: 10) {
                Button("Send files", systemImage: "paperclip") {
                    actions.attach { error = $0 }
                }
                .buttonStyle(.glass)
                .frame(height: 40)
                .help("Send files")

                ComposerField(
                    text: Binding(get: { text }, set: { text = $0 }), height: $height, placeholder: prompt, focusToken: navigation.composerFocus,
                    onSend: send, onPaste: paste
                )
                .frame(height: height)
                .padding(.horizontal, 12)
                .padding(.vertical, 9)
                .glassEffect(.regular, in: inputShape)
                .overlay {
                    if showBorders {
                        inputShape.strokeBorder(.secondary, lineWidth: 1)
                            .allowsHitTesting(false)
                    }
                }
                .accessibilityLabel(prompt)

                if canSend {
                    Button("Send", systemImage: "arrow.up", action: send)
                        .fontWeight(.bold)
                        .buttonStyle(.glassProminent)
                        .frame(height: 40)
                        .glassEffectTransition(.materialize)
                        .help("Send (Return)")
                }
            }
            .labelStyle(.iconOnly)
            .buttonBorderShape(.circle)
            .controlSize(.extraLarge)
            .animation(reduceMotion ? nil : .snappy(duration: 0.2), value: canSend)
            .padding(.horizontal, 16)
        }
        .onChange(of: navigation.attachRequest) {
            actions.attach { error = $0 }
        }
    }

    /// "Message everyone", "Message Lab PC".
    private var prompt: String {
        Format.messagePrompt(to: store.device(of: conversation)?.name)
    }

    private func send() {
        let message = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !message.isEmpty else { return }
        do {
            try store.sendText(message, to: conversation)
            text = ""
            error = nil
        } catch {
            self.error = userMessage(for: error)
        }
    }

    private func paste(_ contents: PasteboardContents) {
        let what: String
        switch contents {
        case .files(let urls): what = urls.count == 1 ? urls[0].lastPathComponent : "\(urls.count) files"
        case .image: what = "the pasted image"
        case .text, .nothing: return
        }
        guard actions.confirmSend(what, to: conversation) else { return }
        Task {
            do {
                try await actions.sendPasteboard(contents, to: conversation)
                error = nil
            } catch {
                self.error = userMessage(for: error)
            }
        }
    }
}

/// An AppKit text view, because Return has to leave an input method's composition alone and
/// a paste of files or an image needs a separate send confirmation.
struct ComposerField: NSViewRepresentable {
    static let lineHeight: CGFloat = 22
    static let maxHeight: CGFloat = 140

    @Binding var text: String
    @Binding var height: CGFloat
    let placeholder: String
    let focusToken: Int
    let onSend: () -> Void
    let onPaste: (PasteboardContents) -> Void

    func makeCoordinator() -> Coordinator {
        Coordinator(self)
    }

    func makeNSView(context: Context) -> NSScrollView {
        let textView = ComposerTextView()
        textView.delegate = context.coordinator
        textView.onWidthChange = { [weak coordinator = context.coordinator] view in
            coordinator?.measure(view)
        }
        textView.onPaste = { context.coordinator.parent.onPaste($0) }
        textView.isRichText = false
        textView.allowsUndo = true
        textView.drawsBackground = false
        textView.font = .systemFont(ofSize: NSFont.systemFontSize)
        textView.textContainerInset = NSSize(width: 0, height: 3)
        textView.isVerticallyResizable = true
        textView.isHorizontallyResizable = false
        textView.autoresizingMask = .width
        textView.textContainer?.widthTracksTextView = true
        textView.isAutomaticQuoteSubstitutionEnabled = false
        textView.isAutomaticDashSubstitutionEnabled = false
        textView.placeholder = placeholder

        let scroll = NSScrollView()
        scroll.drawsBackground = false
        scroll.hasVerticalScroller = true
        scroll.autohidesScrollers = true
        scroll.borderType = .noBorder
        scroll.documentView = textView
        DispatchQueue.main.async { textView.window?.makeFirstResponder(textView) }
        return scroll
    }

    func updateNSView(_ scroll: NSScrollView, context: Context) {
        context.coordinator.parent = self
        guard let textView = scroll.documentView as? ComposerTextView else { return }
        textView.placeholder = placeholder
        if textView.string != text, !textView.hasMarkedText() {
            textView.string = text
            context.coordinator.measure(textView)
        }
        if context.coordinator.focusToken != focusToken {
            context.coordinator.focusToken = focusToken
            textView.window?.makeFirstResponder(textView)
        }
    }

    @MainActor
    final class Coordinator: NSObject, NSTextViewDelegate {
        var parent: ComposerField
        var focusToken: Int

        init(_ parent: ComposerField) {
            self.parent = parent
            focusToken = parent.focusToken
        }

        func textDidChange(_ notification: Notification) {
            guard let textView = notification.object as? NSTextView else { return }
            parent.text = textView.string
            measure(textView)
        }

        func textView(_ textView: NSTextView, doCommandBy selector: Selector) -> Bool {
            guard selector == #selector(NSResponder.insertNewline(_:))
                || selector == #selector(NSResponder.insertNewlineIgnoringFieldEditor(_:)) else { return false }
            let flags = NSApp.currentEvent?.modifierFlags ?? []
            switch ComposerKeys.returnKey(
                shift: flags.contains(.shift), option: flags.contains(.option), composing: textView.hasMarkedText()
            ) {
            case .send:
                parent.onSend()
                return true
            case .newLine:
                textView.insertNewlineIgnoringFieldEditor(nil)
                return true
            case .leaveToInputMethod:
                return false
            }
        }

        func measure(_ textView: NSTextView) {
            guard let container = textView.textContainer, let layout = textView.layoutManager else { return }
            layout.ensureLayout(for: container)
            let used = layout.usedRect(for: container).height + textView.textContainerInset.height * 2
            // AppKit can round the text origin up by a pixel on Retina displays.
            let height = min(ComposerField.maxHeight, max(ComposerField.lineHeight, ceil(used + 0.5)))
            if parent.height != height { parent.height = height }
        }
    }
}

final class ComposerTextView: NSTextView {
    var onWidthChange: ((ComposerTextView) -> Void)?
    var onPaste: ((PasteboardContents) -> Void)?
    var placeholder = "" {
        didSet {
            guard placeholder != oldValue else { return }
            setAccessibilityPlaceholderValue(placeholder)
            needsDisplay = true
        }
    }

    // Showing Send can rewrap a paste after textDidChange has already measured it.
    override func setFrameSize(_ newSize: NSSize) {
        let oldWidth = frame.width
        super.setFrameSize(newSize)
        guard frame.width != oldWidth, !string.isEmpty else { return }
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            onWidthChange?(self)
        }
    }

    // AppKit validates Paste against these types before dispatching Command-V to a plain text view.
    override var readablePasteboardTypes: [NSPasteboard.PasteboardType] {
        super.readablePasteboardTypes + [.png, .tiff]
    }

    override func paste(_ sender: Any?) {
        switch Pasteboard.read(.general) {
        case .files(let urls): onPaste?(.files(urls))
        case .image(let data): onPaste?(.image(data))
        case .text, .nothing: super.paste(sender)
        }
    }

    /// Files dropped here go to the window, which sends them, instead of becoming their paths.
    override var acceptableDragTypes: [NSPasteboard.PasteboardType] {
        super.acceptableDragTypes.filter { $0 != .fileURL && $0 != NSPasteboard.PasteboardType("NSFilenamesPboardType") }
    }

    override func draw(_ dirtyRect: NSRect) {
        super.draw(dirtyRect)
        guard string.isEmpty, !hasMarkedText() else { return }
        let padding = textContainer?.lineFragmentPadding ?? 0
        let origin = NSPoint(x: textContainerOrigin.x + padding, y: textContainerOrigin.y)
        NSAttributedString(string: placeholder, attributes: [
            .font: font ?? .systemFont(ofSize: NSFont.systemFontSize),
            .foregroundColor: NSColor.placeholderTextColor,
        ]).draw(at: origin)
    }

    override func didChangeText() {
        super.didChangeText()
        needsDisplay = true
    }
}
