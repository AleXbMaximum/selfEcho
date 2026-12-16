@testable import SelfEchoKit
import Testing

struct SelectionTests {
    static let shown = ["a", "b", "c", "d", "e"]

    enum Step {
        case click(String, MessageSelection.Click)
        /// The timeline now shows only these.
        case shows([String])
    }

    struct Case {
        let name: String
        let steps: [Step]
        let chosen: Set<String>
        /// Whether the selection took the last click, so it does not also open what was clicked.
        let lastTaken: Bool
    }

    static let cases: [Case] = [
        Case(name: "command-click adds each message", steps: [.click("a", .toggle), .click("c", .toggle)],
             chosen: ["a", "c"], lastTaken: true),
        Case(name: "command-click again takes it out", steps: [.click("a", .toggle), .click("a", .toggle)], chosen: [],
             lastTaken: true),
        Case(name: "shift-click takes the range down", steps: [.click("b", .toggle), .click("d", .extend)],
             chosen: ["b", "c", "d"], lastTaken: true),
        Case(name: "shift-click takes the range up", steps: [.click("d", .toggle), .click("b", .extend)],
             chosen: ["b", "c", "d"], lastTaken: true),
        Case(name: "shift-click with nothing chosen starts a range",
             steps: [.click("c", .extend), .click("e", .extend)], chosen: ["c", "d", "e"], lastTaken: true),
        Case(name: "a range keeps what was chosen before",
             steps: [.click("a", .toggle), .click("c", .toggle), .click("e", .extend)], chosen: ["a", "c", "d", "e"],
             lastTaken: true),
        Case(name: "a plain click lets go", steps: [.click("a", .toggle), .click("e", .toggle), .click("c", .plain)],
             chosen: [], lastTaken: true),
        Case(name: "a plain click with nothing chosen is the message's own", steps: [.click("c", .plain)],
             chosen: [], lastTaken: false),
        Case(name: "messages that leave the timeline leave the selection, and so does the anchor",
             steps: [.click("b", .toggle), .click("d", .toggle), .shows(["a", "b", "c"]), .click("c", .extend)],
             chosen: ["b", "c"], lastTaken: true),
    ]

    @Test func clicks() {
        for testCase in Self.cases {
            var selection = MessageSelection()
            var shown = Self.shown
            var taken: Bool?
            for step in testCase.steps {
                switch step {
                case .click(let id, let click):
                    taken = selection.click(id, click, shown: shown)
                case .shows(let ids):
                    shown = ids
                    selection.keep(only: ids)
                }
            }
            #expect(selection.ids == testCase.chosen, "\(testCase.name)")
            #expect(taken == testCase.lastTaken, "\(testCase.name)")
        }
    }

    @Test func modifiers() {
        let cases: [(command: Bool, shift: Bool, click: MessageSelection.Click)] = [
            (false, false, .plain), (true, false, .toggle), (false, true, .extend), (true, true, .extend),
        ]
        for item in cases {
            #expect(MessageSelection.Click(command: item.command, shift: item.shift) == item.click,
                    "command \(item.command), shift \(item.shift)")
        }
    }

    @Test func aDragTakesTheSelectionOnlyFromAChosenMessage() {
        var selection = MessageSelection()
        selection.click("d", .toggle, shown: Self.shown)
        selection.click("b", .toggle, shown: Self.shown)
        #expect(selection.carried(from: "d", shown: Self.shown) == ["b", "d"])
        #expect(selection.carried(from: "c", shown: Self.shown) == ["c"])
        #expect(MessageSelection().carried(from: "a", shown: Self.shown) == ["a"])
    }
}
