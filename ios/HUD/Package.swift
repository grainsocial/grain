// swift-tools-version:5.9
// HUD's native shell, HUDShell, a product of hud.HUDKit from HUD's Swift
// package registry on knotless (.swiftpm/configuration/registries.json
// names it for the `hud` scope), for the app: XcodeGen names no registry
// package, so ios/project.yml takes this package by path and the app links
// its `HUD`, which brings HUDShell. Exactly the version web/package.json's
// @hud packages and android's shell are, or on a preview of HUD (which has
// no HUDKit) HUD's latest release, and ios/Package.resolved pins (`just
// hud-version`).
import PackageDescription

let package = Package(
	name: "HUD",
	platforms: [.iOS(.v17)],
	products: [.library(name: "HUD", targets: ["HUD"])],
	dependencies: [.package(id: "hud.HUDKit", exact: "0.45.0")],
	targets: [.target(name: "HUD", dependencies: [.product(name: "HUDShell", package: "hud.HUDKit")])]
)
