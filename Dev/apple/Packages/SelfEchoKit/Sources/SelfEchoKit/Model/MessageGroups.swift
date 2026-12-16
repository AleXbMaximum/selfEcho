import Foundation
import SelfEchoCore

/// Messages in a row from one sender to the same recipients, shown under one name and time.
public struct MessageGroup: Identifiable, Equatable, Sendable {
    public var id: String { messages[0].id }
    public let from: String
    public let fromName: String
    public let isMine: Bool
    /// The one device the messages were written for, or `nil` for everyone.
    public let to: Recipient?
    public internal(set) var messages: [Message]

    public var atMs: Int64 { messages[0].atMs }
}

/// One calendar day of groups.
public struct DaySection: Identifiable, Equatable, Sendable {
    public var id: String { groups[0].id }
    public let dayMs: Int64
    public internal(set) var groups: [MessageGroup]
}

public enum MessageGrouping {
    /// A pause this long starts a new group even from the same sender.
    public static let pause: Int64 = 10 * 60 * 1000

    /// Splits messages, oldest first, by day, then by sender, recipient and pause.
    public static func sections(_ messages: [Message], calendar: Calendar = .current) -> [DaySection] {
        var sections: [DaySection] = []
        for message in messages {
            let date = Format.date(message.atMs)
            if let lastSection = sections.last,
               calendar.isDate(Format.date(lastSection.dayMs), inSameDayAs: date) {
                let lastGroup = lastSection.groups[lastSection.groups.count - 1]
                let previous = lastGroup.messages[lastGroup.messages.count - 1]
                if lastGroup.from == message.from, lastGroup.to?.id == message.to?.id,
                   message.atMs - previous.atMs < pause {
                    sections[sections.count - 1].groups[lastSection.groups.count - 1].messages.append(message)
                } else {
                    sections[sections.count - 1].groups.append(group(starting: message))
                }
            } else {
                sections.append(DaySection(dayMs: message.atMs, groups: [group(starting: message)]))
            }
        }
        return sections
    }

    private static func group(starting message: Message) -> MessageGroup {
        MessageGroup(
            from: message.from, fromName: message.fromName, isMine: message.isMine, to: message.to, messages: [message]
        )
    }
}
