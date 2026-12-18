import Foundation
import SelfEchoCore

/// The editor can disappear during search. Its unsent text stays in memory with navigation.
public struct ConversationDrafts: Sendable {
    private var drafts: [Conversation: String] = [:]

    public init() {}

    public subscript(conversation: Conversation) -> String {
        get { drafts[conversation] ?? "" }
        set { drafts[conversation] = newValue.isEmpty ? nil : newValue }
    }
}
