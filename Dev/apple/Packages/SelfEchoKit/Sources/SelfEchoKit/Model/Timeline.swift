import Foundation
import SelfEchoCore
import Observation

/// A read of a page that `Timeline` began. A read begun before the timeline switched to another
/// conversation or filter ends unheard.
public struct TimelineRead: Sendable {
    let generation: Int
    let older: Bool
    public let conversation: Conversation
    public let filter: Filter
}

/// The loaded stretch of one conversation and filter, oldest first, kept current by the core's
/// events.
///
/// Each message remembers the event number its state is as of. A page read after event `n`
/// is as of `n`; an event changes a message only when it is newer than what is shown. That
/// makes the order in which a page and the events around it reach the main actor irrelevant.
@MainActor
@Observable
public final class Timeline {
    public private(set) var conversation: Conversation
    public private(set) var filter: Filter
    public private(set) var messages: [Message] = []
    public private(set) var hasOlder = false
    public private(set) var isLoaded = false
    public private(set) var isLoadingOlder = false
    public var loadError: String?

    @ObservationIgnored private var generation = 0
    @ObservationIgnored private var asOf: [String: UInt64] = [:]
    @ObservationIgnored private var readsInFlight = 0
    /// What events said about each message while a read was in flight; `nil` is expired.
    @ObservationIgnored private var journal: [String: (message: Message?, number: UInt64)] = [:]

    public init(conversation: Conversation = .all, filter: Filter = .everything) {
        self.conversation = conversation
        self.filter = filter
    }

    /// Whether `message` is in this conversation and filter, as the core's page query decides it:
    /// a conversation with a device holds the direct messages between it and this device.
    public func accepts(_ message: Message) -> Bool {
        if case .with(let device) = conversation {
            guard let to = message.to, (message.isMine ? to.id : message.from) == device else { return false }
        }
        switch (filter, message.content) {
        case (.everything, _):
            return true
        case (_, .text):
            return false
        case (.images, .file(let file)):
            return file.kind == .image
        case (.videos, .file(let file)):
            return file.kind == .video
        case (.pdfs, .file(let file)):
            return file.kind == .pdf
        case (.otherFiles, .file(let file)):
            return file.kind == .other
        }
    }

    /// Empties the timeline for another conversation or filter; `false` when it already shows them.
    @discardableResult
    func show(_ conversation: Conversation, filter: Filter) -> Bool {
        guard conversation != self.conversation || filter != self.filter else { return false }
        self.conversation = conversation
        self.filter = filter
        generation += 1
        messages = []
        hasOlder = false
        isLoaded = false
        isLoadingOlder = false
        loadError = nil
        asOf.removeAll()
        readsInFlight = 0
        journal.removeAll()
        return true
    }

    func beginRead(older: Bool) -> TimelineRead {
        readsInFlight += 1
        if older { isLoadingOlder = true }
        return TimelineRead(generation: generation, older: older, conversation: conversation, filter: filter)
    }

    func failRead(_ read: TimelineRead, error: String) {
        guard isCurrent(read) else { return }
        endRead(read)
        loadError = error
    }

    /// Takes the newest page, read once every event up to `number` had been sent.
    func takeNewest(_ page: Page, asOf number: UInt64, read: TimelineRead) {
        guard isCurrent(read) else { return }
        let fresh = settle(page.messages, asOf: number)
        let freshIDs = Set(fresh.map(\.id))
        let later = messages.filter { !freshIDs.contains($0.id) && (asOf[$0.id] ?? 0) > number }
        messages = fresh
        for message in later {
            insertInOrder(message)
        }
        hasOlder = page.hasOlder
        isLoaded = true
        loadError = nil
        endRead(read)
    }

    /// Takes the page before the first loaded message.
    func takeOlder(_ page: Page, asOf number: UInt64, read: TimelineRead) {
        guard isCurrent(read) else { return }
        let present = Set(messages.map(\.id))
        let older = settle(page.messages, asOf: number).filter { !present.contains($0.id) }
        messages.insert(contentsOf: older, at: 0)
        hasOlder = page.hasOlder
        loadError = nil
        endRead(read)
    }


    func add(_ added: [Message], number: UInt64) {
        guard isTracking else { return }
        for message in added where accepts(message) {
            record(message.id, message, number)
            if let index = index(of: message.id) {
                replace(at: index, with: message, number: number)
            } else if isWithinLoadedRange(message) {
                asOf[message.id] = number
                insertInOrder(message)
            }
        }
    }

    func change(_ changed: [Message], number: UInt64) {
        for message in changed {
            record(message.id, message, number)
            if let index = index(of: message.id) {
                replace(at: index, with: message, number: number)
            }
        }
    }

    func expire(_ ids: [String], number: UInt64) {
        let gone = Set(ids)
        for id in ids {
            record(id, nil, number)
            asOf[id] = nil
        }
        messages.removeAll { gone.contains($0.id) }
    }

    /// The result of a call such as `send_text`, made after event `number`.
    func place(_ message: Message, asOf number: UInt64) {
        guard isTracking, accepts(message) else { return }
        if let index = index(of: message.id) {
            replace(at: index, with: message, number: number)
        } else {
            asOf[message.id] = number
            insertInOrder(message)
        }
    }


    /// A timeline nobody has opened stays empty until its first read.
    private var isTracking: Bool {
        isLoaded || readsInFlight > 0
    }

    private func isCurrent(_ read: TimelineRead) -> Bool {
        read.generation == generation
    }

    private func settle(_ read: [Message], asOf number: UInt64) -> [Message] {
        read.compactMap { message in
            if let entry = journal[message.id], entry.number > number {
                if entry.message != nil { asOf[message.id] = entry.number }
                return entry.message
            }
            if let index = index(of: message.id), (asOf[message.id] ?? 0) > number {
                return messages[index]
            }
            asOf[message.id] = number
            return message
        }
    }

    private func replace(at index: Int, with message: Message, number: UInt64) {
        guard (asOf[message.id] ?? 0) < number else { return }
        asOf[message.id] = number
        messages[index] = message
    }

    private func record(_ id: String, _ message: Message?, _ number: UInt64) {
        guard readsInFlight > 0 else { return }
        journal[id] = (message, number)
    }

    private func endRead(_ read: TimelineRead) {
        readsInFlight -= 1
        if read.older { isLoadingOlder = false }
        if readsInFlight == 0 { journal.removeAll() }
    }

    private func index(of id: String) -> Int? {
        messages.firstIndex { $0.id == id }
    }

    /// A message older than the first loaded one belongs to a page not read yet.
    private func isWithinLoadedRange(_ message: Message) -> Bool {
        guard hasOlder, let first = messages.first else { return true }
        return message.atMs >= first.atMs
    }

    private func insertInOrder(_ message: Message) {
        let index = messages.lastIndex { $0.atMs <= message.atMs }.map { $0 + 1 } ?? 0
        messages.insert(message, at: index)
    }
}
