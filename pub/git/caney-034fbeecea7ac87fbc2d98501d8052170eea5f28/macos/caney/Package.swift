// swift-tools-version: 5.9
import PackageDescription

let package = Package(
  name: "caney",
  platforms: [.macOS("12.0")],
  products: [.library(name: "caney", targets: ["caney"])],
  dependencies: [],
  targets: [.target(name: "caney")]
)
