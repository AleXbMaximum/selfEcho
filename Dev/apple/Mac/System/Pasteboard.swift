import AppKit
import SelfEchoCore
import SelfEchoKit

/// What the clipboard or a paste holds, in the order selfEcho prefers it.
enum PasteboardContents {
    case files([URL])
    case image(Data)
    case text(String)
    case nothing
}

@MainActor
enum Pasteboard {
    static func read(_ pasteboard: NSPasteboard) -> PasteboardContents {
        let options: [NSPasteboard.ReadingOptionKey: Any] = [.urlReadingFileURLsOnly: true]
        if let urls = pasteboard.readObjects(forClasses: [NSURL.self], options: options) as? [URL], !urls.isEmpty {
            return .files(urls)
        }
        if let png = pasteboard.data(forType: .png) {
            return .image(png)
        }
        if let tiff = pasteboard.data(forType: .tiff), let png = NSBitmapImageRep(data: tiff)?.representation(using: .png, properties: [:]) {
            return .image(png)
        }
        if let text = pasteboard.string(forType: .string), !text.isEmpty {
            return .text(text)
        }
        return .nothing
    }

    static func imageName(at date: Date = Date()) -> String {
        "Pasted image \(date.formatted(.iso8601.year().month().day())) at \(date.formatted(.dateTime.hour(.twoDigits(amPM: .omitted)).minute(.twoDigits).second(.twoDigits)).replacingOccurrences(of: ":", with: ".")).png"
    }

    static func send(
        _ contents: PasteboardContents, with store: SelfEchoStore, to conversation: Conversation,
        onImage: (String) -> Void
    ) async throws {
        switch contents {
        case .files(let urls):
            try await store.sendFiles(urls, to: conversation) { sent in
                if case .file(let file) = sent.content, file.image != nil { onImage(sent.id) }
            }
        case .image(let data):
            let sent = try await store.sendData(named: imageName(), data, to: conversation)
            onImage(sent.id)
        case .text(let text):
            try store.sendText(text, to: conversation)
        case .nothing:
            store.report("The clipboard is empty.")
        }
    }
}
