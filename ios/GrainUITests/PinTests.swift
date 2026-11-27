import XCTest

/// A camera feed's own Pin, signed in as a test account (GRAIN_TEST_HANDLE
/// and GRAIN_TEST_PASSWORD, as HUD's harness's alice.test; never a real
/// account) on GRAIN_SERVER, with a camera (GRAIN_CAMERA, else "Canon EOS
/// 650D") in Explore's cameras that the account has not pinned. Pushed from
/// Explore, it keeps its back and title pinned, unpinned and pinned again
/// (`pin-pushed`). Chosen in Home's strip, it is Home's root; unpinned
/// there, it is a screen pushed over Home's root, with its back and title
/// (`pin-unpinned-in-home`), and back goes to Home's root. It signs in
/// through the sign-in sheet where the app is signed out.
final class PinTests: XCTestCase {
	private var app: XCUIApplication!
	private let env = ProcessInfo.processInfo.environment

	override func setUp() {
		continueAfterFailure = false
		app = XCUIApplication()
		app.launchArguments = env["GRAIN_SERVER"].map { ["-server", $0] } ?? []
		app.launch()
	}

	func testPinKeepsAPushedFeedAndUnpinningInHomePushesIt() throws {
		guard let handle = env["GRAIN_TEST_HANDLE"], let password = env["GRAIN_TEST_PASSWORD"] else {
			throw XCTSkip("GRAIN_TEST_HANDLE and GRAIN_TEST_PASSWORD name no test account")
		}
		let camera = env["GRAIN_CAMERA"] ?? "Canon EOS 650D"
		let bar = app.tabBars.firstMatch
		XCTAssertTrue(bar.waitForExistence(timeout: 20))
		signIn(handle, password)

		// Pushed from Explore's cameras: pinned, unpinned and pinned again, its back and title throughout.
		bar.buttons["Explore"].tap()
		let chip = app.buttons[camera].firstMatch.exists ? app.buttons[camera].firstMatch : app.staticTexts[camera].firstMatch
		XCTAssertTrue(chip.waitForExistence(timeout: 20), "No \(camera) in Explore")
		chip.tap()
		let titled = app.navigationBars[camera]
		XCTAssertTrue(titled.waitForExistence(timeout: 20), "\(camera) is not pushed with its title")
		XCTAssertTrue(pushed(camera), "\(camera) has no back")
		for (tap, then) in [("Pin feed", "Unpin feed"), ("Unpin feed", "Pin feed"), ("Pin feed", "Unpin feed")] {
			press(tap, then: then)
			XCTAssertTrue(pushed(camera), "\(camera) pushed lost its back or title after \(tap)")
		}
		shot("pin-pushed")

		// Pinned, chosen in Home's strip: Home's root. Unpinned there: pushed over Home's root.
		bar.buttons["Home"].tap()
		let home = app.navigationBars.matching(NSPredicate(format: "identifier IN %@", ["grain", "Home"])).firstMatch
		XCTAssertTrue(home.waitForExistence(timeout: 10), "Home is not at its root")
		let tab = app.buttons[camera].firstMatch.exists ? app.buttons[camera].firstMatch : app.staticTexts[camera].firstMatch
		XCTAssertTrue(tab.waitForExistence(timeout: 20), "No \(camera) in Home's strip")
		tab.tap()
		XCTAssertTrue(app.buttons["Unpin feed"].firstMatch.waitForExistence(timeout: 20), "\(camera) not drawn in Home's place")
		XCTAssertFalse(pushed(camera), "\(camera) chosen in Home's strip is pushed, not Home's root")
		shot("pin-in-home")
		press("Unpin feed", then: "Pin feed")
		XCTAssertTrue(titled.waitForExistence(timeout: 10) && pushed(camera), "\(camera) unpinned in Home's place is not pushed over Home's root")
		shot("pin-unpinned-in-home")
		app.navigationBars[camera].buttons.element(boundBy: 0).tap()
		XCTAssertTrue(home.waitForExistence(timeout: 10), "Back didn't return to Home's root")
		shot("pin-back-home")
	}

	/// Whether the camera's screen is on top with its title and a back button.
	private func pushed(_ camera: String) -> Bool {
		let titled = app.navigationBars[camera]
		return titled.exists && titled.buttons.count > 0 && titled.buttons.element(boundBy: 0).label != "Pin feed" && titled.buttons.element(boundBy: 0).label != "Unpin feed"
	}

	private func press(_ label: String, then: String) {
		let button = app.buttons[label].firstMatch
		XCTAssertTrue(button.waitForExistence(timeout: 10), "No \(label)")
		button.tap()
		XCTAssertTrue(app.buttons[then].firstMatch.waitForExistence(timeout: 20), "\(label) pressed: no \(then)")
		sleep(1)
	}

	/// Signed in as the test account, through Notifications' Sign in, where the app is signed out.
	private func signIn(_ handle: String, _ password: String) {
		app.tabBars.firstMatch.buttons["Notifications"].tap()
		let ask = app.buttons["Sign in"].firstMatch
		guard ask.waitForExistence(timeout: 5) else { return }
		ask.tap()
		let field = app.textFields["Your handle"]
		XCTAssertTrue(field.waitForExistence(timeout: 10), "No handle field")
		field.tap()
		field.typeText(handle + "\n")
		let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
		if springboard.buttons["Continue"].waitForExistence(timeout: 10) { springboard.buttons["Continue"].tap() }
		// At the PDS: its password asked (once a sign-in there is remembered, its account picked), then the app authorized.
		let web = XCUIApplication(bundleIdentifier: "com.apple.SafariViewService")
		let secret = web.secureTextFields.firstMatch
		var typed = false
		for _ in 0..<30 where field.exists {
			if !typed && secret.exists {
				// Pasted, not typed: keys typed into the PDS's web page are dropped or doubled now and then.
				UIPasteboard.general.string = password
				secret.press(forDuration: 1.2)
				let paste = web.menuItems["Paste"].firstMatch
				if paste.waitForExistence(timeout: 5) { paste.tap() } else { secret.typeText(password) }
				sleep(1)
				web.buttons["Sign in"].firstMatch.tap()
				typed = true
			} else if let label = ["Accept", "Authorize", "Allow"].first(where: { web.buttons[$0].exists }) {
				web.buttons[label].tap()
			} else if !secret.exists, web.buttons[handle].exists {
				web.buttons[handle].tap()
			}
			sleep(2)
		}
		XCTAssertTrue(field.waitForNonExistence(timeout: 30), "The sign-in sheet stayed")
		sleep(3)
	}

	private func shot(_ name: String) {
		let png = XCUIScreen.main.screenshot().pngRepresentation
		let attachment = XCTAttachment(data: png, uniformTypeIdentifier: "public.png")
		attachment.name = name
		attachment.lifetime = .keepAlways
		add(attachment)
		guard let dir = env["GRAIN_SHOTS"] else { return }
		try? FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
		try? png.write(to: URL(fileURLWithPath: dir).appendingPathComponent("\(name).png"))
	}
}
