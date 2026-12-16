import AppKit
import SelfEchoCore
import SelfEchoKit
import SwiftUI

/// `--snapshot <dir>`: shows the real windows with the demo core and captures them to PNG files,
/// light and dark, at the normal and the smallest width, then quits. Debug builds only. Capturing
/// needs the Screen Recording permission of whatever launched the app.
@MainActor
enum SnapshotRenderer {
    static func run(into directory: String) async {
        let folder = URL(filePath: (directory as NSString).expandingTildeInPath)
        do {
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        } catch {
            print("Could not create \(folder.path): \(error)")
            exit(1)
        }
        guard let delegate = NSApp.delegate as? AppDelegate else { exit(1) }
        NSApp.setActivationPolicy(.regular)
        let full = await store(alone: false)
        let alone = await store(alone: true)
        let actions = delegate.actions

        let scenes: [(String, SelfEchoStore, MainSection)] = [
            ("chat", full, .chat), ("images", full, .images), ("files", full, .files), ("first-run", alone, .chat),
        ]
        for appearance in [NSAppearance.Name.aqua, .darkAqua] {
            let suffix = appearance == .aqua ? "light" : "dark"
            for (name, store, section) in scenes {
                for width in [960, 720] {
                    let navigation = MainNavigation()
                    navigation.section = section
                    let view = MainView(store: store, navigation: navigation, actions: actions)
                    await render(view, size: NSSize(width: width, height: 720), appearance: appearance,
                                 to: folder.appending(path: "\(name)-\(width)-\(suffix).png"))
                }
            }
            let search = MainNavigation()
            search.search = "pitch"
            await render(MainView(store: full, navigation: search, actions: actions), size: NSSize(width: 960, height: 720),
                         appearance: appearance, to: folder.appending(path: "search-960-\(suffix).png"))
            try? full.invite()
            for width in [960, 860] {
                let settings = HStack(spacing: 0) {
                    DeviceSettingsForm(store: full).frame(minWidth: 520, maxWidth: .infinity)
                    Divider()
                    PairingPane(store: full, startsInviting: false).frame(width: 340)
                }
                await render(settings, title: "Settings", size: NSSize(width: width, height: 690), appearance: appearance,
                             to: folder.appending(path: "settings-\(width)-\(suffix).png"))
            }
            full.stopInviting()
        }
        print(folder.path)
        exit(0)
    }

    private static func store(alone: Bool) async -> SelfEchoStore {
        let relay = EventRelay()
        let core = DemoCore(listener: relay, alone: alone, folder: URL.homeDirectory.appending(path: "selfEcho").path)
        let store = SelfEchoStore(core: core, relay: relay)
        await store.begin()
        return store
    }

    private static func render(_ view: some View, title: String = "selfEcho", size: NSSize, appearance: NSAppearance.Name, to url: URL) async {
        let host = WindowHost(title: title, size: size, minSize: NSSize(width: 600, height: 400),
                              autosaveName: "Snapshot", content: view)
        host.window.appearance = NSAppearance(named: appearance)
        host.window.setContentSize(size)
        host.window.orderFront(nil)
        // SwiftUI lays out, loads the image and file lists, and decodes previews over a few passes.
        try? await Task.sleep(for: .milliseconds(1200))
        // `cacheDisplay` leaves out the sidebar's glass, so the window server draws the window.
        let capture = Process()
        capture.executableURL = URL(filePath: "/usr/sbin/screencapture")
        capture.arguments = ["-x", "-o", "-l\(host.window.windowNumber)", url.path]
        do {
            try capture.run()
            capture.waitUntilExit()
            if capture.terminationStatus != 0 { print("screencapture failed for \(url.lastPathComponent)") }
        } catch {
            print("Could not run screencapture: \(error)")
        }
        host.window.close()
    }
}
