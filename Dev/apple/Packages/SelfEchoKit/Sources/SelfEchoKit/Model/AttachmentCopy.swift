import Foundation
import SelfEchoCore

/// A single picture pastes as pixels. Copy file always preserves the original file format.
public enum AttachmentCopy: Equatable, Sendable {
    case image(String)
    case files([String])

    public var title: String {
        switch self {
        case .image: "Copy image"
        case .files(let ids): ids.count == 1 ? "Copy file" : "Copy \(ids.count) files"
        }
    }

    public static func preferred(for messages: [Message]) -> AttachmentCopy? {
        guard !messages.isEmpty, messages.allSatisfy({ message in
            if case .file(let file) = message.content, case .yes = file.here { return true }
            return false
        }) else { return nil }
        if messages.count == 1, case .file(let file) = messages[0].content, file.kind == .image {
            return .image(messages[0].id)
        }
        return .files(messages.map(\.id))
    }
}

#if os(macOS)
import AppKit
import ImageIO

extension AttachmentCopy {
    /// A search result or an open menu can outlive the original. Ask the core again before
    /// touching the pasteboard, including for every item of a selection.
    @MainActor
    public func write(to board: NSPasteboard, reading message: (String) async throws -> Message) async throws {
        let change = board.changeCount
        let objects: [any NSPasteboardWriting]
        switch self {
        case .files(let ids):
            guard !ids.isEmpty else { throw CopyError("Choose a file to copy.") }
            var urls: [NSURL] = []
            for id in ids {
                let url = try Self.localURL(try await message(id))
                urls.append(url as NSURL)
            }
            objects = urls
        case .image(let id):
            let current = try await message(id)
            guard case .file(let file) = current.content, file.kind == .image else {
                throw CopyError("That message is not an image.")
            }
            let url = try Self.localURL(current)
            let (png, tiff) = try await Self.imageData(url)
            let item = NSPasteboardItem()
            guard item.setData(png, forType: .png), item.setData(tiff, forType: .tiff) else {
                throw CopyError("Could not prepare the image for the clipboard.")
            }
            objects = [item]
        }
        guard change == board.changeCount else {
            throw CopyError("The clipboard changed while copying. Try again.")
        }
        board.clearContents()
        guard board.writeObjects(objects) else {
            throw CopyError("macOS could not put the selection on the clipboard.")
        }
    }

    private static func localURL(_ message: Message) throws -> URL {
        guard case .file(let file) = message.content, case .yes(let path) = file.here else {
            throw CopyError("Get the file on this Mac before copying it.")
        }
        return URL(filePath: path)
    }

    @concurrent
    private static func imageData(_ url: URL) async throws -> (Data, Data) {
        guard let source = CGImageSourceCreateWithURL(url as CFURL, nil),
              let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
              let width = properties[kCGImagePropertyPixelWidth] as? Int, width > 0,
              let height = properties[kCGImagePropertyPixelHeight] as? Int, height > 0 else {
            throw ImagePreviewError.unreadable(url.lastPathComponent)
        }
        // Check the actual file header before allocating full-size pixels in two formats.
        guard width <= 64 * 1024 * 1024 / height else {
            throw CopyError("This image is too large for the clipboard. Choose Copy file instead.")
        }
        guard let image = ImagePreviewMaker.thumbnail(of: source, side: max(width, height)),
              CGImageSourceGetStatusAtIndex(source, 0) == .statusComplete else {
            throw ImagePreviewError.unreadable(url.lastPathComponent)
        }
        let bitmap = NSBitmapImageRep(cgImage: image)
        guard let png = bitmap.representation(using: .png, properties: [:]),
              let tiff = bitmap.tiffRepresentation else {
            throw CopyError("Could not prepare the image for the clipboard. Choose Copy file instead.")
        }
        return (png, tiff)
    }

    private struct CopyError: LocalizedError {
        let message: String
        init(_ message: String) { self.message = message }
        var errorDescription: String? { message }
    }
}
#endif
