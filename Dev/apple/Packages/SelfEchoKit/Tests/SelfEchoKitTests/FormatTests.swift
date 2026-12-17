import SelfEchoCore
@testable import SelfEchoKit
import Testing

struct FormatTests {
    @Test func deviceIP() {
        let cases: [(online: Bool, ip: String?, expected: String)] = [
            (true, "192.168.1.20", "192.168.1.20"),
            (true, "fd00::1", "fd00::1"),
            (false, "192.168.1.21", "Last IP 192.168.1.21"),
            (false, nil, "IP unavailable"),
            (true, nil, "IP unavailable"),
        ]
        for item in cases {
            let device = Device(id: "pc", name: "PC", platform: .windows, isThis: false,
                                online: item.online, ip: item.ip, behind: 0, lastSeenMs: nil)
            #expect(Format.deviceIP(device) == item.expected)
        }
    }

    @Test func deviceDetailsDistinguishTwoInstallationsAtOneAddress() {
        let cases: [(id: String, online: Bool, behind: UInt64, expected: String)] = [
            ("abc01234", false, 2, "Away, 2 to catch up · Last IP 192.168.0.110\nDevice ID abc01234"),
            ("def56789", true, 0, "Online · 192.168.0.110\nDevice ID def56789"),
        ]
        for item in cases {
            let device = Device(id: String(repeating: item.id, count: 8), name: "PC", platform: .windows,
                                isThis: false, online: item.online, ip: "192.168.0.110", behind: item.behind, lastSeenMs: nil)
            #expect(Format.deviceDetails(device) == item.expected)
        }
    }

    @Test func activity() {
        let flow = { (files: UInt32, done: UInt64, total: UInt64) in Flow(files: files, doneBytes: done, totalBytes: total) }
        let idle = flow(0, 0, 0)
        let cases: [(name: String, activity: Activity, paused: Bool, text: String)] = [
            ("nothing moving", Activity(receiving: idle, sending: idle, undelivered: 0), false, "Up to date"),
            ("receiving", Activity(receiving: flow(2, 34_000_000, 120_000_000), sending: idle, undelivered: 0), false,
             "Receiving 2 files, 34 of 120 MB"),
            ("sending one file", Activity(receiving: idle, sending: flow(1, 3_000_000, 9_000_000), undelivered: 0), false,
             "Sending 1 file, 3 of 9 MB"),
            ("messages waiting", Activity(receiving: idle, sending: idle, undelivered: 3), false,
             "3 messages waiting for delivery"),
            ("one message waiting", Activity(receiving: idle, sending: idle, undelivered: 1), false,
             "1 message waiting for delivery"),
            ("everything at once",
             Activity(receiving: flow(2, 34_000_000, 120_000_000), sending: flow(1, 3_000_000, 9_000_000), undelivered: 3),
             false, "Receiving 2 files, 34 of 120 MB; sending 1 file, 3 of 9 MB; 3 messages waiting for delivery"),
            ("sending and waiting", Activity(receiving: idle, sending: flow(1, 3_000_000, 9_000_000), undelivered: 1),
             false, "Sending 1 file, 3 of 9 MB; 1 message waiting for delivery"),
            ("files of no known size", Activity(receiving: flow(1, 0, 0), sending: idle, undelivered: 0), false,
             "Receiving 1 file"),
            ("paused", Activity(receiving: idle, sending: idle, undelivered: 0), true, "Paused"),
            ("paused with messages waiting", Activity(receiving: idle, sending: idle, undelivered: 3), true,
             "Paused; 3 messages waiting for delivery"),
        ]
        for item in cases {
            #expect(Format.activity(item.activity, paused: item.paused) == item.text, "\(item.name)")
        }
    }

    @Test func space() {
        let cases: [(used: UInt64, limit: UInt64?, text: String)] = [
            (4_200_000_000, 20_000_000_000, "4.2 GB of 20 GB"),
            (312_000_000, 20_000_000_000, "312 MB of 20 GB"),
            (4_200_000_000, nil, "4.2 GB used"),
            (0, nil, "0 bytes used"),
        ]
        for item in cases {
            #expect(Format.space(used: item.used, limit: item.limit) == item.text, "\(item.text)")
        }
    }

    @Test func directMark() {
        let cases: [(name: String, message: Message, mark: String?)] = [
            ("mine to one device", message("a", at: 0, from: "mac", to: "pc"), "to PC only"),
            ("received by this device alone", message("b", at: 0, from: "pc", to: "mac"), "to you only"),
            ("to everyone", message("c", at: 0, from: "pc"), nil),
            ("mine to everyone", message("d", at: 0, from: "mac"), nil),
        ]
        for item in cases {
            #expect(Format.directMark(item.message) == item.mark, "\(item.name)")
        }
    }

    @Test func conversationPhrases() {
        let cases: [(phrase: String, text: String)] = [
            (Format.messagePrompt(to: nil), "Message everyone"),
            (Format.messagePrompt(to: "Lab PC"), "Message Lab PC"),
            (Format.conversationTitle(nil), "All"),
            (Format.conversationTitle("Lab PC"), "Lab PC"),
            (Format.sendPrompt(to: nil), "Send to everyone"),
            (Format.sendClipboard(to: "Lab PC"), "Send clipboard to Lab PC"),
            (Format.sendTarget(nil), "Everyone"),
            (Format.sendTarget("iPhone"), "iPhone"),
            (Format.sent(2, of: 2, .messages, to: "Lab PC"), "Sent 2 messages to Lab PC"),
            (Format.sent(1, of: 1, .messages, to: nil), "Sent 1 message to everyone"),
            (Format.sent(1, of: 3, .files, to: "Lab PC"), "Sent 1 of 3 files to Lab PC"),
            (Format.emptyTimeline(.everything, with: nil), "No messages yet"),
            (Format.emptyTimeline(.videos, with: "Lab PC"), "No videos with Lab PC yet"),
            (Format.emptyTimeline(.pdfs, with: nil), "No PDFs yet"),
            (Format.emptyTimeline(.otherFiles, with: "iPhone"), "No other files with iPhone yet"),
        ]
        for item in cases {
            #expect(item.phrase == item.text)
        }
    }

    @Test func clock() {
        let cases: [(ms: UInt64, text: String)] = [
            (0, "0:00"), (400, "0:01"), (42_000, "0:42"), (59_600, "1:00"), (725_000, "12:05"), (3_723_000, "1:02:03"),
        ]
        for item in cases {
            #expect(Format.clock(ms: item.ms) == item.text, "\(item.ms) ms")
        }
    }
}
