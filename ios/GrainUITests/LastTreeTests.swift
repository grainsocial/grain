import XCTest

/// A screen shown again draws its tree as last drawn at once, a thin line
/// moving under the bar while its call is read afresh, then the fresh
/// answer in its place (`Level.load`, HUDKit's `LastTree`): Home's feed,
/// a gallery pushed from it and back, Home there at once and read afresh;
/// the same gallery opened again, its tree there before its call answers;
/// then another tab and back, the gallery there and read afresh. Its
/// screens, and what it saw when, go to GRAIN_SHOTS (`last-tree-*.png`,
/// `last-tree.txt`).
final class LastTreeTests: XCTestCase {
	private var app: XCUIApplication!
	private var said: [String] = []
	private var started = Date()

	override func setUp() {
		continueAfterFailure = false
		let env = ProcessInfo.processInfo.environment
		app = XCUIApplication()
		app.launchArguments = env["GRAIN_SERVER"].map { ["-server", $0] } ?? []
		app.launch()
	}

	func testAScreenShownAgainDrawsItsLastTreeAtOnce() throws {
		// A teardown block, as a failed assertion stops the test past any `defer`.
		addTeardownBlock { self.write() }
		let bar = app.tabBars.firstMatch
		XCTAssertTrue(bar.waitForExistence(timeout: 10))
		XCTAssertTrue(app.staticTexts["·"].firstMatch.waitForExistence(timeout: 30), "No cards in Home's feed")
		sleep(3)
		shot("1-home")
		let refreshing = app.descendants(matching: .any)["Refreshing"]

		// The first card's picture, found in one snapshot and tapped where it is.
		func images(_ node: XCUIElementSnapshot) -> [CGRect] {
			(node.elementType == .image ? [node.frame] : []) + node.children.flatMap(images)
		}
		let pictures = try images(app.snapshot()).filter { $0.width > 300 && $0.minY > 200 && $0.minY < 700 }
		guard let picture = pictures.first else { return XCTFail("No picture in Home's feed") }
		let at = app.windows.firstMatch.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: picture.midX, dy: min(picture.midY, 700)))
		mark("open the gallery")
		at.tap()
		let back = app.navigationBars.buttons.element(boundBy: 0)
		XCTAssertTrue(back.waitForExistence(timeout: 10), "No back button")
		shot("2-gallery-first")
		sleep(4)
		shot("3-gallery")
		let title = app.navigationBars.element(boundBy: 0).identifier
		mark("the gallery is \"\(title)\"")

		// Back: Home is there at once, still drawn, and reads afresh.
		mark("back")
		back.tap()
		shot("4-home-back")
		mark("Home's refreshing line shown: \(refreshing.exists)")
		XCTAssertTrue(refreshing.waitForNonExistence(timeout: 15), "Home never finished reading afresh")
		mark("Home read afresh")
		shot("5-home-refreshed")

		// The same gallery again: its tree as last drawn at once, then read afresh.
		sleep(1)
		mark("open the gallery again")
		at.tap()
		let again = app.navigationBars[title]
		let drawn = again.waitForExistence(timeout: 1)
		mark("its title \"\(title)\" there within a second: \(drawn); refreshing line shown: \(refreshing.exists)")
		shot("6-gallery-again")
		XCTAssertTrue(drawn, "The gallery opened again isn't drawn at once")
		XCTAssertTrue(refreshing.waitForNonExistence(timeout: 15), "The gallery never finished reading afresh")
		mark("the gallery read afresh")
		shot("7-gallery-again-fresh")

		// Another tab and back: the gallery is there as it was, and reads afresh.
		bar.buttons["Explore"].tap()
		XCTAssertTrue(app.navigationBars["Explore"].waitForExistence(timeout: 10))
		sleep(2)
		mark("back to Home's tab")
		bar.buttons["Home"].tap()
		mark("the gallery there: \(again.exists); refreshing line shown: \(refreshing.exists)")
		shot("8-tab-again")
		XCTAssertTrue(again.exists, "Home's tab chosen again isn't where it was")
		XCTAssertTrue(refreshing.waitForNonExistence(timeout: 15), "The gallery never finished reading afresh")
		mark("the gallery read afresh")
	}

	/// Note what was seen, and when, from the test's start.
	private func mark(_ what: String) {
		said.append(String(format: "%6.2fs %@", Date().timeIntervalSince(started), what))
	}

	private func write() {
		guard let dir = ProcessInfo.processInfo.environment["GRAIN_SHOTS"] else { return }
		try? FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
		try? said.joined(separator: "\n").write(toFile: "\(dir)/last-tree.txt", atomically: true, encoding: .utf8)
	}

	private func shot(_ name: String) {
		mark("screen \(name)")
		let png = XCUIScreen.main.screenshot().pngRepresentation
		let attachment = XCTAttachment(data: png, uniformTypeIdentifier: "public.png")
		attachment.name = name
		attachment.lifetime = .keepAlways
		add(attachment)
		guard let dir = ProcessInfo.processInfo.environment["GRAIN_SHOTS"] else { return }
		try? FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
		try? png.write(to: URL(fileURLWithPath: dir).appendingPathComponent("last-tree-\(name).png"))
	}
}
