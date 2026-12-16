import Foundation
import SelfEchoCore
@testable import SelfEchoKit
import Testing

struct GroupingTests {
    struct Case {
        let name: String
        let messages: [Message]
        /// Each day's groups, by their messages' ids.
        let days: [[[String]]]
    }

    static let minute: Int64 = 1
    static let day: Int64 = 24 * 60

    static let cases: [Case] = [
        Case(name: "nothing", messages: [], days: []),
        Case(
            name: "one sender in a row is one group",
            messages: [message("a", at: 0), message("b", at: 1), message("c", at: 2)],
            days: [[["a", "b", "c"]]]
        ),
        Case(
            name: "another sender starts a group, and so does the first again",
            messages: [message("a", at: 0), message("b", at: 1, from: "mac"), message("c", at: 2)],
            days: [[["a"], ["b"], ["c"]]]
        ),
        Case(
            name: "a long pause starts a group",
            messages: [message("a", at: 0), message("b", at: 11)],
            days: [[["a"], ["b"]]]
        ),
        Case(
            name: "a direct message starts a group, and so does one to everyone after it",
            messages: [
                message("a", at: 0), message("b", at: 1, to: "mac"), message("c", at: 2, to: "mac"),
                message("d", at: 3),
            ],
            days: [[["a"], ["b", "c"], ["d"]]]
        ),
        Case(
            name: "direct messages to two devices are two groups",
            messages: [message("a", at: 0, from: "mac", to: "pc"), message("b", at: 1, from: "mac", to: "phone")],
            days: [[["a"], ["b"]]]
        ),
        Case(
            name: "a new day starts a section",
            messages: [message("a", at: 0), message("b", at: day + 1)],
            days: [[["a"]], [["b"]]]
        ),
    ]

    @Test func groupsBySenderAndDay() {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(identifier: "UTC")!
        for testCase in Self.cases {
            let sections = MessageGrouping.sections(testCase.messages, calendar: calendar)
            let days = sections.map { $0.groups.map { $0.messages.map(\.id) } }
            #expect(days == testCase.days, "\(testCase.name)")
        }
    }
}

struct ComposerKeysTests {
    @Test func returnKey() {
        let cases: [(shift: Bool, option: Bool, composing: Bool, action: ReturnKeyAction)] = [
            (false, false, false, .send),
            (true, false, false, .newLine),
            (false, true, false, .newLine),
            (true, true, false, .newLine),
            (false, false, true, .leaveToInputMethod),
            (true, false, true, .leaveToInputMethod),
        ]
        for item in cases {
            let action = ComposerKeys.returnKey(shift: item.shift, option: item.option, composing: item.composing)
            #expect(action == item.action, "shift \(item.shift), option \(item.option), composing \(item.composing)")
        }
    }
}
