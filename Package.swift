// swift-tools-version:5.9
//
// Palveni Connect for Apple apps, as a remote Swift package:
//
//     .package(url: "https://github.com/chenqi92/palveni-connect", exact: "0.1.0")
//
// The Rust core is a prebuilt XCFramework attached to the GitHub release of
// the same version (scripts/release-apple.sh fills in the URL and checksum).
// For local development against a freshly built XCFramework, use the package
// in apple/PalveniConnect instead.

import PackageDescription

let package = Package(
    name: "PalveniConnect",
    platforms: [.iOS(.v16), .macOS(.v13), .tvOS(.v16)],
    products: [
        .library(name: "PalveniConnect", targets: ["PalveniConnect"]),
    ],
    targets: [
        .binaryTarget(
            name: "PalveniConnectFFI",
            url: "https://github.com/chenqi92/palveni-connect/releases/download/v0.3.0/PalveniConnectFFI.xcframework.zip",
            checksum: "33517bbd360e3f8ee635d55cada3d2dc9ba2a467ba9d0504a4e64cc5416d27fa"
        ),
        .target(
            name: "PalveniConnect",
            dependencies: ["PalveniConnectFFI"],
            path: "apple/PalveniConnect/Sources/PalveniConnect",
            linkerSettings: [
                .linkedFramework("Security"),
                .linkedFramework("SystemConfiguration"),
                // DNS resolver configuration (res_9_getservers), used by the transport.
                .linkedLibrary("resolv"),
            ]
        ),
    ]
)
