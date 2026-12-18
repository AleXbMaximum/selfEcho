import AppKit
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
        let open = MainMenu.item("Open selfEcho", #selector(AppDelegate.showMain), "", delegate, [])
        open.show(delegate.model.shortcuts[.toggleWindow])
        menu.addItem(open)
        let ready = delegate.model.store != nil
        let capture = MainMenu.item("Capture screenshot", #selector(AppDelegate.captureScreenshot), "", delegate, [])
        capture.show(delegate.model.shortcuts[.captureScreenshot])
        capture.isEnabled = ready
        menu.addItem(capture)
        let send = MainMenu.item("Send clipboard to everyone", #selector(AppDelegate.sendClipboardToAll), "", delegate)
        send.isEnabled = ready
        menu.addItem(send)
        let folder = MainMenu.item("Open folder", #selector(AppDelegate.openFolder), "", delegate)
        folder.isEnabled = ready
        menu.addItem(folder)
        menu.autoenablesItems = false
    }
}
