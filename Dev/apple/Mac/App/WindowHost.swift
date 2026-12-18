import AppKit
import SwiftUI

/// One window whose SwiftUI views live only while it is open.
@MainActor
final class WindowHost: NSObject, NSWindowDelegate {
    static let mainIdentifier = NSUserInterfaceItemIdentifier("main")

    let window: NSWindow
    var onClose: (() -> Void)?

    /// `autosaveName` keeps the window's frame between launches; `nil` keeps nothing.
    init(title: String, size: NSSize, minSize: NSSize, autosaveName: String?, content: some View) {
        let hosting = NSHostingController(rootView: content
            .background { WindowMaterial().ignoresSafeArea() })
        hosting.sizingOptions = []
        // Lets `.toolbar`, `.searchable` and `.navigationTitle` reach this AppKit window.
        hosting.sceneBridgingOptions = [.toolbars, .title]
        window = NSWindow(
            contentRect: NSRect(origin: .zero, size: size),
            styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
            backing: .buffered, defer: true
        )
        super.init()
        // Set before the content, so a `.navigationTitle` from SwiftUI replaces it rather than the reverse.
        window.title = title
        window.isOpaque = false
        window.backgroundColor = .clear
        window.titlebarAppearsTransparent = true
        window.titlebarSeparatorStyle = .none
        window.contentViewController = hosting
        window.contentMinSize = minSize
        window.setContentSize(size)
        window.isReleasedWhenClosed = false
        window.toolbarStyle = .unifiedCompact
        if autosaveName == "Main" { window.identifier = Self.mainIdentifier }
        if let autosaveName {
            if !window.setFrameUsingName(autosaveName) { window.center() }
            window.setFrameAutosaveName(autosaveName)
        } else {
            window.center()
        }
        window.delegate = self
    }

    func present() {
        if window.isMiniaturized { window.deminiaturize(nil) }
        window.makeKeyAndOrderFront(nil)
        NSApp.activate()
    }

    func windowWillClose(_ notification: Notification) {
        // Dropping the controller releases every view; the window itself goes with this host.
        window.contentViewController = nil
        window.delegate = nil
        onClose?()
    }
}
