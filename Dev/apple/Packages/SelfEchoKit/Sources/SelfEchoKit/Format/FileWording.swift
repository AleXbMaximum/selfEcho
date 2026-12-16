import Foundation
import SelfEchoCore

/// The one thing a file card offers for where its file is.
public enum FileAction: Equatable, Sendable {
    case show(path: String)
    case get
    case stop
    case putBack

    public init(_ here: Here) {
        switch here {
        case .yes(let path): self = .show(path: path)
        case .arriving, .waiting: self = .stop
        case .removed: self = .putBack
        case .notSaved, .cleaned, .gone: self = .get
        }
    }

    public var title: String {
        switch self {
        case .show: "Show in Finder"
        case .get: "Get"
        case .stop: "Stop"
        case .putBack: "Put back"
        }
    }

    public var shortTitle: String {
        switch self {
        case .show: "Show"
        default: title
        }
    }
}

public enum FileWording {
    /// The line under a file's name in the chat: its size and where it is.
    public static func status(
        _ file: FileCard, progress: FileProgress?, holderNames: [String], now: Date = Date()
    ) -> String {
        let size = Format.size(file.size)
        switch file.here {
        case .yes:
            return size
        case .arriving(let done):
            let done = progress?.done ?? done
            let part = Format.part(done, of: file.size)
            guard let left = progress?.secondsLeft else { return part }
            return "\(part), \(Format.duration(seconds: left)) left"
        case .waiting:
            if file.canGet { return "\(size), starting soon" }
            if holderNames.isEmpty { return "\(size), waiting for a device that has it" }
            return "\(size), arrives when \(Format.list(holderNames, or: true)) is online"
        case .notSaved:
            return "\(size), not saved here"
        case .removed(let deletesAt):
            return "\(size), removed here. Can be put back until \(Format.moment(deletesAt, now: now))"
        case .cleaned(let at):
            return "\(size), cleaned up here on \(Format.date(at).formatted(.dateTime.month(.abbreviated).day()))"
        case .gone:
            return "\(size), moved or deleted here"
        }
    }

    /// The line under a file's name in the Files list: "312 MB from Windows PC. Arriving now".
    public static func listing(
        _ file: FileCard, from sender: String, kept: Bool, holderNames: [String], now: Date = Date()
    ) -> String {
        var place: String
        switch file.here {
        case .yes:
            place = holderNames.isEmpty ? "Only here" : "Also on \(Format.list(holderNames))"
        case .arriving:
            place = "Arriving now"
        case .waiting:
            place = "Waiting to arrive"
        case .notSaved:
            place = holderNames.isEmpty ? "Not saved here" : "Not saved here, on \(Format.list(holderNames))"
        case .removed(let deletesAt):
            place = "Removed here, can be put back until \(Format.moment(deletesAt, now: now))"
        case .cleaned(let at):
            place = "Cleaned up here on \(Format.date(at).formatted(.dateTime.month(.abbreviated).day()))"
            if !holderNames.isEmpty { place += ", still on \(Format.list(holderNames))" }
        case .gone:
            place = "Moved or deleted here"
        }
        if kept { place += ", kept" }
        return "\(Format.size(file.size)) from \(sender). \(place)"
    }
}
