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
    private let preferences: DevicePreferences
    private var hotKeys: GlobalHotKeys?
    /// The main menu's items for the actions that have a global shortcut.
    private var shortcutItems: [ShortcutAction: NSMenuItem] = [:]
    private(set) lazy var screenshots = ScreenshotCoordinator(
        model: model, preferences: preferences, showMain: { [weak self] in self?.showMain() }
    )
    private var notifier: Notifier?
    private var networkWatcher: NetworkWatcher?
    private var signalSource: (any DispatchSourceSignal)?
    private var terminationReplied = false

    init(options: LaunchOptions) {
        self.options = options
        preferences = DevicePreferences(options: options)
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        let menu = MainMenu.make(delegate: self)
        NSApp.mainMenu = menu.bar
        shortcutItems = menu.shortcutItems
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
        restoreShortcuts()
        screenshots.restoreSettings()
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
        notifier?.follow(store)
        store.onAdded = { [weak self] messages in self?.added(messages) }
        store.onImageReady = { [weak self] id in self?.screenshots.queueImage(id, pasted: false) }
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
            model.navigation.composerFocus += 1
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

    @objc func toggleMain() {
        if let mainWindow, mainWindow.window.isVisible, NSApp.isActive, mainWindow.window.isKeyWindow {
            mainWindow.window.orderOut(nil)
            if settingsWindow == nil {
                NSApp.hide(nil)
            }
            return
        }
        showMain()
    }

    private func restoreShortcuts() {
        do {
            hotKeys = try GlobalHotKeys { [weak self] action in
                switch action {
                case .toggleWindow: self?.toggleMain()
                case .captureScreenshot: self?.captureScreenshot()
                }
            }
        } catch {
            model.shortcutsError = userMessage(for: error)
        }
        do {
            if let saved = try preferences.load(.shortcuts) {
                model.shortcuts = try saved.validated()
            }
        } catch {
            model.shortcutsError = "The saved shortcuts could not be used, so the defaults are back. \(userMessage(for: error))"
        }
        model.shortcutErrors = hotKeys?.apply(model.shortcuts) ?? [:]
        showShortcutsInMenus()
    }

    func setShortcut(_ action: ShortcutAction, to key: ShortcutKey?) {
        do {
            apply(try model.shortcuts.setting(action, to: key))
        } catch {
            model.shortcutErrors[action] = error.reason
        }
    }

    func resetShortcuts() {
        apply(.defaults)
    }

    /// A shortcut macOS refuses leaves every shortcut as it was.
    private func apply(_ next: ShortcutPreferences) {
        if let hotKeys {
            let errors = hotKeys.apply(next)
            guard errors.isEmpty else {
                model.shortcutErrors = hotKeys.apply(model.shortcuts).merging(errors) { _, refused in refused }
                return
            }
        }
        model.shortcuts = next
        model.shortcutErrors = [:]
        showShortcutsInMenus()
        do {
            try preferences.save(next, as: .shortcuts)
            model.shortcutsError = nil
        } catch {
            model.shortcutsError = "Could not save the shortcuts. \(error.localizedDescription)"
        }
    }

    private func showShortcutsInMenus() {
        for (action, item) in shortcutItems {
            item.show(model.shortcuts[action])
        }
    }

    /// The Settings window records a combination selfEcho itself uses only while its shortcuts
    /// are off.
    func setRecordingShortcut(_ recording: Bool) {
        guard let hotKeys else { return }
        if recording {
            hotKeys.suspend()
        } else {
            model.shortcutErrors = hotKeys.resume()
        }
    }

    @objc func captureScreenshot() {
        screenshots.capture()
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
        do {
            if let saved = try preferences.load(.launchers) {
                guard !saved.locations.isEmpty, (0...1).contains(saved.anchor.fraction) else {
                    throw CocoaError(.propertyListReadCorrupt)
                }
                next = saved
            }
        } catch {
            model.launcherError = "Could not restore where selfEcho appears. Choose the locations again."
        }
        if !applyLaunchers(next) {
            // The app launches as an accessory, so without the Dock it still needs a way in.
            var reachable = next
            if reachable.locations == [.dock] { reachable.set(.menuBar, enabled: true) }
            reachable.set(.dock, enabled: false)
            _ = applyLaunchers(reachable)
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
        model.launcherError = nil
        guard applyLaunchers(next) else { return }
        do {
            try preferences.save(next, as: .launchers)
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
        sendContents(to: store.timeline.conversation)
    }

    @objc func sendClipboardToAll() { sendContents(to: .all) }

    /// Text views handle Copy first through the normal responder chain.
    private var selectedAttachments: AttachmentCopy? {
        guard NSApp.keyWindow === mainWindow?.window, let store = model.store,
              model.navigation.search.isEmpty, !model.navigation.selection.isEmpty else { return nil }
        return AttachmentCopy.preferred(for: store.timeline.messages.filter { model.navigation.selection.contains($0.id) })
    }

    @objc func copy(_ sender: Any?) {
        if let selectedAttachments { actions.copyAttachment(selectedAttachments) }
    }

    private func sendContents(to conversation: Conversation) {
        let contents = Pasteboard.read(.general)
        Task {
            do {
                try await sendPasteboard(contents, to: conversation)
            } catch {
                actions.report(userMessage(for: error))
            }
        }
    }

    /// Sends what a paste or the clipboard holds, and finds the text in a pasted image when the
    /// screenshot settings ask for it.
    func sendPasteboard(_ contents: PasteboardContents, to conversation: Conversation) async throws {
        guard let store = model.store else { return }
        try await Pasteboard.send(contents, with: store, to: conversation) { id in
            screenshots.queueImage(id, pasted: true)
        }
    }

    func togglePause() {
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
        case #selector(NSText.copy(_:)):
            return selectedAttachments != nil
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

    func togglePause() { delegate?.togglePause() }

    func captureScreenshot() { delegate?.captureScreenshot() }

    func setShortcut(_ action: ShortcutAction, to key: ShortcutKey?) {
        delegate?.setShortcut(action, to: key)
    }

    func resetShortcuts() {
        delegate?.resetShortcuts()
    }

    func setRecordingShortcut(_ recording: Bool) {
        delegate?.setRecordingShortcut(recording)
    }

    func updateScreenshotSettings(_ edit: (inout ScreenshotSettings) throws -> Void) {
        delegate?.screenshots.updateSettings(edit)
    }

    func recognizeText(_ message: Message) {
        delegate?.screenshots.recognize(message)
    }

    func isRecognizing(_ messageID: String) -> Bool {
        delegate?.model.store?.recognizing.contains(messageID) == true
    }

    func sendText(_ text: String, to conversation: Conversation) {
        delegate?.screenshots.sendText(text, to: conversation)
    }

    func sendPasteboard(_ contents: PasteboardContents, to conversation: Conversation) async throws {
        try await delegate?.sendPasteboard(contents, to: conversation)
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

    func openFile(_ id: String) {
        guard let store = delegate?.model.store else { return }
        Task {
            do {
                let url = try await store.original(id)
                _ = try await NSWorkspace.shared.open(url, configuration: .init())
            } catch { store.report(userMessage(for: error)) }
        }
    }

    func saveAs(_ id: String) {
        guard let store = delegate?.model.store else { return }
        Task {
            do {
                let original = try await store.original(id)
                let panel = NSSavePanel()
                panel.title = "Save a new copy"
                panel.nameFieldStringValue = original.lastPathComponent
                panel.canCreateDirectories = true
                guard await panel.begin() == .OK, let destination = panel.url else { return }
                let current = try await store.original(id)
                guard current == original else {
                    store.report("The file changed. Choose Save As again.")
                    return
                }
                try await Task.detached {
                    try FileManager.default.copyItem(at: current, to: destination)
                }.value
            } catch { store.report("Could not save a new copy. \(userMessage(for: error))") }
        }
    }

    func copyAttachment(_ copy: AttachmentCopy) {
        guard let store = delegate?.model.store else { return }
        Task {
            do {
                try await copy.write(to: .general, reading: store.message)
            } catch {
                store.report(userMessage(for: error))
            }
        }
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

    /// Forwards the selection oldest first.
    func forward(_ ids: [String], to target: Conversation) {
        guard let store = delegate?.model.store, !ids.isEmpty else { return }
        let name = store.device(of: target)?.name
        Task {
            for (index, id) in ids.enumerated() {
                do {
                    try await store.forward(id, to: target)
                } catch {
                    fail(sent: index, of: ids.count, .messages, to: name, error)
                    return
                }
            }
        }
    }

    func drop(_ providers: [NSItemProvider], to conversation: Conversation) {
        DroppedFiles.load(providers) { result in
            switch result {
            case .success(let urls): self.send(urls, to: conversation)
            case .failure(let error): self.report(error.localizedDescription)
            }
        }
    }

    func confirmSend(_ what: String, to target: Conversation) -> Bool {
        guard let store = delegate?.model.store else { return false }
        let recipient: String
        switch target {
        case .all: recipient = "everyone"
        case .with(let id):
            guard let device = store.device(of: target) else {
                report("That device is no longer in the group.")
                return false
            }
            recipient = "\(device.name) · \(id.prefix(8))"
        }
        let alert = NSAlert()
        alert.messageText = "Send \(what) to \(recipient)?"
        alert.informativeText = "This sends the attachment immediately. Your typed draft stays in the conversation."
        alert.addButton(withTitle: "Cancel")
        alert.addButton(withTitle: "Send")
        return alert.runModal() == .alertSecondButtonReturn
    }

    func send(_ urls: [URL], to target: Conversation) {
        guard let store = delegate?.model.store, !urls.isEmpty else {
            report("Only files can be dropped here.")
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
        }
    }

    func report(_ text: String) {
        delegate?.model.store?.report(text)
        delegate?.showMain()
    }

    /// The error's own words, after what was sent before it.
    private func fail(sent: Int, of total: Int, _ what: Format.Sent, to name: String?, _ error: any Error) {
        let reason = userMessage(for: error)
        let text = sent == 0 ? reason : "\(Format.sent(sent, of: total, what, to: name)). \(reason)"
        report(text)
    }
}
