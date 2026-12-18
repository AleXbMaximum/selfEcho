import AppKit
import SelfEchoCore
import SelfEchoKit

/// Takes screenshots and sends or copies them, keeps the screenshot settings, and finds the text
/// in images: one image at a time, whether a person asked or the settings did.
@MainActor
final class ScreenshotCoordinator {
    private let model: AppModel
    private let preferences: DevicePreferences
    private let showMain: @MainActor () -> Void
    private var overlay: CaptureOverlayController?
    private var isCapturing = false
    /// Holds the last copied screenshot's TIFF provider while it may be asked for its data.
    private var copied: TIFFProvider?

    init(model: AppModel, preferences: DevicePreferences, showMain: @escaping @MainActor () -> Void) {
        self.model = model
        self.preferences = preferences
        self.showMain = showMain
    }

    func restoreSettings() {
        do {
            if let saved = try preferences.load(.screenshots) { model.screenshotSettings = saved }
        } catch {
            model.screenshotSettingsError =
                "The saved screenshot settings could not be read, so the defaults are used. \(error.localizedDescription)"
        }
    }

    func updateSettings(_ edit: (inout ScreenshotSettings) throws -> Void) {
        var next = model.screenshotSettings
        do {
            try edit(&next)
        } catch {
            model.screenshotSettingsError = userMessage(for: error)
            return
        }
        guard next != model.screenshotSettings else { return }
        model.screenshotSettings = next
        do {
            try preferences.save(next, as: .screenshots)
            model.screenshotSettingsError = nil
        } catch {
            model.screenshotSettingsError = "Could not save the screenshot settings. \(error.localizedDescription)"
        }
    }

    func capture() {
        guard !isCapturing, overlay == nil else { return }
        guard let store = model.store else {
            showMain()
            return
        }
        isCapturing = true
        let settings = model.screenshotSettings
        let otherDevices = store.devices.filter { !$0.isThis }
        let defaultConversation = store.timeline.conversation
        Task {
            defer { isCapturing = false }
            do {
                let captures = try await ScreenCaptureSession.captureAllDisplays()
                let overlay = CaptureOverlayController(
                    captures: captures, settings: settings, otherDevices: otherDevices,
                    defaultConversation: defaultConversation, actions: captureActions
                )
                self.overlay = overlay
                overlay.show()
            } catch {
                store.report(userMessage(for: error))
                showMain()
                if error as? ScreenCaptureError == .permissionDenied {
                    ScreenCaptureSession.openScreenRecordingSettings()
                }
            }
        }
    }

    private var captureActions: CaptureActions {
        CaptureActions(
            sendImage: { [weak self] captured, conversation, recognized in
                self?.send(captured, to: conversation, recognized: recognized)
            },
            copyImage: { [weak self] captured in self?.copy(captured) },
            sendText: { [weak self] text, conversation in self?.sendText(text, to: conversation) },
            copyText: { text in
                NSPasteboard.general.clearContents()
                NSPasteboard.general.setString(text, forType: .string)
            },
            saveSettings: { [weak self] settings in self?.updateSettings { $0 = settings } },
            dismissed: { [weak self] in self?.overlay = nil }
        )
    }

    private func send(_ captured: CapturedImage, to conversation: Conversation, recognized: OcrDocument?) {
        guard let store = model.store else { return }
        Task {
            do {
                let encoded = try await ScreenshotEncoder.encode(
                    captured.image, backingScale: captured.backingScale, settings: captured.settings
                )
                let name = ScreenshotEncoder.filename(extension: encoded.fileExtension)
                let sent = try await store.sendData(named: name, encoded.data, to: conversation)
                if let recognized {
                    try await Self.keep(recognized, for: sent.id, in: store)
                } else if captured.settings.autoOcrScreenshots {
                    recognizeInBackground(sent.id, from: .image(captured.image))
                }
            } catch {
                store.report(userMessage(for: error))
            }
        }
    }

    func sendText(_ text: String, to conversation: Conversation) {
        guard let store = model.store else { return }
        do {
            try store.sendText(text, to: conversation)
        } catch {
            store.report(userMessage(for: error))
        }
    }

    /// The encoded screenshot goes on the clipboard at once; the TIFF that apps without PNG or
    /// JPEG support read is made only if one asks for it.
    private func copy(_ captured: CapturedImage) {
        guard let store = model.store else { return }
        Task {
            do {
                let encoded = try await ScreenshotEncoder.encode(
                    captured.image, backingScale: captured.backingScale, settings: captured.settings
                )
                let type: NSPasteboard.PasteboardType = captured.settings.isLossless ? .png : NSPasteboard.PasteboardType("public.jpeg")
                let provider = TIFFProvider(encoded: encoded.data) { reason in store.report(reason) }
                let item = NSPasteboardItem()
                guard item.setData(encoded.data, forType: type), item.setDataProvider(provider, forTypes: [.tiff]) else {
                    throw CocoaError(.featureUnsupported, userInfo: [
                        NSLocalizedDescriptionKey: "macOS did not take the screenshot for the clipboard.",
                    ])
                }
                let pasteboard = NSPasteboard.general
                pasteboard.clearContents()
                guard pasteboard.writeObjects([item]) else {
                    throw CocoaError(.featureUnsupported, userInfo: [
                        NSLocalizedDescriptionKey: "macOS did not put the screenshot on the clipboard.",
                    ])
                }
                copied = provider
            } catch {
                store.report(userMessage(for: error))
            }
        }
    }

    private var queuedImages: [String] = []
    private var readingImages = false

    private func automaticOCR(pasted: Bool) -> Bool {
        let settings = model.screenshotSettings
        return pasted ? settings.autoOcrPastedImages : settings.autoOcrReceivedImages
    }

    /// Decode one full-size original at a time, even for a large batch of photos.
    func queueImage(_ id: String, pasted: Bool) {
        guard automaticOCR(pasted: pasted), let store = model.store,
              store.recognizing.insert(id).inserted else { return }
        store.recognitionErrors[id] = nil
        queuedImages.append(id)
        guard !readingImages else { return }
        readingImages = true
        Task(priority: .utility) {
            defer { readingImages = false }
            while !queuedImages.isEmpty {
                let next = queuedImages.removeFirst()
                defer { store.recognizing.remove(next) }
                do {
                    guard let path = try await self.unreadPath(next, in: store),
                          let result = try await VisionRecognizer.recognize(.file(URL(filePath: path))),
                          try await self.unreadPath(next, in: store) == path else { continue }
                    try await Self.keep(result, for: next, in: store)
                } catch SelfEchoError.NotFound {
                    continue
                } catch {
                    store.recognitionErrors[next] = userMessage(for: error)
                }
            }
        }
    }

    /// Another device may have supplied the text while this Mac was recognizing it.
    private func unreadPath(_ id: String, in store: SelfEchoStore) async throws -> String? {
        let message = try await store.message(id)
        guard automaticOCR(pasted: message.isMine),
              case .file(let file) = message.content, file.image?.recognized.isEmpty == true,
              case .yes(let path) = file.here else { return nil }
        return path
    }

    /// Finds the text in an image message a person chose.
    func recognize(_ message: Message) {
        guard let store = model.store, case .file(let file) = message.content, file.image != nil else { return }
        guard store.recognizing.insert(message.id).inserted else { return }
        store.recognitionErrors[message.id] = nil
        Task {
            defer { store.recognizing.remove(message.id) }
            do {
                let current = try await store.message(message.id)
                guard case .file(let local) = current.content, case .yes(let path) = local.here else {
                    store.recognitionErrors[message.id] = "Get \(file.name) on this Mac before recognizing text."
                    return
                }
                guard let result = try await VisionRecognizer.recognize(.file(URL(filePath: path))) else {
                    store.recognitionErrors[message.id] = "No text was found in \(file.name)."
                    return
                }
                try await Self.keep(result, for: message.id, in: store)
            } catch {
                store.recognitionErrors[message.id] = userMessage(for: error)
            }
        }
    }

    /// Finds the text in an image just sent, as the screenshot settings ask. An image without
    /// text is not worth a word.
    func recognizeInBackground(_ messageID: String, from source: OCRSource) {
        guard let store = model.store, store.recognizing.insert(messageID).inserted else { return }
        Task(priority: .utility) {
            defer { store.recognizing.remove(messageID) }
            do {
                guard let result = try await VisionRecognizer.recognize(source) else { return }
                try await Self.keep(result, for: messageID, in: store)
            } catch {
                store.report("Could not find the text in an image you sent. \(userMessage(for: error))")
            }
        }
    }

    /// A message recalled meanwhile has nowhere to keep its text.
    private static func keep(_ result: OcrDocument, for messageID: String, in store: SelfEchoStore) async throws {
        do {
            try await store.setImageOcr(messageID, text: result.text, markdown: result.markdown)
        } catch SelfEchoError.NotFound {
            return
        }
    }
}

/// Converts a copied screenshot to TIFF when an app pastes it as TIFF.
private final class TIFFProvider: NSObject, NSPasteboardItemDataProvider, Sendable {
    private let encoded: Data
    private let report: @MainActor @Sendable (String) -> Void

    init(encoded: Data, report: @escaping @MainActor @Sendable (String) -> Void) {
        self.encoded = encoded
        self.report = report
    }

    func pasteboard(_ pasteboard: NSPasteboard?, item: NSPasteboardItem, provideDataForType type: NSPasteboard.PasteboardType) {
        guard type == .tiff else { return }
        guard let tiff = NSBitmapImageRep(data: encoded)?.tiffRepresentation, item.setData(tiff, forType: .tiff) else {
            let report = report
            Task { @MainActor in report("The copied screenshot could not be pasted as a TIFF image.") }
            return
        }
    }
}
