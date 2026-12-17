import Foundation
import SelfEchoCore
import SelfEchoKit
import Observation
import SystemConfiguration

/// What the main window shows besides the open conversation, which the store's timeline holds.
/// It outlives the window so reopening returns to the same place.
@MainActor
@Observable
final class MainNavigation {
    var search = ""
    /// Bumped to put the cursor in the message field.
    var composerFocus = 0
    /// Bumped to put the cursor in the search field.
    var searchFocus = 0
    /// Bumped to open the file picker from the menu.
    var attachRequest = 0
    /// Messages chosen together in the timeline.
    var selection = MessageSelection()
}

/// Opens the core once and holds the store every window and the menu bar item share.
@MainActor
@Observable
final class AppModel {
    enum Phase {
        case opening
        case ready(SelfEchoStore)
        case failed(String)
    }

    private(set) var phase: Phase = .opening
    let navigation = MainNavigation()
    var launchers = MacLaunchers()
    var launcherError: String?
    var shortcuts = ShortcutPreferences.defaults
    /// Why a shortcut is not set as chosen, by action.
    var shortcutErrors: [ShortcutAction: String] = [:]
    /// Why the shortcuts were not read or saved, or do not work at all.
    var shortcutsError: String?
    var screenshotSettings = ScreenshotSettings()
    var screenshotSettingsError: String?
    /// The image messages whose text is being found.
    var recognizing: Set<String> = []
    /// Called once the store exists, before it reads anything or applies an event.
    @ObservationIgnored var onReady: ((SelfEchoStore) -> Void)?

    var store: SelfEchoStore? {
        if case .ready(let store) = phase { return store }
        return nil
    }

    func open(_ options: LaunchOptions) async {
        let relay = EventRelay()
        do {
            let core = try await makeCore(options, relay: relay)
            let store = SelfEchoStore(core: core, relay: relay)
            onReady?(store)
            phase = .ready(store)
            await store.begin()
        } catch {
            phase = .failed("selfEcho could not start. \(describe(error))")
        }
    }

    private func makeCore(_ options: LaunchOptions, relay: EventRelay) async throws -> any SelfEchoProtocol {
        #if DEBUG
        if options.demo {
            return await DemoCore.make(listener: relay, alone: false, folder: options.resolvedFolder.path, plays: true)
        }
        #endif
        let dataDir = options.resolvedDataDir
        let folder = options.resolvedFolder
        let name = try options.name ?? Self.computerName()
        let setup = Setup(dataDir: dataDir.path, folder: folder.path, name: name, platform: .mac)
        // Off the main thread: on an external disk this waits for the user to answer macOS.
        return try await Task.detached {
            try FileManager.default.createDirectory(at: dataDir, withIntermediateDirectories: true)
            let core = try SelfEcho.open(setup: setup, listener: relay)
            try core.start()
            return core
        }.value
    }

    private static func computerName() throws -> String {
        guard let name = SCDynamicStoreCopyComputerName(nil, nil) as String?, !name.isEmpty else {
            throw CocoaError(.featureUnsupported, userInfo: [
                NSLocalizedDescriptionKey: "This Mac has no computer name. Set one in System Settings, General, About.",
            ])
        }
        return name
    }

    private func describe(_ error: any Error) -> String {
        if error is SelfEchoError || error is CocoaError { return userMessage(for: error) }
        return String(describing: error)
    }
}
