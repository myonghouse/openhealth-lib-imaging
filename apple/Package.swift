// swift-tools-version: 5.9
import PackageDescription

let package = Package(
    name: "OpenHealthImaging",
    platforms: [.iOS(.v16), .macOS(.v13)],
    products: [.library(name: "OpenHealthImaging", targets: ["OpenHealthImaging"])],
    targets: [
        .binaryTarget(name: "COpenHealthImaging", path: "Artifacts/COpenHealthImaging.xcframework"),
        .target(name: "OpenHealthImaging", dependencies: ["COpenHealthImaging"]),
        .testTarget(name: "OpenHealthImagingTests", dependencies: ["OpenHealthImaging"])
    ]
)
