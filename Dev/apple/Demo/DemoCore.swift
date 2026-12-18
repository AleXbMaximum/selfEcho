import Foundation
import SelfEchoCore
import Synchronization

/// A stand-in for the Rust core with fixture data, for `--demo` and `--snapshot` in Debug builds.
/// It answers like the core and sends its events through the same listener.
final class DemoCore: SelfEchoProtocol {
    private struct State {
        var devices: [Device]
        var messages: [Message]
        var settings: DeviceSettings
        var removed: [RemovedFile]
        var nearby: [Nearby]
        var activity = DemoCore.idle
        var paused = false
        var nextID = 0
    }

    private let listener: any Listener
    private let state: Mutex<State>
    private let scratch: URL

    /// Writes the files the messages point at first. With `plays`, what this device is doing and
    /// the phone's connection change every few seconds, so each state shows in turn.
    static func make(listener: any Listener, alone: Bool, folder: String, plays: Bool) async -> DemoCore {
        let scratch = FileManager.default.temporaryDirectory.appending(path: "SelfEchoDemo")
        let files = alone ? nil : await DemoFixtures.files(in: scratch)
        let core = DemoCore(listener: listener, alone: alone, folder: folder, scratch: scratch, files: files)
        if plays { core.play() }
        return core
    }

    private init(listener: any Listener, alone: Bool, folder: String, scratch: URL, files: DemoFixtures.Files?) {
        self.listener = listener
        self.scratch = scratch
        let now = Self.now
        let settings = DeviceSettings(name: DemoFixtures.names[DemoFixtures.mac]!, folder: folder, saveFiles: true,
                                      saveLimit: nil, fileDays: 30, folderLimit: 20_000_000_000, messageDays: 365)
        let day: Int64 = 24 * 3600 * 1000
        let messages = files.map { DemoFixtures.messages(now: now, files: $0) } ?? []
        var initial = State(
            devices: DemoFixtures.devices(alone: alone, now: now),
            messages: messages,
            settings: settings,
            removed: alone ? [] : [
                RemovedFile(hash: "r1", name: "sweep_5MHz.mat", size: 640_000_000, deletesAtMs: now + 3 * day),
                RemovedFile(hash: "r2", name: "phantom_scan_03.zip", size: 420_000_000, deletesAtMs: now + 5 * day),
                RemovedFile(hash: "r3", name: "notes_1102.pdf", size: 40_000_000, deletesAtMs: now + 6 * day),
            ],
            nearby: [Nearby(id: "d-imac", name: "Studio iMac", isInviting: true)]
        )
        initial.activity.undelivered = UInt64(messages.filter { $0.isMine && !$0.waitingFor.isEmpty }.count)
        state = Mutex(initial)
    }

    private func emit(_ events: Event...) {
        for event in events { listener.onEvent(event: event) }
    }

    private static var now: Int64 { Int64(Date().timeIntervalSince1970 * 1000) }

    private static let still = Flow(files: 0, doneBytes: 0, totalBytes: 0)
    private static let idle = Activity(receiving: still, sending: still, undelivered: 0)

    // MARK: What plays

    private struct Step {
        let activity: Activity
        /// The phone's connection: online, messages to catch up, and whether it just left.
        let phoneOnline: Bool
        let phoneBehind: UInt64
        let seconds: Double
    }

    private static func steps() -> [Step] {
        let idle = still
        let megabyte: UInt64 = 1_000_000
        var steps: [Step] = []
        for part in 0...10 {
            let done = (34 + UInt64(part) * 86 / 10) * megabyte
            steps.append(Step(activity: Activity(receiving: Flow(files: 2, doneBytes: done, totalBytes: 120 * megabyte),
                                                 sending: idle, undelivered: 0),
                              phoneOnline: false, phoneBehind: 0, seconds: part == 0 ? 2 : 0.5))
        }
        steps.append(Step(activity: Activity(receiving: Flow(files: 2, doneBytes: 110 * megabyte, totalBytes: 120 * megabyte),
                                             sending: Flow(files: 1, doneBytes: 3 * megabyte, totalBytes: 9 * megabyte),
                                             undelivered: 3),
                          phoneOnline: false, phoneBehind: 3, seconds: 4))
        for part in 3...9 {
            steps.append(Step(activity: Activity(receiving: idle,
                                                 sending: Flow(files: 1, doneBytes: UInt64(part) * megabyte, totalBytes: 9 * megabyte),
                                                 undelivered: 0),
                              phoneOnline: true, phoneBehind: 3, seconds: part == 3 ? 2 : 0.5))
        }
        steps.append(Step(activity: Activity(receiving: idle, sending: idle, undelivered: 3),
                          phoneOnline: false, phoneBehind: 3, seconds: 4))
        steps.append(Step(activity: Self.idle, phoneOnline: true, phoneBehind: 0, seconds: 5))
        return steps
    }

    private func play() {
        Task.detached { [weak self] in
            while true {
                for step in Self.steps() {
                    guard let self else { return }
                    self.take(step)
                    try? await Task.sleep(for: .seconds(step.seconds))
                }
            }
        }
    }

    private func take(_ step: Step) {
        let changed = state.withLock { state -> (activity: Activity?, devices: Bool) in
            guard !state.paused else { return (nil, false) }
            var devices = false
            if let index = state.devices.firstIndex(where: { $0.id == DemoFixtures.phone }) {
                var phone = state.devices[index]
                if phone.online && !step.phoneOnline { phone.lastSeenMs = Self.now }
                phone.online = step.phoneOnline
                phone.behind = step.phoneBehind
                if phone != state.devices[index] {
                    state.devices[index] = phone
                    devices = true
                }
            }
            guard state.activity != step.activity else { return (nil, devices) }
            state.activity = step.activity
            return (step.activity, devices)
        }
        if changed.devices { emit(.devices) }
        if let activity = changed.activity { emit(.activity(activity: activity)) }
    }

    /// Shows what this device is doing, as `Event::Activity` would. For snapshots.
    func act(_ activity: Activity) {
        state.withLock { $0.activity = activity }
        emit(.activity(activity: activity))
    }

    // MARK: The core's calls

    private static func matches(_ conversation: Conversation, _ filter: Filter, _ message: Message) -> Bool {
        if case .with(let device) = conversation {
            let other = message.isMine ? message.to?.id : message.to == nil ? nil : message.from
            guard other == device else { return false }
        }
        switch (filter, message.content) {
        case (.everything, _): return true
        case (_, .text): return false
        case (.images, .file(let file)): return file.kind == .image
        case (.videos, .file(let file)): return file.kind == .video
        case (.pdfs, .file(let file)): return file.kind == .pdf
        case (.otherFiles, .file(let file)): return file.kind == .other
        }
    }

    func messages(conversation: Conversation, filter: Filter, before: String?, limit: UInt32) throws -> Page {
        let all = state.withLock { $0.messages }.filter { Self.matches(conversation, filter, $0) }
        var end = all.count
        if let before {
            guard let index = all.firstIndex(where: { $0.id == before }) else {
                throw SelfEchoError.NotFound(message: "That message is no longer here.")
            }
            end = index
        }
        let start = max(0, end - Int(limit))
        return Page(messages: Array(all[start..<end]), hasOlder: start > 0)
    }

    func search(words: String, limit: UInt32) throws -> [Message] {
        let terms = words.lowercased().split(separator: " ").map(String.init)
        let found = state.withLock { $0.messages }.filter { message in
            let haystack: String
            switch message.content {
            case .text(let text): haystack = text
            case .file(let file): haystack = file.name + " " + (file.image?.text ?? "")
            }
            return terms.allSatisfy { haystack.lowercased().contains($0) }
        }
        return Array(found.reversed().prefix(Int(limit)))
    }

    func message(id: String) throws -> Message {
        guard let message = state.withLock({ $0.messages.first { $0.id == id } }) else {
            throw SelfEchoError.NotFound(message: "That message is no longer here.")
        }
        return message
    }

    func preview(message id: String) throws -> Data {
        guard let message = state.withLock({ $0.messages.first { $0.id == id } }) else {
            throw SelfEchoError.NotFound(message: "That message is no longer here.")
        }
        guard case .file(let file) = message.content, let preview = file.image?.preview ?? file.video?.poster else {
            throw SelfEchoError.NotFound(message: "That message has no preview.")
        }
        return preview
    }

    private func append(_ content: Content, to: String?) throws -> Message {
        let (message, activity) = try state.withLock { state in
            var recipient: Recipient?
            if let to {
                guard let device = state.devices.first(where: { $0.id == to && !$0.isThis }) else {
                    throw SelfEchoError.NotFound(message: "That device is not in the group.")
                }
                recipient = Recipient(id: device.id, name: device.name)
            }
            state.nextID += 1
            let waiting = state.devices.filter { !$0.isThis && !$0.online && (to == nil || $0.id == to) }.map(\.id)
            let message = Message(id: "new-\(state.nextID)", from: DemoFixtures.mac, fromName: state.settings.name,
                                  to: recipient, isMine: true, atMs: Self.now, content: content, kept: false,
                                  waitingFor: waiting)
            state.messages.append(message)
            if !waiting.isEmpty { state.activity.undelivered += 1 }
            return (message, waiting.isEmpty ? nil : state.activity)
        }
        emit(.added(messages: [message]))
        if let activity { emit(.activity(activity: activity)) }
        return message
    }

    func sendText(text: String, to: String?) throws -> Message {
        guard !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            throw SelfEchoError.Invalid(message: "There is nothing to send.")
        }
        return try append(.text(text: text), to: to)
    }

    func sendFile(path: String, preview: FilePreview?, to: String?) throws -> Message {
        let attributes = try FileManager.default.attributesOfItem(atPath: path)
        let size = (attributes[.size] as? NSNumber)?.uint64Value ?? 0
        var image: ImageInfo?
        var video: VideoInfo?
        switch preview {
        case .image(let preview):
            image = ImageInfo(width: preview.width, height: preview.height, preview: preview.bytes, text: nil, markdown: nil)
        case .video(let preview):
            video = VideoInfo(width: preview.width, height: preview.height, durationMs: preview.durationMs,
                              poster: preview.poster)
        case nil:
            break
        }
        let name = URL(filePath: path).lastPathComponent
        let card = FileCard(hash: "h-\(UUID().uuidString)", name: name, size: size,
                            kind: DemoFixtures.kind(name: name, image: image != nil, video: video != nil),
                            image: image, video: video, here: .yes(path: path), holders: [], canGet: false)
        defer { emit(.totals) }
        return try append(.file(file: card), to: to)
    }

    func sendData(name: String, bytes: Data, preview: FilePreview?, to: String?) throws -> Message {
        let url = scratch.appending(path: name)
        try bytes.write(to: url)
        return try sendFile(path: url.path, preview: preview, to: to)
    }

    func forward(message id: String, to: String?) throws -> Message {
        guard let message = state.withLock({ $0.messages.first { $0.id == id } }) else {
            throw SelfEchoError.NotFound(message: "That message is no longer here.")
        }
        return try append(message.content, to: to)
    }

    func activity() throws -> Activity {
        state.withLock { $0.activity }
    }

    private func updateFile(_ hash: String, _ change: (inout FileCard) -> Void) -> [Message] {
        state.withLock { state in
            var changed: [Message] = []
            for index in state.messages.indices {
                guard case .file(var file) = state.messages[index].content, file.hash == hash else { continue }
                change(&file)
                state.messages[index].content = .file(file: file)
                changed.append(state.messages[index])
            }
            return changed
        }
    }

    func getFile(hash: String) throws {
        let changed = updateFile(hash) { $0.here = .arriving(done: 0) }
        guard let first = changed.first, case .file(let file) = first.content else {
            throw SelfEchoError.NotFound(message: "That file is not in any message.")
        }
        emit(.changed(messages: changed))
        let path = scratch.appending(path: file.name).path
        Task.detached { [weak self] in
            for step in 1...10 {
                try? await Task.sleep(for: .milliseconds(300))
                guard let self else { return }
                if step < 10 {
                    self.emit(.progress(hash: hash, done: file.size / 10 * UInt64(step), size: file.size))
                } else {
                    self.emit(.changed(messages: self.updateFile(hash) { $0.here = .yes(path: path) }), .totals)
                }
            }
        }
    }

    func stopFile(hash: String) throws {
        emit(.changed(messages: updateFile(hash) { $0.here = .notSaved }))
    }

    func recall(message: String) throws {
        state.withLock { $0.messages.removeAll { $0.id == message } }
        emit(.expired(ids: [message]), .totals)
    }

    func setKept(message: String, kept: Bool) throws {
        let changed = state.withLock { state -> Message? in
            guard let index = state.messages.firstIndex(where: { $0.id == message }) else { return nil }
            state.messages[index].kept = kept
            return state.messages[index]
        }
        guard let changed else { throw SelfEchoError.NotFound(message: "That message is no longer here.") }
        emit(.changed(messages: [changed]))
    }

    func setImageOcr(message: String, text: String?, markdown: String?) throws {
        let changed = state.withLock { state -> Message? in
            guard let index = state.messages.firstIndex(where: { $0.id == message }),
                  case .file(var file) = state.messages[index].content,
                  var image = file.image
            else { return nil }
            if let text, !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                image.text = text.trimmingCharacters(in: .whitespacesAndNewlines)
            }
            if let markdown, !markdown.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                image.markdown = markdown.trimmingCharacters(in: .whitespacesAndNewlines)
            }
            file.image = image
            state.messages[index].content = .file(file: file)
            return state.messages[index]
        }
        guard let changed else { throw SelfEchoError.NotFound(message: "That image is no longer here.") }
        emit(.changed(messages: [changed]))
    }

    func removedFiles() throws -> [RemovedFile] {
        state.withLock { $0.removed }
    }

    func putBack(hash: String) throws {
        let name = state.withLock { state -> String? in
            let file = state.removed.first { $0.hash == hash }
            state.removed.removeAll { $0.hash == hash }
            return file?.name
        }
        guard let name else { throw SelfEchoError.NotFound(message: "That file can no longer be put back.") }
        let path = scratch.appending(path: name).path
        emit(.changed(messages: updateFile(hash) { $0.here = .yes(path: path) }), .totals)
    }

    func devices() throws -> [Device] {
        state.withLock { $0.devices }
    }

    func removeDevice(id: String) throws {
        state.withLock { $0.devices.removeAll { $0.id == id } }
        emit(.devices)
    }

    func invite() throws -> Invitation {
        Invitation(code: "482915", link: "selfecho://join?code=482915&at=192.168.1.20:47100&id=d-mac",
                   address: "192.168.1.20:47100", endsAtMs: Self.now + 5 * 60_000)
    }

    func stopInviting() {}

    func nearby() throws -> [Nearby] {
        state.withLock { $0.nearby }
    }

    private func joined(name: String, code: String) throws -> Device {
        Thread.sleep(forTimeInterval: 1)
        guard code == "123456" else { throw SelfEchoError.WrongCode(message: "That code is not right. Check the six digits and try again.") }
        let device = Device(id: "d-imac", name: name, platform: .mac, isThis: false, online: true,
                            ip: "192.168.1.23", behind: 0, lastSeenMs: Self.now)
        state.withLock { state in
            state.devices.append(device)
            state.nearby.removeAll { $0.id == device.id }
        }
        emit(.devices, .nearby)
        return device
    }

    func join(device: String, code: String) throws -> Device {
        try joined(name: "Studio iMac", code: code)
    }

    func joinAddress(address: String, code: String) throws -> Device {
        try joined(name: "Studio iMac", code: code)
    }

    func joinLink(link: String) throws -> Device {
        throw SelfEchoError.Unreachable(message: "Could not reach that device. Check that both are on the same network.")
    }

    func expiringCount(days: UInt32) throws -> UInt64 {
        let cutoff = Int64(Date().timeIntervalSince1970 * 1000) - Int64(days) * 86_400_000
        return state.withLock { UInt64($0.messages.filter { !$0.kept && $0.atMs < cutoff }.count) }
    }

    func settings() throws -> DeviceSettings {
        state.withLock { $0.settings }
    }

    func changeSettings(settings: DeviceSettings) throws {
        state.withLock { $0.settings = settings }
        emit(.totals)
    }

    func totals() throws -> Totals {
        state.withLock { state in
            let files = state.messages.compactMap { message -> FileCard? in
                if case .file(let file) = message.content { return file }
                return nil
            }
            let count = { (kind: FileKind) in UInt64(files.filter { $0.kind == kind }.count) }
            return Totals(images: count(.image), videos: count(.video), pdfs: count(.pdf), otherFiles: count(.other),
                          folderBytes: 8_200_000_000, removedFiles: UInt32(state.removed.count),
                          removedBytes: state.removed.reduce(0) { $0 + $1.size })
        }
    }

    /// Ends a pause: the others are back, and what waited for them starts moving with the next step.
    func start() throws {
        state.withLock { state in
            state.paused = false
            for index in state.devices.indices where !state.devices[index].isThis && state.devices[index].id != DemoFixtures.phone {
                state.devices[index].online = true
            }
        }
        emit(.devices)
    }

    /// Disconnects from the others, as the core does: nothing moves, and messages wait.
    func pause() {
        let activity = state.withLock { state -> Activity in
            state.paused = true
            let now = Self.now
            for index in state.devices.indices where !state.devices[index].isThis && state.devices[index].online {
                state.devices[index].online = false
                state.devices[index].lastSeenMs = now
            }
            state.activity = Activity(receiving: Self.still, sending: Self.still, undelivered: state.activity.undelivered)
            return state.activity
        }
        emit(.devices, .activity(activity: activity))
    }

    func isPaused() -> Bool {
        state.withLock { $0.paused }
    }

    func networkChanged() {}
}
