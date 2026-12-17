import Foundation
import SelfEchoCore
@testable import SelfEchoKit
import Testing

/// A text from `from`; "mac" is this device. `to` makes it a direct message for that device.
func message(
    _ id: String, at minute: Int64, from: String = "pc", to: String? = nil, text: String = "hello", kept: Bool = false
) -> Message {
    Message(
        id: id, from: from, fromName: from.uppercased(), to: to.map { Recipient(id: $0, name: $0.uppercased()) },
        isMine: from == "mac", atMs: 1_765_000_000_000 + minute * 60_000, content: .text(text: text), kept: kept,
        waitingFor: []
    )
}

func imageMessage(_ id: String, at minute: Int64) -> Message {
    let file = FileCard(
        hash: "h-\(id)", name: "\(id).jpg", size: 1000, kind: .image,
        image: ImageInfo(width: 10, height: 10, preview: Data(), text: nil, markdown: nil), video: nil,
        here: .waiting, holders: [], canGet: false
    )
    return Message(
        id: id, from: "pc", fromName: "PC", to: nil, isMine: false, atMs: 1_765_000_000_000 + minute * 60_000,
        content: .file(file: file), kept: false, waitingFor: []
    )
}

/// One step of a scenario: opening a conversation, beginning a read, a page read after event
/// `asOf`, or an event with its number.
enum Step {
    case show(Conversation, Filter = .everything)
    case beginRead
    /// The page of the read begun `read` reads ago: 0 is the latest.
    case newest([Message], asOf: UInt64, hasOlder: Bool = false, read: Int = 0)
    case added([Message], UInt64)
    case changed([Message], UInt64)
    case expired([String], UInt64)
}

@MainActor
struct TimelineTests {
    struct Case {
        let name: String
        let steps: [Step]
        let ids: [String]
        let texts: [String]
    }

    static let cases: [Case] = [
        Case(
            name: "an event sent before the page was read does not undo the page",
            steps: [
                .beginRead,
                .newest([message("a", at: 1, text: "new")], asOf: 5),
                .changed([message("a", at: 1, text: "old")], 4),
            ],
            ids: ["a"], texts: ["new"]
        ),
        Case(
            name: "a change sent while the page was read wins over the page",
            steps: [
                .beginRead,
                .changed([message("a", at: 1, text: "newer")], 6),
                .newest([message("a", at: 1, text: "page")], asOf: 5),
            ],
            ids: ["a"], texts: ["newer"]
        ),
        Case(
            name: "a message expired while the page was read stays out",
            steps: [
                .beginRead,
                .expired(["a"], 6),
                .newest([message("a", at: 1), message("b", at: 2)], asOf: 5),
            ],
            ids: ["b"], texts: ["hello"]
        ),
        Case(
            name: "a message added while the page was read is kept after it",
            steps: [
                .beginRead,
                .added([message("c", at: 3)], 6),
                .newest([message("a", at: 1)], asOf: 5),
            ],
            ids: ["a", "c"], texts: ["hello", "hello"]
        ),
        Case(
            name: "the same message added twice appears once, in its newest state",
            steps: [
                .beginRead,
                .newest([], asOf: 0),
                .added([message("a", at: 1, text: "first")], 1),
                .added([message("a", at: 1, text: "second")], 2),
                .added([message("a", at: 1, text: "stale")], 1),
            ],
            ids: ["a"], texts: ["second"]
        ),
        Case(
            name: "a late message from a device that was away goes in by its time",
            steps: [
                .beginRead,
                .newest([message("a", at: 1), message("c", at: 3)], asOf: 0),
                .added([message("b", at: 2)], 1),
            ],
            ids: ["a", "b", "c"], texts: ["hello", "hello", "hello"]
        ),
        Case(
            name: "a message older than the loaded pages waits for paging",
            steps: [
                .beginRead,
                .newest([message("b", at: 5)], asOf: 0, hasOlder: true),
                .added([message("a", at: 1)], 1),
            ],
            ids: ["b"], texts: ["hello"]
        ),
        Case(
            name: "a change to a message that is not loaded is ignored",
            steps: [
                .beginRead,
                .newest([message("a", at: 1)], asOf: 0),
                .changed([message("z", at: 2)], 1),
            ],
            ids: ["a"], texts: ["hello"]
        ),
        Case(
            name: "an expired message leaves",
            steps: [
                .beginRead,
                .newest([message("a", at: 1), message("b", at: 2)], asOf: 0),
                .expired(["a"], 1),
            ],
            ids: ["b"], texts: ["hello"]
        ),
        Case(
            name: "a timeline nobody opened ignores events",
            steps: [
                .added([message("a", at: 1)], 1),
            ],
            ids: [], texts: []
        ),
        Case(
            name: "a conversation with a device holds the direct messages both ways and nothing else",
            steps: [
                .show(.with(device: "pc")),
                .beginRead,
                .newest([], asOf: 0),
                .added([
                    message("all", at: 1),
                    message("in", at: 2, to: "mac"),
                    message("out", at: 3, from: "mac", to: "pc"),
                    message("other", at: 4, from: "mac", to: "phone"),
                    message("fromPhone", at: 5, from: "phone", to: "mac"),
                ], 1),
            ],
            ids: ["in", "out"], texts: ["hello", "hello"]
        ),
        Case(
            name: "a page read for the conversation before a switch is dropped",
            steps: [
                .beginRead,
                .show(.with(device: "pc")),
                .beginRead,
                .newest([message("a", at: 1)], asOf: 5, read: 1),
                .newest([message("b", at: 2, to: "mac")], asOf: 5),
            ],
            ids: ["b"], texts: ["hello"]
        ),
        Case(
            name: "a page read before a switch that ends after the new page changes nothing",
            steps: [
                .beginRead,
                .show(.all, .images),
                .beginRead,
                .newest([], asOf: 5),
                .newest([message("a", at: 1)], asOf: 6, read: 1),
            ],
            ids: [], texts: []
        ),
        Case(
            name: "a switch forgets the messages of the conversation before",
            steps: [
                .beginRead,
                .newest([message("a", at: 1)], asOf: 0),
                .show(.with(device: "pc")),
            ],
            ids: [], texts: []
        ),
        Case(
            name: "a change sent while the new conversation is read wins over its page",
            steps: [
                .beginRead,
                .show(.with(device: "pc")),
                .beginRead,
                .changed([message("a", at: 1, to: "mac", text: "newer")], 6),
                .newest([message("a", at: 1, to: "mac", text: "page")], asOf: 5),
                .newest([message("z", at: 2)], asOf: 7, read: 1),
            ],
            ids: ["a"], texts: ["newer"]
        ),
        Case(
            name: "showing the same conversation again keeps what is loaded",
            steps: [
                .beginRead,
                .newest([message("a", at: 1)], asOf: 0),
                .show(.all),
            ],
            ids: ["a"], texts: ["hello"]
        ),
    ]

    @Test func appliesEventsAndPages() {
        for testCase in Self.cases {
            let timeline = Timeline()
            var reads: [TimelineRead] = []
            for step in testCase.steps {
                switch step {
                case .show(let conversation, let filter):
                    timeline.show(conversation, filter: filter)
                case .beginRead:
                    reads.append(timeline.beginRead(older: false))
                case .newest(let messages, let asOf, let hasOlder, let read):
                    let request = reads[reads.count - 1 - read]
                    timeline.takeNewest(Page(messages: messages, hasOlder: hasOlder), asOf: asOf, read: request)
                case .added(let messages, let number):
                    timeline.add(messages, number: number)
                case .changed(let messages, let number):
                    timeline.change(messages, number: number)
                case .expired(let ids, let number):
                    timeline.expire(ids, number: number)
                }
            }
            #expect(timeline.messages.map(\.id) == testCase.ids, "\(testCase.name)")
            let texts = timeline.messages.map { message -> String in
                if case .text(let text) = message.content { return text }
                return "file"
            }
            #expect(texts == testCase.texts, "\(testCase.name)")
        }
    }

    @Test func aReadThatFailedBeforeASwitchShowsNoError() {
        let timeline = Timeline()
        let before = timeline.beginRead(older: false)
        timeline.show(.with(device: "pc"), filter: .everything)
        let after = timeline.beginRead(older: false)
        timeline.failRead(before, error: "stale")
        #expect(timeline.loadError == nil)
        timeline.failRead(after, error: "current")
        #expect(timeline.loadError == "current")
    }

    @Test func olderPageGoesFirstWithoutDuplicates() {
        let timeline = Timeline()
        let newest = timeline.beginRead(older: false)
        timeline.takeNewest(
            Page(messages: [message("b", at: 2), message("c", at: 3)], hasOlder: true), asOf: 0, read: newest
        )
        let older = timeline.beginRead(older: true)
        timeline.takeOlder(
            Page(messages: [message("a", at: 1), message("b", at: 2)], hasOlder: false), asOf: 0, read: older
        )
        #expect(timeline.messages.map(\.id) == ["a", "b", "c"])
        #expect(!timeline.hasOlder)
        #expect(!timeline.isLoadingOlder)
    }

    @Test func imagesTimelineTakesOnlyImages() {
        let timeline = Timeline(filter: .images)
        let read = timeline.beginRead(older: false)
        timeline.takeNewest(Page(messages: [], hasOlder: false), asOf: 0, read: read)
        timeline.add([message("t", at: 1), imageMessage("i", at: 2)], number: 1)
        #expect(timeline.messages.map(\.id) == ["i"])
    }
}
