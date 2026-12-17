import SelfEchoCore

/// The text a device read from an image, trimmed, each `nil` when there is none.
public struct RecognizedText: Equatable, Sendable {
    public let text: String?
    public let markdown: String?

    public init(text: String?, markdown: String?) {
        self.text = Self.trimmed(text)
        self.markdown = Self.trimmed(markdown)
    }

    public var isEmpty: Bool {
        text == nil && markdown == nil
    }

    /// What a card shows in a line or two: the plain text, else the Markdown.
    public var summary: String? {
        text ?? markdown
    }

    /// The Markdown when it is wanted and there is some, else whichever there is.
    public func shown(preferringMarkdown: Bool) -> String? {
        preferringMarkdown ? markdown ?? text : text ?? markdown
    }

    private static func trimmed(_ value: String?) -> String? {
        guard let value = value?.trimmingCharacters(in: .whitespacesAndNewlines), !value.isEmpty else { return nil }
        return value
    }
}

extension ImageInfo {
    public var recognized: RecognizedText {
        RecognizedText(text: text, markdown: markdown)
    }
}
