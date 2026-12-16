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
        var paused = false
        var nextID = 0
    }

    private let listener: any Listener
    private let state: Mutex<State>
    private let scratch: URL

    init(listener: any Listener, alone: Bool, folder: String) {
        self.listener = listener
        let now = Int64(Date().timeIntervalSince1970 * 1000)
        scratch = FileManager.default.temporaryDirectory.appending(path: "SelfEchoDemo")
        try? FileManager.default.createDirectory(at: scratch, withIntermediateDirectories: true)
        let settings = DeviceSettings(name: "MacBook Pro", folder: folder, saveFiles: true, saveLimit: nil,
                                      fileDays: 30, folderLimit: 20_000_000_000, messageDays: 365)
        let day: Int64 = 24 * 3600 * 1000
        state = Mutex(State(
            devices: DemoFixtures.devices(alone: alone, now: now),
            messages: alone ? [] : DemoFixtures.messages(now: now, folder: folder, scratch: scratch),
            settings: settings,
            removed: alone ? [] : [
                RemovedFile(hash: "r1", name: "sweep_5MHz.mat", size: 640_000_000, deletesAtMs: now + 3 * day),
                RemovedFile(hash: "r2", name: "phantom_scan_03.zip", size: 420_000_000, deletesAtMs: now + 5 * day),
                RemovedFile(hash: "r3", name: "notes_1102.pdf", size: 40_000_000, deletesAtMs: now + 6 * day),
            ],
            nearby: [Nearby(id: "d-imac", name: "Studio iMac", isInviting: true)]
        ))
    }

    private func emit(_ events: Event...) {
        for event in events { listener.onEvent(event: event) }
    }

    private static var now: Int64 { Int64(Date().timeIntervalSince1970 * 1000) }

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
        let message = try state.withLock { state in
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
            return message
        }
        emit(.added(messages: [message]))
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
            image = ImageInfo(width: preview.width, height: preview.height, preview: preview.bytes, text: nil)
        case .video(let preview):
            video = VideoInfo(width: preview.width, height: preview.height, durationMs: preview.durationMs,
                              poster: preview.poster)
        case nil:
            break
        }
        // Only the core knows the kinds that are not told by a preview.
        let kind: FileKind = image != nil ? .image : video != nil ? .video : .other
        let card = FileCard(hash: "h-\(UUID().uuidString)", name: URL(filePath: path).lastPathComponent, size: size,
                            kind: kind, image: image, video: video, here: .yes(path: path), holders: [], canGet: false)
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
        let undelivered = state.withLock { $0.messages.filter { $0.isMine && !$0.waitingFor.isEmpty }.count }
        let idle = Flow(files: 0, doneBytes: 0, totalBytes: 0)
        return Activity(receiving: idle, sending: idle, undelivered: UInt64(undelivered))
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

    func setKept(message: String, kept: Bool) throws {
        let changed = state.withLock { state -> Message? in
            guard let index = state.messages.firstIndex(where: { $0.id == message }) else { return nil }
            state.messages[index].kept = kept
            return state.messages[index]
        }
        guard let changed else { throw SelfEchoError.NotFound(message: "That message is no longer here.") }
        emit(.changed(messages: [changed]))
    }

    func removedFiles() throws -> [RemovedFile] {
        state.withLock { $0.removed }
    }

    func putBack(hash: String) throws {
        state.withLock { $0.removed.removeAll { $0.hash == hash } }
        emit(.totals)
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
        let device = Device(id: "d-imac", name: name, platform: .mac, isThis: false, online: true, behind: 0, lastSeenMs: Self.now)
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

    func start() throws {
        state.withLock { $0.paused = false }
        emit(.devices)
    }

    func pause() {
        state.withLock { $0.paused = true }
    }

    func isPaused() -> Bool {
        state.withLock { $0.paused }
    }

    func networkChanged() {}
}
