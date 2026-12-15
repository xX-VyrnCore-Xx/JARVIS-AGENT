// swift-tools-version: 6.0
import PackageDescription

// M00 scaffold: the macOS client's contract-fixture consumer.
// SwiftProtobuf-generated bindings are added in M03 with the authenticated Core connection;
// until then this package only proves the shared fixtures are consumable from Swift.
let package = Package(
    name: "JarvisContracts",
    platforms: [.macOS(.v14)],
    products: [.library(name: "JarvisContracts", targets: ["JarvisContracts"])],
    targets: [
        .target(name: "JarvisContracts"),
        .testTarget(
            name: "JarvisContractsTests",
            dependencies: ["JarvisContracts"]
        ),
    ]
)
