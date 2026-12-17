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
        let toggle = delegate.model.shortcuts.toggleWindow
        menu.addItem(MainMenu.item(
            "Open selfEcho",
            #selector(AppDelegate.showMain),
            toggle?.menuKeyEquivalent ?? "",
            delegate,
            toggle?.cocoaModifiers ?? []
        ))
        let ready = delegate.model.store != nil
        let captureShortcut = delegate.model.shortcuts.captureScreenshot
        let capture = MainMenu.item(
            "Capture screenshot",
            #selector(AppDelegate.captureScreenshot),
            captureShortcut?.menuKeyEquivalent ?? "",
            delegate,
            captureShortcut?.cocoaModifiers ?? []
        )
        capture.isEnabled = ready
        menu.addItem(capture)
        let send = MainMenu.item("Send clipboard", #selector(AppDelegate.sendClipboardToAll), "", delegate)
        send.isEnabled = ready
        menu.addItem(send)
        let folder = MainMenu.item("Open folder", #selector(AppDelegate.openFolder), "", delegate)
        folder.isEnabled = ready
        menu.addItem(folder)
        menu.autoenablesItems = false
    }
}
