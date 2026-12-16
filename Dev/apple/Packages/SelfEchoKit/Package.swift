// swift-tools-version: 6.2

import PackageDescription

// `.generated/` is written by `scripts/build.sh`: the Rust core as an XCFramework and the Swift
// bindings UniFFI generates for it.
let package = Package(
    name: "SelfEchoKit",
    platforms: [
        .macOS(.v26),
        .iOS(.v26),
    ],
    products: [
        .library(name: "SelfEchoKit", targets: ["SelfEchoKit", "SelfEchoCore"]),
    ],
    targets: [
        .binaryTarget(name: "selfecho_coreFFI", path: ".generated/selfecho_coreFFI.xcframework"),
        .target(
            name: "SelfEchoCore",
            dependencies: ["selfecho_coreFFI"],
            path: ".generated/SelfEchoCore"
        ),
        .target(name: "SelfEchoKit", dependencies: ["SelfEchoCore"]),
        .testTarget(name: "SelfEchoKitTests", dependencies: ["SelfEchoKit"]),
    ]
)
