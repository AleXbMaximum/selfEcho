import AppKit
import SelfEchoCore
import SelfEchoKit
import SwiftUI

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate, NSMenuItemValidation {
    let options: LaunchOptions
    let model = AppModel()
    private var mainWindow: WindowHost?
    private var settingsWindow: WindowHost?
    private var statusItem: StatusItemController?
    private var edgeLauncher: EdgeLauncher?
    private var launcherKey: String {
        if options.demo { return "DemoMacLaunchers" }
        if let dir = options.dataDir { return "MacLaunchers.\(dir)" }
        return "MacLaunchers"
    }
    private var notifier: Notifier?
    private var networkWatcher: NetworkWatcher?
    private var signalSource: (any DispatchSourceSignal)?
    private var terminationReplied = false

    init(options: LaunchOptions) {
        self.options = options
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.mainMenu = MainMenu.make(delegate: self)
        #if DEBUG
        if let directory = options.snapshotDir {
            Task { await SnapshotRenderer.run(into: directory) }
            return
        }
        #endif
        let atLogin = launchedAtLogin
        handleTerminationSignal()
        statusItem = StatusItemController(delegate: self)
        restoreLaunchers()
        notifier = Notifier(delegate: self)
        model.onReady = { [weak self] store in self?.connect(store) }
        guard atLogin else {
            Task { await model.open(options) }
            showMain()
            return
        }
        Task {
            await model.open(options)
            if model.store == nil { showMain() }
        }
    }

    /// macOS says so only in the event that opened the app, and only while the app is launching.
    private var launchedAtLogin: Bool {
        if options.atLogin { return true }
        let event = NSAppleEventManager.shared().currentAppleEvent
        return event?.eventID == AEEventID(kAEOpenApplication)
            && event?.paramDescriptor(forKeyword: keyAEPropData)?.enumCodeValue == keyAELaunchedAsLogInItem
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        // The edge panel counts as a visible window even when both regular windows are closed.
        showMain()
        return false
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        false
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        guard let core = model.store?.core else { return .terminateNow }
        // `pause` says goodbye to the others; a hung network must not keep the app from quitting.
        Task {
            await Task.detached { core.pause() }.value
            replyToTermination(sender)
        }
        Task {
            try? await Task.sleep(for: .seconds(1))
            replyToTermination(sender)
        }
        return .terminateLater
    }

    private func replyToTermination(_ sender: NSApplication) {
        guard !terminationReplied else { return }
        terminationReplied = true
        sender.reply(toApplicationShouldTerminate: true)
    }

    private func handleTerminationSignal() {
        signal(SIGTERM, SIG_IGN)
        let source = DispatchSource.makeSignalSource(signal: SIGTERM, queue: .main)
        source.setEventHandler {
            NSApp.perform(#selector(NSApplication.terminate(_:)), with: nil, afterDelay: 0)
        }
        source.resume()
        signalSource = source
    }

    private func connect(_ store: SelfEchoStore) {
        store.onAdded = { [weak self] messages in self?.added(messages) }
        networkWatcher = NetworkWatcher(core: store.core)
    }

    private func added(_ messages: [Message]) {
        let fromOthers = messages.filter { !$0.isMine }
        guard !fromOthers.isEmpty, mainWindow?.window.isKeyWindow != true, let store = model.store else { return }
        notifier?.post(fromOthers, store: store)
    }

    var isMainWindowKey: Bool {
        mainWindow?.window.isKeyWindow == true
    }

    @objc func showMain() {
        if let mainWindow {
            mainWindow.present()
            return
        }
        let root = MainWindowRoot(model: model, actions: actions)
        let host = WindowHost(
            title: "selfEcho", size: NSSize(width: 960, height: 720), minSize: NSSize(width: 720, height: 480),
            autosaveName: "Main", content: root
        )
        host.onClose = { [weak self] in
            self?.mainWindow = nil
        }
        mainWindow = host
        host.present()
    }

    @objc func openSettings() {
        showSettings(pairing: false)
    }

    func showSettings(pairing: Bool) {
        if let settingsWindow {
            settingsWindow.present()
            return
        }
        let root = SettingsWindowRoot(model: model, actions: actions, startsInviting: pairing)
        let host = WindowHost(
            title: "Settings", size: NSSize(width: 960, height: 690), minSize: NSSize(width: 860, height: 560),
            autosaveName: "Settings", content: root
        )
        host.window.toolbarStyle = .unifiedCompact
        host.onClose = { [weak self] in
            self?.model.store?.stopInviting()
            self?.settingsWindow = nil
        }
        settingsWindow = host
        host.present()
    }

    private func restoreLaunchers() {
        var next = MacLaunchers()
        if let data = UserDefaults.standard.data(forKey: launcherKey) {
            do {
                let saved = try PropertyListDecoder().decode(MacLaunchers.self, from: data)
                guard !saved.locations.isEmpty, (0...1).contains(saved.anchor.fraction) else {
                    throw CocoaError(.propertyListReadCorrupt)
                }
                next = saved
            } catch {
                model.launcherError = "Could not restore where selfEcho appears. Choose the locations again."
            }
        }
        if !applyLaunchers(next) {
            // The app launches as an accessory. Keep its one working shortcut selectable.
            model.launchers.set(.dock, enabled: false)
        }
    }

    private func applyLaunchers(_ next: MacLaunchers) -> Bool {
        let dock = next.locations.contains(.dock)
        let policy: NSApplication.ActivationPolicy = dock ? .regular : .accessory
        if NSApp.activationPolicy() != policy {
            guard NSApp.setActivationPolicy(policy) else {
                model.launcherError = "macOS could not change whether selfEcho appears in the Dock."
                return false
            }
            // A menu bar app can get a placeholder tile when it becomes a regular app.
            if dock { NSApp.applicationIconImage = NSWorkspace.shared.icon(forFile: Bundle.main.bundlePath) }
            if let settingsWindow { settingsWindow.present() }
        }
        statusItem?.show(next.locations.contains(.menuBar))
        if next.locations.contains(.screenEdge) {
            if edgeLauncher == nil, let statusItem {
                edgeLauncher = EdgeLauncher(delegate: self, anchor: next.anchor, menu: statusItem.makeMenu())
            }
        } else {
            edgeLauncher?.remove()
            edgeLauncher = nil
        }
        model.launchers = next
        return true
    }

    func editLaunchers(_ edit: (inout MacLaunchers) -> Void) {
        var next = model.launchers
        edit(&next)
        do {
            let data = try PropertyListEncoder().encode(next)
            model.launcherError = nil
            if applyLaunchers(next) { UserDefaults.standard.set(data, forKey: launcherKey) }
        } catch {
            model.launcherError = "Could not save where selfEcho appears. \(error.localizedDescription)"
        }
    }

    func moveLauncher(to anchor: EdgeAnchor) {
        editLaunchers { $0.anchor = anchor }
    }

    lazy var actions = MacActions(delegate: self)

    @objc func openFolder() {
        guard let folder = model.store?.settings?.folder else { return }
        NSWorkspace.shared.open(URL(filePath: folder))
    }

    /// Sends to the open conversation, like a paste into the message field.
    @objc func sendClipboard() {
        guard let store = model.store else { return }
        let contents = Pasteboard.read(.general)
        let conversation = store.timeline.conversation
        Task {
            do {
                try await Pasteboard.send(contents, with: store, to: conversation)
            } catch {
                store.report(userMessage(for: error))
            }
        }
    }

    @objc func togglePause() {
        guard let store = model.store else { return }
        let pause = !store.isPaused
        Task {
            do {
                try await store.setPaused(pause)
            } catch {
                store.report(userMessage(for: error))
            }
        }
    }

    @objc func showFilter(_ sender: NSMenuItem) {
        guard let store = model.store else { return }
        model.navigation.search = ""
        showMain()
        Task { await store.show(store.timeline.conversation, filter: MainMenu.filters[sender.tag]) }
    }

    @objc func attachFiles() {
        model.navigation.search = ""
        showMain()
        model.navigation.attachRequest += 1
    }

    func validateMenuItem(_ menuItem: NSMenuItem) -> Bool {
        guard let store = model.store else { return menuItem.action == #selector(showMain) || menuItem.action == #selector(openSettings) }
        switch menuItem.action {
        case #selector(showFilter(_:)):
            menuItem.state = store.timeline.filter == MainMenu.filters[menuItem.tag] ? .on : .off
        case #selector(sendClipboard):
            menuItem.title = Format.sendClipboard(to: store.device(of: store.timeline.conversation)?.name)
        default:
            break
        }
        return true
    }

    @objc func findInMessages() {
        showMain()
        model.navigation.searchFocus += 1
    }
}

/// What the windows ask of the app, without holding it.
@MainActor
final class MacActions {
    private weak var delegate: AppDelegate?

    init(delegate: AppDelegate) {
        self.delegate = delegate
    }

    func setLauncher(_ location: MacLaunchers.Location, enabled: Bool) {
        delegate?.editLaunchers { $0.set(location, enabled: enabled) }
    }

    func addDevice() {
        delegate?.showSettings(pairing: true)
    }

    func openSettings() {
        delegate?.showSettings(pairing: false)
    }

    func openFolder() {
        delegate?.openFolder()
    }

    func reveal(_ path: String) {
        let url = URL(filePath: path)
        guard FileManager.default.fileExists(atPath: path) else {
            delegate?.model.store?.report("\(url.lastPathComponent) is no longer at \(url.deletingLastPathComponent().path).")
            return
        }
        NSWorkspace.shared.activateFileViewerSelecting([url])
    }

    func copy(_ text: String) {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
    }

    /// Opens the file picker over the main window and sends what the user picks to the open
    /// conversation.
    func attach(onError: @escaping @MainActor (String) -> Void) {
        guard let window = NSApp.windows.first(where: { $0.identifier == WindowHost.mainIdentifier }),
              let store = delegate?.model.store else { return }
        let conversation = store.timeline.conversation
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = true
        panel.canChooseDirectories = false
        panel.prompt = "Send"
        panel.message = "Choose files to send to \(Format.recipient(store.device(of: conversation)?.name))."
        panel.beginSheetModal(for: window) { response in
            guard response == .OK else { return }
            let urls = panel.urls
            Task { @MainActor in
                do {
                    try await store.sendFiles(urls, to: conversation)
                } catch {
                    onError(userMessage(for: error))
                }
            }
        }
    }

    /// Sends messages again to `target`, oldest first, and says how it went.
    func forward(_ ids: [String], to target: Conversation) {
        guard let store = delegate?.model.store, !ids.isEmpty else { return }
        let name = store.device(of: target)?.name
        for (index, id) in ids.enumerated() {
            do {
                try store.forward(id, to: target)
            } catch {
                fail(sent: index, of: ids.count, .messages, to: name, error)
                return
            }
        }
        confirm(Format.sent(ids.count, of: ids.count, .messages, to: name))
    }

    /// Sends files dropped on a conversation's entry in the sidebar, and says how it went.
    func send(_ urls: [URL], to target: Conversation) {
        guard let store = delegate?.model.store, !urls.isEmpty else {
            note(Notice(text: "Only files can be dropped here.", isError: true))
            return
        }
        let name = store.device(of: target)?.name
        Task {
            for (index, url) in urls.enumerated() {
                do {
                    try await store.sendFile(url, to: target)
                } catch {
                    fail(sent: index, of: urls.count, .files, to: name, error)
                    return
                }
            }
            confirm(Format.sent(urls.count, of: urls.count, .files, to: name))
        }
    }

    func report(_ text: String) {
        note(Notice(text: text, isError: true))
    }

    private func confirm(_ text: String) {
        note(Notice(text: text, isError: false))
    }

    /// The error's own words, after what was sent before it.
    private func fail(sent: Int, of total: Int, _ what: Format.Sent, to name: String?, _ error: any Error) {
        let reason = userMessage(for: error)
        let text = sent == 0 ? reason : "\(Format.sent(sent, of: total, what, to: name)). \(reason)"
        note(Notice(text: text, isError: true))
    }

    private func note(_ notice: Notice) {
        delegate?.model.navigation.notice = notice
    }
}
