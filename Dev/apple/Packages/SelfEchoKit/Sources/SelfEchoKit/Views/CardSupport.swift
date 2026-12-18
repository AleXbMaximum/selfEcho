import CoreTransferable
import SelfEchoCore
import SwiftUI
import UniformTypeIdentifiers

#if os(macOS)
import AppKit
public typealias PlatformImage = NSImage
#else
import UIKit
public typealias PlatformImage = UIImage
#endif

/// What a card does that differs by platform: Finder on the Mac, a share sheet on iPhone.
public struct CardHandlers: Sendable {
    public var reveal: @MainActor @Sendable (String) -> Void
    /// Shows an image large, or plays a video.
    public var open: @MainActor @Sendable (Message) -> Void
    public var copy: @MainActor @Sendable (String) -> Void
    public var saveAs: @MainActor @Sendable (String) -> Void
    public var copyAttachment: @MainActor @Sendable (AttachmentCopy) -> Void
    /// Sends messages again, by id and oldest first, to a conversation, and tells how it went.
    public var forward: @MainActor @Sendable ([String], Conversation) -> Void
    /// Opens the text and Markdown inspector for an image message.
    public var inspectOcr: @MainActor @Sendable (Message) -> Void
    /// Runs offline OCR on a local image message and syncs the result.
    public var recognizeText: @MainActor @Sendable (Message) -> Void

    public init(
        reveal: @escaping @MainActor @Sendable (String) -> Void,
        open: @escaping @MainActor @Sendable (Message) -> Void,
        copy: @escaping @MainActor @Sendable (String) -> Void,
        saveAs: @escaping @MainActor @Sendable (String) -> Void,
        copyAttachment: @escaping @MainActor @Sendable (AttachmentCopy) -> Void,
        forward: @escaping @MainActor @Sendable ([String], Conversation) -> Void,
        inspectOcr: @escaping @MainActor @Sendable (Message) -> Void,
        recognizeText: @escaping @MainActor @Sendable (Message) -> Void
    ) {
        self.reveal = reveal
        self.open = open
        self.copy = copy
        self.saveAs = saveAs
        self.copyAttachment = copyAttachment
        self.forward = forward
        self.inspectOcr = inspectOcr
        self.recognizeText = recognizeText
    }

    public static let none = CardHandlers(
        reveal: { _ in }, open: { _ in }, copy: { _ in }, saveAs: { _ in }, copyAttachment: { _ in },
        forward: { _, _ in }, inspectOcr: { _ in },
        recognizeText: { _ in }
    )
}

/// How a list lets the user choose several messages at once. Lists without it take one at a time.
public struct MessageChoosing: Sendable {
    public var isChosen: @MainActor @Sendable (String) -> Bool
    /// Handles a click on a message; `true` when it changed the choice, so the message's own
    /// action, such as opening an image, does not run.
    public var click: @MainActor @Sendable (Message) -> Bool
    /// The ids a drag or Send to that starts on a message takes, oldest first.
    public var carried: @MainActor @Sendable (Message) -> [String]

    public init(
        isChosen: @escaping @MainActor @Sendable (String) -> Bool,
        click: @escaping @MainActor @Sendable (Message) -> Bool,
        carried: @escaping @MainActor @Sendable (Message) -> [String]
    ) {
        self.isChosen = isChosen
        self.click = click
        self.carried = carried
    }
}

extension EnvironmentValues {
    @Entry public var cardHandlers = CardHandlers.none
    @Entry public var messageChoosing: MessageChoosing?
}

extension UTType {
    /// Messages dragged inside selfEcho. Declared in the app's Info.plist.
    public static let selfEchoMessages = UTType(exportedAs: "com.xuanbomiao.selfecho.messages")
}

/// What a dragged message carries: the ids of the messages, oldest first.
public struct MessageTransfer: Codable, Transferable, Sendable {
    public let ids: [String]

    public init(ids: [String]) {
        self.ids = ids
    }

    public static var transferRepresentation: some TransferRepresentation {
        CodableRepresentation(contentType: .selfEchoMessages)
    }
}

/// Decoded previews, so scrolling does not decode the same bytes again.
@MainActor
public enum PreviewImages {
    private static let cache: NSCache<NSString, PlatformImage> = {
        let cache = NSCache<NSString, PlatformImage>()
        cache.totalCostLimit = 8 * 1024 * 1024
        return cache
    }()

    /// An image's preview or a video's poster.
    public static func image(for file: FileCard) -> PlatformImage? {
        guard let bytes = file.image?.preview ?? file.video?.poster else { return nil }
        let key = file.hash as NSString
        if let image = cache.object(forKey: key) { return image }
        guard let image = PlatformImage(data: bytes) else { return nil }
        cache.setObject(image, forKey: key, cost: bytes.count)
        return image
    }
}

/// The icon the system shows for a file of this name: Finder's on the Mac.
public struct FileTypeIcon: View {
    let file: FileCard
    let size: CGFloat

    public init(file: FileCard, size: CGFloat = 36) {
        self.file = file
        self.size = size
    }

    public var body: some View {
        #if os(macOS)
        let type = UTType(filenameExtension: (file.name as NSString).pathExtension) ?? .data
        Image(nsImage: NSWorkspace.shared.icon(for: type))
            .resizable()
            .frame(width: size, height: size)
            .accessibilityHidden(true)
        #else
        Image(systemName: symbol)
            .font(.title3)
            .foregroundStyle(.secondary)
            .frame(width: size, height: size)
            .background(.fill.tertiary, in: RoundedRectangle(cornerRadius: 10, style: .continuous))
            .accessibilityHidden(true)
        #endif
    }

    private var symbol: String {
        switch file.kind {
        case .image: "photo"
        case .video: "film"
        case .pdf: "doc.richtext"
        case .other: "doc"
        }
    }
}

public extension Image {
    init(platformImage: PlatformImage) {
        #if os(macOS)
        self.init(nsImage: platformImage)
        #else
        self.init(uiImage: platformImage)
        #endif
    }
}

/// The color that tells devices apart, by kind.
public func deviceColor(_ platform: Platform?) -> Color {
    switch platform {
    case .mac: .teal
    case .windows: .purple
    case .iphone: .pink
    case .other, nil: .secondary
    }
}

/// Runs a core action and keeps its error for the card to show beside itself.
@MainActor
public func attempt(_ error: Binding<String?>, _ action: () throws -> Void) {
    do {
        try action()
        error.wrappedValue = nil
    } catch let failure {
        error.wrappedValue = userMessage(for: failure)
    }
}
