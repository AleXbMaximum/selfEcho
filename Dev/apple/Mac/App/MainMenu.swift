import AppKit
import SelfEchoCore
import SelfEchoKit

/// The menu bar while a window is open.
@MainActor
enum MainMenu {
    /// The View menu's items, by their tags.
    static let filters: [Filter] = [.everything, .images, .videos, .pdfs, .otherFiles]

    /// The menu bar, and its items for the actions that have a global shortcut, which show
    /// whatever shortcut is set.
    static func make(delegate: AppDelegate) -> (bar: NSMenu, shortcutItems: [ShortcutAction: NSMenuItem]) {
        let main = NSMenu()

        let app = NSMenu(title: "selfEcho")
        app.addItem(withTitle: "About selfEcho", action: #selector(NSApplication.orderFrontStandardAboutPanel(_:)), keyEquivalent: "")
        app.addItem(.separator())
        app.addItem(item("Settings…", #selector(AppDelegate.openSettings), ",", delegate))
        app.addItem(.separator())
        app.addItem(withTitle: "Hide selfEcho", action: #selector(NSApplication.hide(_:)), keyEquivalent: "h")
        let others = app.addItem(withTitle: "Hide Others", action: #selector(NSApplication.hideOtherApplications(_:)), keyEquivalent: "h")
        others.keyEquivalentModifierMask = [.command, .option]
        app.addItem(withTitle: "Show All", action: #selector(NSApplication.unhideAllApplications(_:)), keyEquivalent: "")
        app.addItem(.separator())
        app.addItem(withTitle: "Quit selfEcho", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        add(app, to: main)

        let file = NSMenu(title: "File")
        let capture = item("Capture screenshot", #selector(AppDelegate.captureScreenshot), "", delegate, [])
        file.addItem(capture)
        file.addItem(item("Send files…", #selector(AppDelegate.attachFiles), "o", delegate))
        file.addItem(item("Send clipboard", #selector(AppDelegate.sendClipboard), "v", delegate, [.command, .option]))
        file.addItem(item("Open folder", #selector(AppDelegate.openFolder), "", delegate))
        file.addItem(.separator())
        file.addItem(withTitle: "Close", action: #selector(NSWindow.performClose(_:)), keyEquivalent: "w")
        add(file, to: main)

        let edit = NSMenu(title: "Edit")
        edit.addItem(withTitle: "Undo", action: Selector(("undo:")), keyEquivalent: "z")
        let redo = edit.addItem(withTitle: "Redo", action: Selector(("redo:")), keyEquivalent: "z")
        redo.keyEquivalentModifierMask = [.command, .shift]
        edit.addItem(.separator())
        edit.addItem(withTitle: "Cut", action: #selector(NSText.cut(_:)), keyEquivalent: "x")
        edit.addItem(withTitle: "Copy", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
        edit.addItem(withTitle: "Paste", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
        edit.addItem(withTitle: "Select All", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")
        edit.addItem(.separator())
        edit.addItem(item("Find", #selector(AppDelegate.findInMessages), "f", delegate))
        add(edit, to: main)

        let view = NSMenu(title: "View")
        for (index, filter) in filters.enumerated() {
            let entry = item(Format.filterName(filter), #selector(AppDelegate.showFilter(_:)), "\(index + 1)", delegate)
            entry.tag = index
            view.addItem(entry)
        }
        add(view, to: main)

        let window = NSMenu(title: "Window")
        window.addItem(withTitle: "Minimize", action: #selector(NSWindow.performMiniaturize(_:)), keyEquivalent: "m")
        window.addItem(withTitle: "Zoom", action: #selector(NSWindow.performZoom(_:)), keyEquivalent: "")
        window.addItem(.separator())
        let open = item("selfEcho", #selector(AppDelegate.showMain), "", delegate, [])
        window.addItem(open)
        add(window, to: main)
        NSApp.windowsMenu = window
        return (main, [.toggleWindow: open, .captureScreenshot: capture])
    }

    static func item(
        _ title: String, _ action: Selector, _ key: String, _ target: AnyObject,
        _ modifiers: NSEvent.ModifierFlags = .command
    ) -> NSMenuItem {
        let item = NSMenuItem(title: title, action: action, keyEquivalent: key)
        item.target = target
        item.keyEquivalentModifierMask = modifiers
        return item
    }

    private static func add(_ menu: NSMenu, to main: NSMenu) {
        let holder = NSMenuItem(title: menu.title, action: nil, keyEquivalent: "")
        holder.submenu = menu
        main.addItem(holder)
    }
}

extension NSMenuItem {
    @MainActor func show(_ shortcut: ShortcutKey?) {
        keyEquivalent = shortcut?.menuKeyEquivalent ?? ""
        keyEquivalentModifierMask = shortcut?.cocoaModifiers ?? []
    }
}
