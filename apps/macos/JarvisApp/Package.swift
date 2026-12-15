// swift-tools-version: 6.0
import PackageDescription

// The native macOS dashboard. SwiftUI + Metal only (no web views, no cross-platform shells).
// Contract types and the gRPC client are generated from `contracts/proto` at build time, so the
// app can never drift from the Core's wire contract.
let package = Package(
    name: "JarvisApp",
    platforms: [.macOS(.v15)],
    products: [.executable(name: "JarvisApp", targets: ["JarvisApp"])],
    dependencies: [
        .package(url: "https://github.com/grpc/grpc-swift-2.git", from: "2.4.4"),
        .package(url: "https://github.com/grpc/grpc-swift-nio-transport.git", from: "2.13.3"),
        .package(url: "https://github.com/grpc/grpc-swift-protobuf.git", from: "2.5.0"),
        .package(url: "https://github.com/apple/swift-protobuf.git", from: "1.43.0"),
        .package(path: "../JarvisClientKit"),
    ],
    targets: [
        .target(
            name: "JarvisCoreAPI",
            dependencies: [
                .product(name: "GRPCCore", package: "grpc-swift-2"),
                .product(name: "GRPCProtobuf", package: "grpc-swift-protobuf"),
                .product(name: "SwiftProtobuf", package: "swift-protobuf"),
            ],
            plugins: [.plugin(name: "GRPCProtobufGenerator", package: "grpc-swift-protobuf")]
        ),
        .executableTarget(
            name: "JarvisApp",
            dependencies: [
                "JarvisCoreAPI",
                .product(name: "GRPCNIOTransportHTTP2", package: "grpc-swift-nio-transport"),
                .product(name: "JarvisClientKit", package: "JarvisClientKit"),
            ]
        ),
    ]
)
