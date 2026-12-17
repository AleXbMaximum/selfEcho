import AppKit
import SelfEchoCore
import SelfEchoKit

/// The menu bar item. Its menu is built when it opens, so nothing runs while it is closed.
@MainActor
final class StatusItemController: NSObject, NSMenuDelegate {
    private let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
    private weak var delegate: AppDelegate?

    init(delegate: AppDelegate) {
        self.delegate = delegate
        super.init()
        item.button?.image = NSImage(named: "SelfEchoMenu")
        item.button?.setAccessibilityLabel("selfEcho")
        item.menu = makeMenu()
    }

    func show(_ visible: Bool) {
        item.isVisible = visible
    }

    func makeMenu() -> NSMenu {
        let menu = NSMenu()
        menu.delegate = self
        return menu
    }

    func menuNeedsUpdate(_ menu: NSMenu) {
        guard let delegate else { return }
        menu.removeAllItems()
        let store = delegate.model.store
        for line in Self.statusLines(store) {
            let entry = NSMenuItem(title: line, action: nil, keyEquivalent: "")
            entry.isEnabled = false
            menu.addItem(entry)
        }
        menu.addItem(.separator())
        menu.addItem(MainMenu.item("Open selfEcho", #selector(AppDelegate.showMain), "l", delegate, [.command, .option]))
        let ready = store != nil
        let send = MainMenu.item(
            store.map { Format.sendClipboard(to: $0.device(of: $0.timeline.conversation)?.name) } ?? "Send clipboard",
            #selector(AppDelegate.sendClipboard), "v", delegate, [.command, .option]
        )
        send.isEnabled = ready
        menu.addItem(send)
        let folder = MainMenu.item("Open folder", #selector(AppDelegate.openFolder), "", delegate)
        folder.isEnabled = ready
        menu.addItem(folder)
        menu.addItem(.separator())
        let pause = MainMenu.item(
            store?.isPaused == true ? "Resume receiving" : "Pause receiving",
            #selector(AppDelegate.togglePause), "", delegate
        )
        pause.isEnabled = ready
        menu.addItem(pause)
        menu.addItem(MainMenu.item("Settings…", #selector(AppDelegate.openSettings), ",", delegate))
        menu.addItem(.separator())
        menu.addItem(NSMenuItem(title: "Quit selfEcho", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q"))
        menu.autoenablesItems = false
    }

    static func statusLines(_ store: SelfEchoStore?) -> [String] {
        guard let store else { return ["Starting…"] }
        if store.isPaused { return ["Paused. Messages you send go out when you resume."] }
        let others = store.otherDevices
        guard !others.isEmpty else { return ["No other devices yet"] }
        return others.map { device in
            let status = Format.deviceStatus(device)
            return "\(device.name) \(status.prefix(1).lowercased() + status.dropFirst())"
        }
    }
}
