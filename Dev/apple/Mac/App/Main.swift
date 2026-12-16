import AppKit

@main
@MainActor
enum Main {
    static func main() {
        let app = NSApplication.shared
        let delegate = AppDelegate(options: LaunchOptions.current)
        app.delegate = delegate
        withExtendedLifetime(delegate) {
            app.run()
        }
    }
}
