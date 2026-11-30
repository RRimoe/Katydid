// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "Katydid",
    platforms: [.macOS("14.4")],
    targets: [
        .executableTarget(name: "Katydid", path: "Sources/Katydid"),
        .executableTarget(name: "KatydidIcon", path: "Sources/KatydidIcon"),
        .testTarget(name: "KatydidTests", dependencies: ["Katydid"], path: "Tests/KatydidTests"),
    ],
    swiftLanguageModes: [.v5]
)
