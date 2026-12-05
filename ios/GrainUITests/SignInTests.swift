import XCTest

/// The sign-in sheet (web/grain.social.json's `signIn`), opened signed out
/// from Notifications' Sign in. `testSignInSuggestsAccounts`: its heading
/// and the handle field, saved as `sign-in`; then a handle typed
/// (GRAIN_HANDLE, else "chadtm"), the typeahead's accounts suggested under
/// it, saved as `sign-in-suggest`; it never signs in. With GRAIN_TEST_HANDLE
/// and GRAIN_TEST_PASSWORD (an account on a test PDS, as HUD's harness's
/// alice.test), `testSignInAsTestAccount`: a handle that is no account
/// first, refused on the sheet (`sign-in-refused`); then the test account,
/// through the system's browser sheet and its PDS's page, signed in
/// (`sign-in-done`). Never give it a real account.
final class SignInTests: XCTestCase {
	private var app: XCUIApplication!
	private let env = ProcessInfo.processInfo.environment

	override func setUp() {
		continueAfterFailure = false
		app = XCUIApplication()
		app.launchArguments = (env["GRAIN_SERVER"].map { ["-server", $0] } ?? [])
			+ (env["GRAIN_SIGN_IN_VIA"].map { ["-signInVia", $0] } ?? [])
		app.launch()
	}

	/// The sheet, opened from Notifications' Sign in: its handle field.
	private func openSignIn() -> XCUIElement {
		let bar = app.tabBars.firstMatch
		XCTAssertTrue(bar.waitForExistence(timeout: 10))
		bar.buttons["Notifications"].tap()
		let signIn = app.buttons["Sign in"].firstMatch
		XCTAssertTrue(signIn.waitForExistence(timeout: 10), "Signed in already: no Sign in on Notifications")
		signIn.tap()
		let field = app.textFields["Your handle"]
		XCTAssertTrue(field.waitForExistence(timeout: 10), "No handle field")
		return field
	}

	func testSignInSuggestsAccounts() throws {
		let field = openSignIn()
		XCTAssertTrue(app.staticTexts["Log in with your atmosphere account"].exists, "No heading")
		sleep(1)
		shot("sign-in")

		let typed = env["GRAIN_HANDLE"] ?? "chadtm"
		field.tap()
		field.typeText(typed)
		let suggested = app.buttons.matching(NSPredicate(format: "label CONTAINS %@", "@\(typed)")).firstMatch
		XCTAssertTrue(suggested.waitForExistence(timeout: 15), "No account suggested for \(typed)")
		// Its avatar loaded.
		sleep(3)
		shot("sign-in-suggest")
	}

	func testSignInAsTestAccount() throws {
		guard let handle = env["GRAIN_TEST_HANDLE"], let password = env["GRAIN_TEST_PASSWORD"] else {
			throw XCTSkip("GRAIN_TEST_HANDLE and GRAIN_TEST_PASSWORD name no test account")
		}
		let field = openSignIn()
		let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")

		// A handle that is no account: the server sends it back, and the sheet says why.
		field.tap()
		field.typeText("nobody.test\n")
		if springboard.buttons["Continue"].waitForExistence(timeout: 10) { springboard.buttons["Continue"].tap() }
		let refused = app.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", "does not resolve")).firstMatch
		XCTAssertTrue(refused.waitForExistence(timeout: 20), "No refusal on the sheet")
		shot("sign-in-refused")

		// The test account, signed in at its PDS.
		field.tap()
		field.clearAndType("")
		signIn(field, as: handle, password: password, shooting: true)
		sleep(3)
		shot("sign-in-done")
	}

	/// Signed in as the test account unless an account is in use already
	/// (Notifications offers no Sign in): `just parity`'s first step on a
	/// simulator, whose screens it then opens with the tokens kept. With
	/// GRAIN_SIGN_IN_VIA, the app is launched `-signInVia` it and approved
	/// in a browser elsewhere (`Shell.authenticate`), which the PDS of the
	/// local world needs; else in the system's sheet with
	/// GRAIN_TEST_PASSWORD. With GRAIN_PARITY_METRICS, it writes there, as
	/// JSON, the screen's size in points and `top`, where a screen's content
	/// starts under the status bar (its navigation bar's top), which the
	/// triptychs crop at.
	func testSignedIn() throws {
		guard let handle = env["GRAIN_TEST_HANDLE"] else { throw XCTSkip("GRAIN_TEST_HANDLE names no test account") }
		let bar = app.tabBars.firstMatch
		XCTAssertTrue(bar.waitForExistence(timeout: 10))
		bar.buttons["Notifications"].tap()
		let offered = app.buttons["Sign in"].firstMatch
		if offered.waitForExistence(timeout: 8) {
			offered.tap()
			let field = app.textFields["Your handle"]
			XCTAssertTrue(field.waitForExistence(timeout: 10), "No handle field")
			field.tap()
			if env["GRAIN_SIGN_IN_VIA"] != nil {
				field.typeText(handle + "\n")
				XCTAssertTrue(field.waitForNonExistence(timeout: 180), "The sheet stayed")
			} else {
				signIn(field, as: handle, password: env["GRAIN_TEST_PASSWORD"] ?? "")
			}
		}
		guard let metrics = env["GRAIN_PARITY_METRICS"] else { return }
		let navigation = app.navigationBars.firstMatch
		let top = navigation.waitForExistence(timeout: 10)
			? navigation.frame.minY
			: XCUIApplication(bundleIdentifier: "com.apple.springboard").statusBars.firstMatch.frame.maxY
		let screen = app.windows.firstMatch.frame
		try "{\"top\": \(top), \"width\": \(screen.width), \"height\": \(screen.height)}"
			.write(toFile: metrics, atomically: true, encoding: .utf8)
	}

	/// `handle` typed into the sheet's `field` and signed in, through the
	/// system's browser sheet and its PDS's page, until the sheet goes.
	private func signIn(_ field: XCUIElement, as handle: String, password: String, shooting: Bool = false) {
		let springboard = XCUIApplication(bundleIdentifier: "com.apple.springboard")
		field.typeText(handle + "\n")
		if springboard.buttons["Continue"].waitForExistence(timeout: 10) { springboard.buttons["Continue"].tap() }
		let web = XCUIApplication(bundleIdentifier: "com.apple.SafariViewService")
		let secret = web.secureTextFields.firstMatch
		let approve = web.buttons.matching(NSPredicate(format: "label IN %@", ["Accept", "Authorize", "Allow"])).firstMatch
		// The PDS's password, unless its own session in the browser is still signed in.
		XCTAssertTrue(secret.waitForExistence(timeout: 20) || approve.exists, "No password field at the PDS")
		if secret.exists {
			if shooting { shot("sign-in-pds") }
			secret.tap()
			secret.typeText(password + "\n")
			_ = approve.waitForExistence(timeout: 10)
			sleep(1)
		}
		if approve.exists { approve.tap() }
		XCTAssertTrue(field.waitForNonExistence(timeout: 30), "The sheet stayed")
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

private extension XCUIElement {
	/// What it holds deleted, then `text` typed.
	func clearAndType(_ text: String) {
		let held = (value as? String) ?? ""
		typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: held.count) + text)
	}
}
