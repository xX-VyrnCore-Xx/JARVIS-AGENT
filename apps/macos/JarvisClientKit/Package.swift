// swift-tools-version: 6.0
import PackageDescription

// Platform-neutral logic of the macOS client (REQ-UX-002, REQ-UX-004, REQ-DS-001, REQ-CNV-001).
// No UI and no transport here: the SwiftUI app and the gRPC channel sit on top of these types.
let package = Package(
    name: "JarvisClientKit",
    platforms: [.macOS(.v14)],
    products: [.library(name: "JarvisClientKit", targets: ["JarvisClientKit"])],
    targets: [
        .target(name: "JarvisClientKit"),
        .testTarget(name: "JarvisClientKitTests", dependencies: ["JarvisClientKit"]),
    ]
)
