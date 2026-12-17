import AppKit
import SelfEchoCore
import SelfEchoKit
import SwiftUI

/// `--snapshot <dir>`: shows the real windows with the demo core and captures them to PNG files,
/// light and dark, at the normal and the smallest width, then quits. Debug builds only. Capturing
/// needs the Screen Recording permission of whatever launched the app.
@MainActor
enum SnapshotRenderer {
    private struct Scene {
        let name: String
        let alone: Bool
        let conversation: Conversation
        var filter = Filter.everything
        let activity: Activity
    }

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
        let (full, fullCore) = await store(alone: false)
        let (alone, _) = await store(alone: true)
        let actions = delegate.actions

        let megabyte: UInt64 = 1_000_000
        let still = Flow(files: 0, doneBytes: 0, totalBytes: 0)
        let receiving = Activity(receiving: Flow(files: 2, doneBytes: 34 * megabyte, totalBytes: 120 * megabyte),
                                 sending: still, undelivered: 0)
        let sending = Activity(receiving: still, sending: Flow(files: 1, doneBytes: 3 * megabyte, totalBytes: 9 * megabyte),
                               undelivered: 3)
        let idle = Activity(receiving: still, sending: still, undelivered: 0)
        let scenes = [
            Scene(name: "all", alone: false, conversation: .all, activity: receiving),
            Scene(name: "device", alone: false, conversation: .with(device: DemoFixtures.pc), activity: sending),
            Scene(name: "videos", alone: false, conversation: .all, filter: .videos, activity: idle),
            Scene(name: "images", alone: false, conversation: .all, filter: .images, activity: idle),
            Scene(name: "pdfs", alone: false, conversation: .all, filter: .pdfs, activity: idle),
            Scene(name: "first-run", alone: true, conversation: .all, activity: idle),
        ]
        for appearance in [NSAppearance.Name.aqua, .darkAqua] {
            let suffix = appearance == .aqua ? "light" : "dark"
            for scene in scenes {
                let store = scene.alone ? alone : full
                if !scene.alone { fullCore.act(scene.activity) }
                await store.show(scene.conversation, filter: scene.filter)
                for width in [960, 720] {
                    let view = MainView(store: store, navigation: MainNavigation(), actions: actions)
                    await render(view, size: NSSize(width: width, height: 720), appearance: appearance,
                                 to: folder.appending(path: "\(scene.name)-\(width)-\(suffix).png"))
                }
            }
            await full.show(.all, filter: .everything)
            fullCore.act(receiving)
            let chosen = MainNavigation()
            let shown = full.timeline.messages.map(\.id)
            for id in ["fig2", "calibration", "board"] { chosen.selection.click(id, .toggle, shown: shown) }
            await render(MainView(store: full, navigation: chosen, actions: actions), size: NSSize(width: 960, height: 720),
                         appearance: appearance, to: folder.appending(path: "selected-960-\(suffix).png"))

            try? await full.setPaused(true)
            await full.show(.with(device: DemoFixtures.phone), filter: .everything)
            await render(MainView(store: full, navigation: MainNavigation(), actions: actions), size: NSSize(width: 960, height: 720),
                         appearance: appearance, to: folder.appending(path: "paused-960-\(suffix).png"))
            try? await full.setPaused(false)
            await full.show(.all, filter: .everything)

            if let message = full.timeline.messages.first(where: { $0.id == "sweepVideo" }),
               case .file(let file) = message.content, case .yes(let path) = file.here {
                await render(VideoPlayerSheet(video: PlayingVideo(message: message, file: file, url: URL(filePath: path))),
                             title: file.name, size: NSSize(width: 800, height: 520), appearance: appearance,
                             to: folder.appending(path: "player-\(suffix).png"))
            } else {
                print("The demo has no video to play.")
            }

            let search = MainNavigation()
            search.search = "pitch"
            await render(MainView(store: full, navigation: search, actions: actions), size: NSSize(width: 960, height: 720),
                         appearance: appearance, to: folder.appending(path: "search-960-\(suffix).png"))
            try? full.invite()
            for width in [960, 860] {
                let settings = HStack(spacing: 0) {
                    DeviceSettingsForm(store: full, model: delegate.model, actions: actions).frame(minWidth: 520, maxWidth: .infinity)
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

    private static func store(alone: Bool) async -> (SelfEchoStore, DemoCore) {
        let relay = EventRelay()
        let core = await DemoCore.make(listener: relay, alone: alone,
                                       folder: URL.homeDirectory.appending(path: "selfEcho").path, plays: false)
        let store = SelfEchoStore(core: core, relay: relay)
        await store.begin()
        return (store, core)
    }

    private static func render(_ view: some View, title: String = "selfEcho", size: NSSize, appearance: NSAppearance.Name, to url: URL) async {
        let host = WindowHost(title: title, size: size, minSize: NSSize(width: 600, height: 400),
                              autosaveName: nil, content: view)
        host.window.appearance = NSAppearance(named: appearance)
        host.window.orderFront(nil)
        // SwiftUI lays out, reads the page, and decodes previews over a few passes.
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
