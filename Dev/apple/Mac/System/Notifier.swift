import AppKit
import Combine
import SelfEchoCore
import SelfEchoKit
@preconcurrency import UserNotifications

/// Notifications for messages from the other devices while the main window is not in front.
/// Permission is asked when the first such message arrives, not at launch.
@MainActor
final class Notifier: NSObject, UNUserNotificationCenterDelegate {
    private static let fileCategory = "file"
    private static let showAction = "show"

    private weak var delegate: AppDelegate?
    private var asked = false
    private var pending = Set<String>()
    private var expirations: AnyCancellable?

    init(delegate: AppDelegate) {
        self.delegate = delegate
        super.init()
        let center = UNUserNotificationCenter.current()
        center.delegate = self
        let show = UNNotificationAction(identifier: Self.showAction, title: "Show", options: [.foreground])
        center.setNotificationCategories([
            UNNotificationCategory(identifier: Self.fileCategory, actions: [show], intentIdentifiers: []),
        ])
    }

    func follow(_ store: SelfEchoStore) {
        expirations = store.expirations.sink { [weak self] ids in
            self?.pending.subtract(ids)
            Self.remove(Array(ids))
        }
    }

    private static func remove(_ ids: [String]) {
        let center = UNUserNotificationCenter.current()
        center.removePendingNotificationRequests(withIdentifiers: ids)
        center.removeDeliveredNotifications(withIdentifiers: ids)
    }

    func post(_ messages: [Message], store: SelfEchoStore) {
        let requests = messages.map(Self.request)
        let ids = requests.map(\.identifier)
        pending.formUnion(ids)
        Task {
            defer { pending.subtract(ids) }
            let center = UNUserNotificationCenter.current()
            do {
                if !asked {
                    asked = true
                    guard try await center.requestAuthorization(options: [.alert, .badge]) else { return }
                } else if await center.notificationSettings().authorizationStatus != .authorized {
                    return
                }
                for request in requests where pending.contains(request.identifier) {
                    try await center.add(request)
                    if !pending.contains(request.identifier) { Self.remove([request.identifier]) }
                }
            } catch let error as UNError where error.code == .notificationsNotAllowed {
                // The user turned them off, which is not a problem to report.
            } catch {
                store.report("Could not show a notification. \(userMessage(for: error))")
            }
        }
    }

    private static func request(for message: Message) -> UNNotificationRequest {
        let content = UNMutableNotificationContent()
        content.title = message.fromName
        content.subtitle = Format.directMark(message).map { $0.prefix(1).uppercased() + $0.dropFirst() } ?? ""
        content.threadIdentifier = message.from
        content.userInfo = ["message": message.id]
        switch message.content {
        case .text(let text):
            content.body = text
        case .file(let file):
            content.userInfo["hash"] = file.hash
            content.categoryIdentifier = fileCategory
            if let image = file.image {
                let lines = image.text?.split(whereSeparator: \.isNewline).count ?? 0
                content.body = lines == 0 ? "1 image" : "1 image with \(lines) \(lines == 1 ? "line" : "lines") of text"
            } else if let video = file.video {
                content.body = "1 video, \(Format.clock(ms: video.durationMs))"
            } else {
                content.body = "\(file.name), \(Format.size(file.size))"
            }
        }
        return UNNotificationRequest(identifier: message.id, content: content, trigger: nil)
    }

    nonisolated func userNotificationCenter(
        _ center: UNUserNotificationCenter, willPresent notification: UNNotification
    ) async -> UNNotificationPresentationOptions {
        [.banner, .list]
    }

    nonisolated func userNotificationCenter(
        _ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse
    ) async {
        let action = response.actionIdentifier
        let hash = response.notification.request.content.userInfo["hash"] as? String
        await open(action: action, hash: hash)
    }

    private func open(action: String, hash: String?) {
        guard let delegate else { return }
        if action == Self.showAction, let hash, let path = Self.path(of: hash, in: delegate.model.store) {
            delegate.actions.reveal(path)
        } else {
            delegate.showMain()
        }
    }

    /// Where the file is now; it may have arrived since the notification.
    private static func path(of hash: String, in store: SelfEchoStore?) -> String? {
        for message in store?.timeline.messages.reversed() ?? [] {
            if case .file(let file) = message.content, file.hash == hash, case .yes(let path) = file.here {
                return path
            }
        }
        return nil
    }
}
