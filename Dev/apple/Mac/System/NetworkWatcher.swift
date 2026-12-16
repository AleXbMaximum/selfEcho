import AppKit
import SelfEchoCore
import Network
import Synchronization

/// Tells the core when the network changes or the Mac wakes, so it looks for the others at once.
@MainActor
final class NetworkWatcher {
    private let monitor = NWPathMonitor()
    private var wakeObserver: (any NSObjectProtocol)?

    init(core: any SelfEchoProtocol) {
        let seenFirst = SeenFirst()
        monitor.pathUpdateHandler = { @Sendable _ in
            // The first update only reports the path as it was at start.
            if seenFirst.take() { core.networkChanged() }
        }
        monitor.start(queue: DispatchQueue(label: "selfEcho.network"))
        wakeObserver = NSWorkspace.shared.notificationCenter.addObserver(
            forName: NSWorkspace.didWakeNotification, object: nil, queue: nil
        ) { @Sendable _ in
            core.networkChanged()
        }
    }

    isolated deinit {
        monitor.cancel()
        if let wakeObserver { NSWorkspace.shared.notificationCenter.removeObserver(wakeObserver) }
    }
}

private final class SeenFirst: Sendable {
    private let seen = Mutex(false)

    /// False the first time, true after.
    func take() -> Bool {
        seen.withLock { seen in
            defer { seen = true }
            return seen
        }
    }
}
