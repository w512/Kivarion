// swift-tools-version: 5.9
import PackageDescription

let package = Package(
    name: "KivarionNative",
    platforms: [.macOS(.v13)],
    products: [.executable(name: "Kivarion", targets: ["KivarionApp"]), .library(name: "KivarionNative", targets: ["KivarionNative"])],
    targets: [
        .binaryTarget(name: "kivarion_ffiFFI", path: "Generated/kivarion_ffiFFI.xcframework"),
        .target(name: "KivarionUpdater"),
        .target(name: "KivarionNative", dependencies: ["kivarion_ffiFFI", "KivarionUpdater"]),
        .executableTarget(name: "KivarionApp", dependencies: ["KivarionNative"]),
        .testTarget(name: "KivarionNativeTests", dependencies: ["KivarionNative"])
    ]
)
