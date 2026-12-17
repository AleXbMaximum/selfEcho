import Foundation
import SelfEchoCore

/// The words and numbers the interface shows. It formats what the core decided and adds nothing.
public enum Format {
    private static let units = ["KB", "MB", "GB", "TB"]

    /// Decimal units, as Finder shows them: "312 MB", "1.4 MB", "8.2 GB".
    public static func size(_ bytes: UInt64) -> String {
        guard bytes >= 1000 else { return bytes == 1 ? "1 byte" : "\(bytes) bytes" }
        let (value, unit) = scaled(bytes, unit: unitIndex(bytes))
        return "\(number(value)) \(unit)"
    }

    /// "218 of 312 MB", both in the unit of the whole.
    public static func part(_ done: UInt64, of size: UInt64) -> String {
        guard size >= 1000 else { return "\(done) of \(size) bytes" }
        let index = unitIndex(size)
        let (whole, unit) = scaled(size, unit: index)
        let (part, _) = scaled(min(done, size), unit: index)
        return "\(number(part)) of \(number(whole)) \(unit)"
    }

    public static func duration(seconds: Double) -> String {
        let whole = Int(seconds.rounded(.up))
        if whole < 60 { return "\(max(whole, 1)) s" }
        if whole < 3600 { return "\(whole / 60) min" }
        let hours = whole / 3600
        let minutes = (whole % 3600) / 60
        return minutes == 0 ? "\(hours) h" : "\(hours) h \(minutes) min"
    }

    public static func date(_ ms: Int64) -> Date {
        Date(timeIntervalSince1970: TimeInterval(ms) / 1000)
    }

    public static func time(_ ms: Int64) -> String {
        date(ms).formatted(date: .omitted, time: .shortened)
    }

    /// "Today", "Yesterday", "Monday, December 14", or with the year when it is not this one.
    public static func day(_ ms: Int64, now: Date = Date(), calendar: Calendar = .current) -> String {
        let date = date(ms)
        if calendar.isDate(date, inSameDayAs: now) { return "Today" }
        if let yesterday = calendar.date(byAdding: .day, value: -1, to: now),
           calendar.isDate(date, inSameDayAs: yesterday) {
            return "Yesterday"
        }
        if calendar.isDate(date, equalTo: now, toGranularity: .year) {
            return date.formatted(.dateTime.weekday(.wide).month(.wide).day())
        }
        return date.formatted(.dateTime.month(.wide).day().year())
    }

    /// A time today, otherwise a short date.
    public static func moment(_ ms: Int64, now: Date = Date(), calendar: Calendar = .current) -> String {
        let date = date(ms)
        if calendar.isDate(date, inSameDayAs: now) { return time(ms) }
        return date.formatted(.dateTime.month(.abbreviated).day())
    }

    public static func list(_ names: [String], or: Bool = false) -> String {
        names.formatted(.list(type: or ? .or : .and))
    }

    public static func deviceIP(_ device: Device) -> String {
        guard let ip = device.ip else { return "IP unavailable" }
        return device.online ? ip : "Last IP \(ip)"
    }

    public static func deviceStatus(_ device: Device, now: Date = Date()) -> String {
        if device.isThis { return "This device" }
        let catchUp = device.behind > 0 ? ", \(device.behind) to catch up" : ""
        if device.online { return "Online\(catchUp)" }
        if !catchUp.isEmpty { return "Away\(catchUp)" }
        guard let seen = device.lastSeenMs else { return "Not connected yet" }
        return "Away since \(moment(seen, now: now))"
    }

    /// Reinstalling on the same computer can leave two devices with the same name and IP.
    public static func deviceDetails(_ device: Device) -> String {
        "\(deviceStatus(device)) · \(deviceIP(device))\nDevice ID \(device.id.prefix(8))"
    }

    /// What this device is doing for the group, as one phrase: "Receiving 2 files, 34 of 120 MB",
    /// "Sending 1 file, 3 of 9 MB", "3 messages waiting for delivery" or "Up to date". Several at
    /// once join with semicolons in that order, so the commas inside each part stay readable.
    public static func activity(_ activity: Activity, paused: Bool) -> String {
        var parts: [String] = []
        if paused { parts.append("Paused") }
        if let receiving = flow(activity.receiving, "Receiving") { parts.append(receiving) }
        if let sending = flow(activity.sending, "Sending") { parts.append(sending) }
        if activity.undelivered > 0 {
            parts.append("\(counted(activity.undelivered, "message", "messages")) waiting for delivery")
        }
        guard let first = parts.first else { return "Up to date" }
        let rest = parts.dropFirst().map { $0.prefix(1).lowercased() + $0.dropFirst() }
        return ([first] + rest).joined(separator: "; ")
    }

    /// The space selfEcho's files take in the folder: "4.2 GB of 20 GB", or "4.2 GB used" when the
    /// folder has no limit.
    public static func space(used: UInt64, limit: UInt64?) -> String {
        guard let limit else { return "\(size(used)) used" }
        return "\(size(used)) of \(size(limit))"
    }

    /// The quiet mark on a direct message where everything is shown: "to Lab PC only" on one this
    /// device sent, "to you only" on one it received. `nil` for a message to everyone.
    public static func directMark(_ message: Message) -> String? {
        guard let to = message.to else { return nil }
        return message.isMine ? "to \(to.name) only" : "to you only"
    }

    /// A conversation's name: "All", or the device's.
    public static func conversationTitle(_ deviceName: String?) -> String {
        deviceName ?? "All"
    }

    /// Whom a conversation reaches: a device's name, or "everyone" for All.
    public static func recipient(_ deviceName: String?) -> String {
        deviceName ?? "everyone"
    }

    /// A choice in Send to: "Everyone", or a device's name.
    public static func sendTarget(_ deviceName: String?) -> String {
        deviceName ?? "Everyone"
    }

    /// The message field's placeholder: "Message everyone", "Message Lab PC".
    public static func messagePrompt(to deviceName: String?) -> String {
        "Message \(recipient(deviceName))"
    }

    /// "Send clipboard to everyone", "Send clipboard to Lab PC".
    public static func sendClipboard(to deviceName: String?) -> String {
        "Send clipboard to \(recipient(deviceName))"
    }

    /// What a drop onto a conversation will do: "Send to everyone", "Send to Lab PC".
    public static func sendPrompt(to deviceName: String?) -> String {
        "Send to \(recipient(deviceName))"
    }

    public enum Sent: Sendable {
        case messages
        case files
    }

    /// How much went through before an error interrupted a batch.
    public static func sent(_ sent: Int, of total: Int, _ what: Sent, to deviceName: String?) -> String {
        let (one, many) = what == .messages ? ("message", "messages") : ("file", "files")
        let count = sent == total ? counted(UInt64(total), one, many) : "\(sent) of \(counted(UInt64(total), one, many))"
        return "Sent \(count) to \(recipient(deviceName))"
    }

    /// "1 message", "3 messages".
    public static func messageCount(_ count: Int) -> String {
        counted(UInt64(count), "message", "messages")
    }

    /// What a recall does, said before it is confirmed.
    public static func recallConsequence(count: Int) -> String {
        let what = count > 1
            ? "Every device deletes them, along with any copies selfEcho saved of their files."
            : "Every device deletes it, along with any copy selfEcho saved of its file."
        return what + " This cannot be undone."
    }

    public static func filterName(_ filter: Filter) -> String {
        switch filter {
        case .everything: "All"
        case .images: "Images"
        case .videos: "Videos"
        case .pdfs: "PDFs"
        case .otherFiles: "Other files"
        }
    }

    /// What an empty timeline says: "No messages yet", "No videos with Lab PC yet".
    public static func emptyTimeline(_ filter: Filter, with deviceName: String?) -> String {
        let what = switch filter {
        case .everything: "messages"
        case .images: "images"
        case .videos: "videos"
        case .pdfs: "PDFs"
        case .otherFiles: "other files"
        }
        guard let deviceName else { return "No \(what) yet" }
        return "No \(what) with \(deviceName) yet"
    }

    /// A video's length as a player shows it: "0:42", "12:05", "1:02:03".
    public static func clock(ms: UInt64) -> String {
        var seconds = (ms + 500) / 1000
        if ms > 0 && seconds == 0 { seconds = 1 }
        let (hours, minutes, rest) = (seconds / 3600, seconds % 3600 / 60, seconds % 60)
        let twoDigits = { (value: UInt64) in value < 10 ? "0\(value)" : "\(value)" }
        if hours > 0 { return "\(hours):\(twoDigits(minutes)):\(twoDigits(rest))" }
        return "\(minutes):\(twoDigits(rest))"
    }

    /// `nil` when every device has the message.
    public static func delivery(waitingFor ids: [String], name: (String) -> String?) -> String? {
        guard !ids.isEmpty else { return nil }
        var names = ids.compactMap(name)
        let unnamed = ids.count - names.count
        if unnamed > 0 {
            names.append(unnamed == 1 ? "1 other device" : "\(unnamed) other devices")
        }
        return "Waiting for \(list(names))"
    }

    public static func platformName(_ platform: Platform) -> String {
        switch platform {
        case .mac: "Mac"
        case .windows: "PC"
        case .iphone: "iPhone"
        case .other: "Device"
        }
    }

    public static func symbol(for platform: Platform) -> String {
        switch platform {
        case .mac: "laptopcomputer"
        case .windows: "pc"
        case .iphone: "iphone"
        case .other: "desktopcomputer.and.macbook"
        }
    }

    /// "Receiving 2 files, 34 of 120 MB"; `nil` while nothing moves that way.
    private static func flow(_ flow: Flow, _ verb: String) -> String? {
        guard flow.files > 0 else { return nil }
        let files = "\(verb) \(counted(UInt64(flow.files), "file", "files"))"
        guard flow.totalBytes > 0 else { return files }
        return "\(files), \(part(flow.doneBytes, of: flow.totalBytes))"
    }

    private static func counted(_ count: UInt64, _ one: String, _ many: String) -> String {
        count == 1 ? "1 \(one)" : "\(count) \(many)"
    }

    private static func unitIndex(_ bytes: UInt64) -> Int {
        var index = 0
        var value = Double(bytes) / 1000
        while value >= 999.5, index < units.count - 1 {
            value /= 1000
            index += 1
        }
        return index
    }

    private static func scaled(_ bytes: UInt64, unit index: Int) -> (Double, String) {
        (Double(bytes) / pow(1000, Double(index + 1)), units[index])
    }

    private static func number(_ value: Double) -> String {
        if value < 9.95 {
            let tenths = (value * 10).rounded() / 10
            return tenths == tenths.rounded() ? String(Int(tenths)) : String(format: "%.1f", tenths)
        }
        return String(Int(value.rounded()))
    }
}
