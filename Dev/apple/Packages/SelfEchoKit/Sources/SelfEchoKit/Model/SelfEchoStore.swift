import Combine
import Foundation
import SelfEchoCore
import Observation

/// Something the core asked to show the user, until they dismiss it.
public struct Problem: Identifiable, Equatable, Sendable {
    public let id = UUID()
    public let text: String
}

/// Everything a window shows, kept current by the core's events.
///
/// It shows what the core decided and sends the user's actions back; it never works out what a
/// state means. Calls the core documents as blocking, and reads that can take long, run off the
/// main actor.
@MainActor
@Observable
public final class SelfEchoStore {
    public nonisolated static let pageSize: UInt32 = 60

    /// The open conversation, in the open filter.
    public let timeline = Timeline()

    public private(set) var devices: [Device] = []
    public private(set) var totals: Totals?
    /// What this device is doing for the group; `nil` until first read.
    public private(set) var activity: Activity?
    public private(set) var settings: DeviceSettings?
    public private(set) var removedFiles: [RemovedFile] = []
    public private(set) var nearby: [Nearby] = []
    public private(set) var invitation: Invitation?
    /// Why the last invitation ended, or who used it.
    public private(set) var invitationOutcome: String?
    public private(set) var problems: [Problem] = []
    public private(set) var progress: [String: FileProgress] = [:]
    /// Search results can be outside the timeline when a file arrives or gains recognized text.
    public private(set) var searchRevision: UInt64 = 0
    public private(set) var isPaused = false

    private let expired = PassthroughSubject<Set<String>, Never>()
    public var expirations: AnyPublisher<Set<String>, Never> { expired.eraseToAnyPublisher() }

    @ObservationIgnored public var onImageReady: ((String) -> Void)?
    public var recognizing: Set<String> = []
    public var recognitionErrors: [String: String] = [:]
    /// New messages, this device's included, in the order they arrived.
    @ObservationIgnored public var onAdded: (([Message]) -> Void)?

    @ObservationIgnored public let core: any SelfEchoProtocol
    @ObservationIgnored private let relay: EventRelay
    @ObservationIgnored private var consumer: Task<Void, Never>?
    /// The number of the last event that `activity` reflects.
    @ObservationIgnored private var activityAsOf: UInt64 = 0

    public init(core: any SelfEchoProtocol, relay: EventRelay) {
        self.core = core
        self.relay = relay
    }

    /// Reads the first state and starts applying events. Call once.
    public func begin() async {
        precondition(consumer == nil, "begin() runs once")
        let events = relay.events
        consumer = Task { [weak self] in
            for await event in events {
                self?.apply(event)
            }
        }
        refreshDevices()
        refreshTotals()
        refreshSettings()
        refreshNearby()
        refreshActivity()
        isPaused = core.isPaused()
        await loadNewest()
    }

    public var thisDevice: Device? {
        devices.first { $0.isThis }
    }

    public var otherDevices: [Device] {
        devices.filter { !$0.isThis }
    }

    public func deviceName(_ id: String) -> String? {
        devices.first { $0.id == id }?.name
    }

    /// The other device a conversation is with, `nil` for All or a device no longer in the group.
    public func device(of conversation: Conversation) -> Device? {
        guard case .with(let id) = conversation else { return nil }
        return devices.first { $0.id == id }
    }

    /// Where Send to can go: everyone and each other device, but not the open conversation.
    public var sendTargets: [Conversation] {
        ([Conversation.all] + otherDevices.map { .with(device: $0.id) }).filter { $0 != timeline.conversation }
    }

    /// Opens another conversation or filter and reads its newest page.
    public func show(_ conversation: Conversation, filter: Filter) async {
        guard timeline.show(conversation, filter: filter) else { return }
        await loadNewest()
    }

    public func loadNewest() async {
        let request = timeline.beginRead(older: false)
        do {
            let (page, number) = try await read { core in
                try core.messages(
                    conversation: request.conversation, filter: request.filter, before: nil, limit: Self.pageSize
                )
            }
            timeline.takeNewest(page, asOf: number, read: request)
        } catch {
            timeline.failRead(request, error: userMessage(for: error))
        }
    }

    public func loadOlder() async {
        guard timeline.isLoaded, timeline.hasOlder, !timeline.isLoadingOlder,
              let first = timeline.messages.first?.id else { return }
        let request = timeline.beginRead(older: true)
        do {
            let (page, number) = try await read { core in
                try core.messages(
                    conversation: request.conversation, filter: request.filter, before: first, limit: Self.pageSize
                )
            }
            timeline.takeOlder(page, asOf: number, read: request)
        } catch {
            timeline.failRead(request, error: userMessage(for: error))
        }
    }

    public func search(_ words: String) async throws -> [Message] {
        try await offMain { core in try core.search(words: words, limit: 200) }
    }

    /// A message as it is now, whether or not the timeline shows it.
    public func message(_ id: String) async throws -> Message {
        try await offMain { core in try core.message(id: id) }
    }

    /// The device id the core sends to for a conversation: `nil`, everyone, for All.
    public nonisolated static func recipient(of conversation: Conversation) -> String? {
        guard case .with(let device) = conversation else { return nil }
        return device
    }

    public func sendText(_ text: String, to conversation: Conversation) throws {
        let number = relay.lastNumber
        let message = try core.sendText(text: text, to: Self.recipient(of: conversation))
        place(message, asOf: number)
    }

    /// Shares files where they are, in order, and stops at the first that fails.
    public func sendFiles(
        _ urls: [URL], to conversation: Conversation, onSent: (Message) -> Void = { _ in }
    ) async throws {
        for (index, url) in urls.enumerated() {
            do { onSent(try await sendFile(url, to: conversation)) }
            catch {
                guard index > 0 else { throw error }
                throw CocoaError(.fileReadUnknown, userInfo: [
                    NSLocalizedDescriptionKey: "Sent \(index) of \(urls.count) files. \(userMessage(for: error))"
                ])
            }
        }
    }

    /// Shares a file where it is. An image gets a preview first, a video its poster and size.
    @discardableResult
    public func sendFile(_ url: URL, to conversation: Conversation) async throws -> Message {
        let to = Self.recipient(of: conversation)
        let preview = try await Task.detached { try await FilePreviewMaker.preview(ofFileAt: url) }.value
        let (message, number) = try await read { core in
            try core.sendFile(path: url.path(percentEncoded: false), preview: preview, to: to)
        }
        place(message, asOf: number)
        return message
    }

    /// Saves bytes that are not a file yet, such as a pasted image, and shares them.
    @discardableResult
    public func sendData(named name: String, _ data: Data, to conversation: Conversation) async throws -> Message {
        let to = Self.recipient(of: conversation)
        let (message, number) = try await read { core in
            let preview = try ImagePreviewMaker.preview(ofData: data).map(FilePreview.image)
            return try core.sendData(name: name, bytes: data, preview: preview, to: to)
        }
        place(message, asOf: number)
        return message
    }

    /// Sends what a message says again, to `conversation`. A file goes by its content.
    public func forward(_ id: String, to conversation: Conversation) async throws {
        let to = Self.recipient(of: conversation)
        let (message, number) = try await read { core in try core.forward(message: id, to: to) }
        place(message, asOf: number)
    }

    public func getFile(_ hash: String) throws {
        try core.getFile(hash: hash)
    }

    public func stopFile(_ hash: String) throws {
        try core.stopFile(hash: hash)
    }

    public func recall(_ ids: [String]) async throws {
        try await offMain { core in
            for id in ids { try core.recall(message: id) }
        }
    }

    public func setKept(_ message: Message, _ kept: Bool) throws {
        try core.setKept(message: message.id, kept: kept)
    }

    public func setImageOcr(_ messageId: String, text: String?, markdown: String?) async throws {
        try await offMain { core in
            try core.setImageOcr(message: messageId, text: text, markdown: markdown)
        }
    }

    public func putBack(_ hash: String) throws {
        try core.putBack(hash: hash)
        refreshTotals()
    }

    public func removeDevice(_ id: String) throws {
        try core.removeDevice(id: id)
        refreshDevices()
    }

    public func invite() throws {
        invitationOutcome = nil
        invitation = try core.invite()
    }

    public func stopInviting() {
        guard invitation != nil else { return }
        core.stopInviting()
        invitation = nil
    }

    public func join(nearby id: String, code: String) async throws -> Device {
        try await offMain { core in try core.join(device: id, code: code) }
    }

    public func join(address: String, code: String) async throws -> Device {
        try await offMain { core in try core.joinAddress(address: address, code: code) }
    }

    public func original(_ id: String) async throws -> URL {
        let current = try await message(id)
        guard case .file(let file) = current.content, case .yes(let path) = file.here else {
            throw SelfEchoError.NotFound(message: "Get the file on this device first.")
        }
        return URL(filePath: path)
    }

    public func expiringCount(days: UInt32) async throws -> UInt64 {
        try await offMain { core in try core.expiringCount(days: days) }
    }

    public func changeSettings(_ new: DeviceSettings) throws {
        try core.changeSettings(settings: new)
        refreshSettings()
    }

    public func setPaused(_ paused: Bool) async throws {
        if paused {
            try await offMain { core in core.pause() }
        } else {
            try await offMain { core in try core.start() }
        }
        isPaused = core.isPaused()
    }

    public func networkChanged() {
        core.networkChanged()
    }

    /// Shows a problem that has no better place, such as a failed send from the menu bar.
    public func report(_ text: String) {
        problems.append(Problem(text: text))
    }

    public func dismiss(_ problem: Problem) {
        problems.removeAll { $0.id == problem.id }
    }

    public func clearInvitationOutcome() {
        invitationOutcome = nil
    }

    func apply(_ numbered: NumberedEvent) {
        let number = numbered.number
        switch numbered.event {
        case .imageReady(let id): onImageReady?(id)
        case .added(let messages):
            searchRevision = number
            timeline.add(messages, number: number)
            forgetFinishedProgress(messages)
            onAdded?(messages)
        case .changed(let messages):
            searchRevision = number
            timeline.change(messages, number: number)
            forgetFinishedProgress(messages)
        case .expired(let ids):
            searchRevision = number
            for id in ids { recognitionErrors[id] = nil }
            expired.send(Set(ids))
            timeline.expire(ids, number: number)
        case .devices:
            refreshDevices()
        case .nearby:
            refreshNearby()
        case .totals:
            refreshTotals()
        case .progress(let hash, let done, let size):
            let now = Date()
            if progress[hash] == nil {
                progress[hash] = FileProgress(done: done, size: size, at: now)
            } else {
                progress[hash]?.update(done: done, size: size, at: now)
            }
        case .joined(let device):
            invitation = nil
            invitationOutcome = "\(device.name) joined."
            refreshDevices()
        case .invitationEnded(let reason):
            invitation = nil
            invitationOutcome = reason
        case .problem(let text):
            problems.append(Problem(text: text))
        case .activity(let activity):
            // Older than a read that already reflects it.
            guard number > activityAsOf else { return }
            self.activity = activity
            activityAsOf = number
        }
    }

    private func place(_ message: Message, asOf number: UInt64) {
        timeline.place(message, asOf: number)
    }

    private func forgetFinishedProgress(_ messages: [Message]) {
        for message in messages {
            guard case .file(let file) = message.content else { continue }
            if case .arriving = file.here { continue }
            progress[file.hash] = nil
        }
    }

    private func refreshDevices() {
        do {
            devices = try core.devices()
        } catch {
            problems.append(Problem(text: userMessage(for: error)))
        }
    }

    private func refreshNearby() {
        do {
            nearby = try core.nearby()
        } catch {
            problems.append(Problem(text: userMessage(for: error)))
        }
    }

    private func refreshTotals() {
        do {
            totals = try core.totals()
            removedFiles = try core.removedFiles()
        } catch {
            problems.append(Problem(text: userMessage(for: error)))
        }
    }

    private func refreshActivity() {
        let number = relay.lastNumber
        do {
            let read = try core.activity()
            guard number >= activityAsOf else { return }
            activity = read
            activityAsOf = number
        } catch {
            problems.append(Problem(text: userMessage(for: error)))
        }
    }

    private func refreshSettings() {
        do {
            settings = try core.settings()
        } catch {
            problems.append(Problem(text: userMessage(for: error)))
        }
    }

    /// Runs `work` off the main actor, with the number of the last event sent before it began.
    private func read<T: Sendable>(
        _ work: @escaping @Sendable (any SelfEchoProtocol) throws -> T
    ) async throws -> (T, UInt64) {
        let core = core
        let relay = relay
        return try await Task.detached {
            let number = relay.lastNumber
            return (try work(core), number)
        }.value
    }

    private func offMain<T: Sendable>(
        _ work: @escaping @Sendable (any SelfEchoProtocol) throws -> T
    ) async throws -> T {
        let core = core
        return try await Task.detached { try work(core) }.value
    }
}
