// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "PSC",
    platforms: [.macOS(.v13)],
    products: [
        .library(name: "PSC", targets: ["PSC"]),
        .executable(name: "PSCSample", targets: ["PSCSample"]),
    ],
    targets: [
        .binaryTarget(name: "psc_ffiFFI", path: "psc_ffiFFI.xcframework"),
        .target(name: "PSC", dependencies: ["psc_ffiFFI"], linkerSettings: [
            .linkedFramework("Security"),
            .linkedFramework("CoreFoundation"),
            .linkedLibrary("iconv"),
        ]),
        .executableTarget(name: "PSCSample", dependencies: ["PSC"]),
        .testTarget(name: "PSCTests", dependencies: ["PSC"]),
    ]
)
