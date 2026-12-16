import Foundation

/// Where this device keeps its data and folder, and the Debug-only ways to change that.
struct LaunchOptions {
    var demo = false
    var dataDir: String?
    var folder: String?
    var name: String?
    var snapshotDir: String?
    var atLogin = false

    static var current: LaunchOptions {
        #if DEBUG
        parse(Array(CommandLine.arguments.dropFirst()))
        #else
        LaunchOptions()
        #endif
    }

    /// `--demo`, `--data-dir <path>`, `--folder <path>`, `--name <name>`, `--snapshot <dir>`,
    /// `--at-login`.
    /// Anything else, such as the `-NSDocumentRevisionsDebugMode` Xcode adds, is left alone.
    static func parse(_ arguments: [String]) -> LaunchOptions {
        var options = LaunchOptions()
        var rest = arguments[...]
        while let argument = rest.popFirst() {
            switch argument {
            case "--demo": options.demo = true
            case "--at-login": options.atLogin = true
            case "--data-dir": options.dataDir = rest.popFirst()
            case "--folder": options.folder = rest.popFirst()
            case "--name": options.name = rest.popFirst()
            case "--snapshot": options.snapshotDir = rest.popFirst()
            default: break
            }
        }
        return options
    }

    var resolvedDataDir: URL {
        if let dataDir { return URL(filePath: (dataDir as NSString).expandingTildeInPath) }
        return URL.applicationSupportDirectory.appending(path: "selfEcho")
    }

    var resolvedFolder: URL {
        if let folder { return URL(filePath: (folder as NSString).expandingTildeInPath) }
        return URL.homeDirectory.appending(path: "selfEcho")
    }
}
