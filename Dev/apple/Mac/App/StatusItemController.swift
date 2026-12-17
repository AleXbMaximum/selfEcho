import AppKit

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
        menu.addItem(MainMenu.item("Open selfEcho", #selector(AppDelegate.showMain), "l", delegate, [.command, .option]))
        let ready = delegate.model.store != nil
        let send = MainMenu.item("Send clipboard", #selector(AppDelegate.sendClipboardToAll), "", delegate)
        send.isEnabled = ready
        menu.addItem(send)
        let folder = MainMenu.item("Open folder", #selector(AppDelegate.openFolder), "", delegate)
        folder.isEnabled = ready
        menu.addItem(folder)
        menu.autoenablesItems = false
    }
}
