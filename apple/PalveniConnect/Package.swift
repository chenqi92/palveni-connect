// swift-tools-version:5.9
//
// Palveni Connect for Apple apps. The Rust core ships as an XCFramework
// built by scripts/build-xcframework.sh (on a Mac); the Swift API in
// Sources/PalveniConnect/Generated is generated from the same build.

import PackageDescription

let package = Package(
    name: "PalveniConnect",
    platforms: [.iOS(.v16), .macOS(.v13), .tvOS(.v16)],
    products: [
        .library(name: "PalveniConnect", targets: ["PalveniConnect"]),
    ],
    targets: [
        .binaryTarget(name: "PalveniConnectFFI", path: "PalveniConnectFFI.xcframework"),
        .target(
            name: "PalveniConnect",
            dependencies: ["PalveniConnectFFI"],
            path: "Sources/PalveniConnect",
            linkerSettings: [
                .linkedFramework("Security"),
                .linkedFramework("SystemConfiguration"),
                // DNS resolver configuration (res_9_getservers), used by the transport.
                .linkedLibrary("resolv"),
            ]
        ),
    ]
)
