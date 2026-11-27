import XCTest

/// Walks the app as a person would, on the server `-server` names
/// (GRAIN_SERVER, else the build's): Home's feed, a gallery pushed from
/// it and back, Explore, and Notifications, which signed out asks to sign
/// in; then a story of Home's strip paged through. With GRAIN_SHOTS (a
/// directory), each screen is saved there as a PNG. Run with
/// `TEST_RUNNER_GRAIN_SHOTS=<dir> xcodebuild test …` (see README.md).
final class GrainUITests: XCTestCase {
	private var app: XCUIApplication!

	override func setUp() {
		continueAfterFailure = false
		let env = ProcessInfo.processInfo.environment
		app = XCUIApplication()
		app.launchArguments = env["GRAIN_SERVER"].map { ["-server", $0] } ?? []
		app.launch()
	}

	func testBrowsing() throws {
		let bar = app.tabBars.firstMatch
		XCTAssertTrue(bar.waitForExistence(timeout: 10))
		for label in ["Home", "Explore", "Notifications", "Profile"] {
			XCTAssertTrue(bar.buttons[label].exists, "No \(label) tab")
		}

		// A gallery of Home's feed, its first card's picture tapped, and back.
		XCTAssertTrue(app.staticTexts["·"].firstMatch.waitForExistence(timeout: 30), "No cards in Home's feed")
		let signedIn = app.staticTexts["Your story"].exists
		sleep(3)
		shot("home")
		// Found in one snapshot and tapped where it is, so a feed changing under the query (the stories strip loading) can't lose it.
		func images(_ node: XCUIElementSnapshot) -> [CGRect] {
			(node.elementType == .image ? [node.frame] : []) + node.children.flatMap(images)
		}
		let pictures = try images(app.snapshot()).filter { $0.width > 300 && $0.minY > 200 && $0.minY < 700 }
		guard let picture = pictures.first else { return XCTFail("No picture in Home's feed") }
		app.windows.firstMatch.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: picture.midX, dy: min(picture.midY, 700))).tap()
		let back = app.navigationBars.buttons.element(boundBy: 0)
		XCTAssertTrue(back.waitForExistence(timeout: 10), "No back button")
		sleep(4)
		shot("gallery")
		back.tap()
		// Home's root is titled by its wordmark ("grain") where the app gives it one.
		let home = app.navigationBars.matching(NSPredicate(format: "identifier IN %@", ["grain", "Home"])).firstMatch
		XCTAssertTrue(home.waitForExistence(timeout: 10), "Back didn't return Home")

		// Explore's search.
		bar.buttons["Explore"].tap()
		XCTAssertTrue(app.navigationBars["Explore"].waitForExistence(timeout: 10))
		XCTAssertTrue(app.searchFields.firstMatch.waitForExistence(timeout: 20) || app.textFields.firstMatch.waitForExistence(timeout: 1), "No search on Explore")
		sleep(3)
		shot("explore")

		// Notifications: signed out, it asks to sign in.
		bar.buttons["Notifications"].tap()
		XCTAssertTrue(app.navigationBars["Notifications"].waitForExistence(timeout: 10))
		if !signedIn { XCTAssertTrue(app.buttons["Sign in"].waitForExistence(timeout: 10), "Signed out, Notifications doesn't ask to sign in") }
		sleep(2)
		shot("notifications")
	}

	/// Signed in, Profile is one's own, and its bar's Settings opens Grain's settings.
	func testProfileAndSettings() throws {
		let bar = app.tabBars.firstMatch
		XCTAssertTrue(bar.waitForExistence(timeout: 10))
		bar.buttons["Profile"].tap()
		let settings = app.navigationBars.buttons["Settings"]
		guard settings.waitForExistence(timeout: 20) else { throw XCTSkip("Signed out: no profile of one's own") }
		sleep(3)
		shot("profile")
		settings.tap()
		sleep(4)
		shot("settings")
	}

	/// A profile's ⋯ starts with "Share profile": the system's share sheet
	/// comes up with the profile's grain.social page, and goes. Signed in or
	/// not. What it measured goes to GRAIN_SHOTS/share.txt.
	func testShareProfile() throws {
		XCTAssertTrue(app.staticTexts["·"].firstMatch.waitForExistence(timeout: 30), "No cards in Home's feed")
		sleep(2)
		let author = app.buttons.allElementsBoundByIndex.first { $0.frame.minX > 50 && $0.frame.minX < 80 && $0.frame.minY > 250 && $0.frame.maxY < 760 }
		guard let author else { return XCTFail("No author in Home's feed") }
		author.tap()
		let more = app.buttons["More"].firstMatch
		XCTAssertTrue(more.waitForExistence(timeout: 15), "No ⋯ on the profile")
		sleep(2)
		more.tap()
		let share = app.buttons["Share profile"]
		XCTAssertTrue(share.waitForExistence(timeout: 5), "No \"Share profile\" in the ⋯")
		let rows = app.buttons.allElementsBoundByIndex.filter { $0.frame.minX == share.frame.minX && $0.frame.width == share.frame.width }
		var lines = ["⋯ \(more.frame)", "Share profile \(share.frame)", "menu rows " + rows.map { "\($0.label) \($0.frame)" }.joined(separator: "; ")]
		XCTAssertEqual(rows.first?.label, "Share profile", "\"Share profile\" isn't the menu's first row")
		shot("share-menu")
		share.tap()
		// The system's share sheet, the page's site under its icon.
		let sheet = app.otherElements["ActivityListView"]
		XCTAssertTrue(sheet.waitForExistence(timeout: 10), "No share sheet came up")
		let caption = app.otherElements["LP.CaptionBar.BottomCaption"]
		lines.append("share sheet \(sheet.frame), caption \"\(caption.exists ? caption.label : "")\"")
		XCTAssertEqual(caption.label, "grain.social", "The share sheet isn't sharing a grain.social page")
		sleep(2)
		shot("share-sheet")
		// Copied: what it shares is on the pasteboard. Reading it asks first
		// (a system alert), so it is read off the main thread and allowed here.
		let copy = app.cells["Copy"]
		XCTAssertTrue(copy.waitForExistence(timeout: 5), "No Copy in the share sheet")
		copy.tap()
		XCTAssertTrue(sheet.waitForNonExistence(timeout: 5), "The share sheet didn't go")
		let read = expectation(description: "the pasteboard read")
		let copied = Copied()
		DispatchQueue.global().async {
			copied.text = UIPasteboard.general.url?.absoluteString ?? UIPasteboard.general.string ?? ""
			read.fulfill()
		}
		let allow = XCUIApplication(bundleIdentifier: "com.apple.springboard").buttons["Allow Paste"]
		if allow.waitForExistence(timeout: 5) { allow.tap() }
		wait(for: [read], timeout: 10)
		lines.append("copied \"\(copied.text)\"")
		XCTAssertTrue(copied.text.hasPrefix("https://grain.social/profile/"), "It shared \(copied.text)")
		let measured = lines.joined(separator: "\n")
		print("share:\n" + measured)
		if let dir = ProcessInfo.processInfo.environment["GRAIN_SHOTS"] {
			try? measured.write(toFile: dir + "/share.txt", atomically: true, encoding: .utf8)
		}
	}

	/// A gallery's own screen (its carousel `zoom`), opened from its card
	/// below its picture (a tap on a feed's picture opens nothing, a
	/// double-tap favorites): a tap on its picture opens it full screen in
	/// the lightbox, swiped to the next, closed by its ✕. What it read goes
	/// to GRAIN_SHOTS/zoom.txt.
	func testGalleryZoom() throws {
		XCTAssertTrue(app.staticTexts["·"].firstMatch.waitForExistence(timeout: 30), "No cards in Home's feed")
		let width = app.windows.firstMatch.frame.width
		let dots = app.otherElements.matching(NSPredicate(format: "label BEGINSWITH 'Picture 1 of '")).firstMatch
		for _ in 0..<12 where !(dots.exists && dots.frame.minY > 250 && dots.frame.maxY < 700) {
			app.swipeUp(velocity: .slow)
		}
		XCTAssertTrue(dots.exists, "No gallery of several pictures in Home's feed")
		let screen = app.windows.firstMatch.coordinate(withNormalizedOffset: .zero)
		// Its card's title, the line below its ♡ row: in the feed it opens the
		// gallery. The feed is drawn up a little at a time until the title shows.
		func cardTitle() -> XCUIElement? {
			let all: [XCUIElement] = app.otherElements.matching(NSPredicate(format: "label BEGINSWITH 'Picture 1 of '")).allElementsBoundByIndex
			let hearts: [CGRect] = app.buttons.matching(NSPredicate(format: "label BEGINSWITH 'Favorite'")).allElementsBoundByIndex.map(\.frame)
			let texts: [XCUIElement] = app.staticTexts.allElementsBoundByIndex
			for shown in all.map(\.frame) where shown.minY > 100 {
				guard let heart = hearts.filter({ (f: CGRect) -> Bool in f.minY > shown.maxY }).min(by: { $0.minY < $1.minY }) else { continue }
				if let title = texts.first(where: { (t: XCUIElement) -> Bool in t.frame.minY > heart.maxY && t.frame.minY < heart.maxY + 60 && t.frame.maxY < 720 }) { return title }
			}
			return nil
		}
		var found = cardTitle()
		for _ in 0..<6 where found == nil {
			screen.withOffset(CGVector(dx: 30, dy: 600)).press(forDuration: 0.2, thenDragTo: screen.withOffset(CGVector(dx: 30, dy: 480)), withVelocity: .slow, thenHoldForDuration: 0.3)
			found = cardTitle()
		}
		guard let title = found else {
			shot("zoom-no-title")
			return XCTFail("No title on the gallery's card")
		}
		title.tap()
		let back = app.navigationBars.buttons.firstMatch
		XCTAssertTrue(back.waitForExistence(timeout: 15), "The card didn't open the gallery")
		XCTAssertTrue(dots.waitForExistence(timeout: 15), "The gallery's screen has no carousel")
		sleep(3)
		shot("zoom-gallery")
		// On the gallery's screen a tap opens the lightbox.
		screen.withOffset(CGVector(dx: width / 2, dy: dots.frame.minY - 80)).tap()
		let close = app.buttons["Close"]
		XCTAssertTrue(close.waitForExistence(timeout: 10), "A tap didn't open the lightbox")
		let first = app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH '1 of '")).firstMatch
		var lines = ["lightbox: ✕ \(close.frame); \(first.exists ? first.label : "no count")"]
		sleep(2)
		shot("zoom-lightbox")
		app.swipeLeft()
		let second = app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH '2 of '")).firstMatch
		XCTAssertTrue(second.waitForExistence(timeout: 5), "A swipe in the lightbox didn't go on")
		lines.append("after a swipe: \(second.label)")
		shot("zoom-lightbox-second")
		close.tap()
		XCTAssertTrue(close.waitForNonExistence(timeout: 5), "✕ didn't close the lightbox")
		let measured = lines.joined(separator: "\n")
		print("zoom:\n" + measured)
		if let dir = ProcessInfo.processInfo.environment["GRAIN_SHOTS"] {
			try? measured.write(toFile: dir + "/zoom.txt", atomically: true, encoding: .utf8)
		}
	}

	/// Signed in, a follower's profile says "Follows you" beside its handle,
	/// a small pill centred on the handle's line. Opened from one's own
	/// followers; what it measured goes to GRAIN_SHOTS/follows-you.txt.
	func testFollowsYou() throws {
		let bar = app.tabBars.firstMatch
		XCTAssertTrue(bar.waitForExistence(timeout: 10))
		bar.buttons["Profile"].tap()
		guard app.navigationBars.buttons["Settings"].waitForExistence(timeout: 20) else { throw XCTSkip("Signed out: no followers") }
		let followers = app.staticTexts["followers"]
		XCTAssertTrue(followers.waitForExistence(timeout: 10))
		followers.tap()
		sleep(4)
		// The first follower: a row's name, below the bar.
		let names = app.buttons.allElementsBoundByIndex.filter { $0.frame.minX > 50 && $0.frame.minX < 130 && $0.frame.minY > 120 && $0.frame.maxY < 700 }
		let rows = app.staticTexts.allElementsBoundByIndex.filter { $0.frame.minX > 50 && $0.frame.minX < 130 && $0.frame.minY > 120 && $0.frame.maxY < 700 && $0.label.hasPrefix("@") }
		guard let row = names.first ?? rows.first else { return XCTFail("No followers listed") }
		row.tap()
		let pill = app.staticTexts["Follows you"]
		XCTAssertTrue(pill.waitForExistence(timeout: 15), "No \"Follows you\" on a follower's profile")
		sleep(2)
		let handle = app.staticTexts.allElementsBoundByIndex.first { $0.label.hasPrefix("@") && abs($0.frame.midY - pill.frame.midY) < 20 }
		let measured = "Follows you \(pill.frame) centre y \(pill.frame.midY); handle \(handle.map { "\"\($0.label)\" \($0.frame) centre y \($0.frame.midY)" } ?? "none")"
		print("follows-you:", measured)
		if let dir = ProcessInfo.processInfo.environment["GRAIN_SHOTS"] {
			try? measured.write(toFile: dir + "/follows-you.txt", atomically: true, encoding: .utf8)
		}
		if let handle {
			XCTAssertEqual(pill.frame.midY, handle.frame.midY, accuracy: 1, "The pill isn't centred on the handle's line")
			XCTAssertGreaterThan(pill.frame.minX, handle.frame.maxX, "The pill isn't beside the handle")
		}
		shot("follows-you")
	}

	/// Signed in, someone's story has a pause and its ⋯ at the end of its
	/// top row, before the ✕, and a 💬 and a ♡ at its bottom-right; tapped,
	/// the 💬 brings the comments up as a sheet over the story, which waits
	/// under it: after six seconds and the sheet let go, the same story
	/// shows. What it measured goes to GRAIN_SHOTS/comments.txt.
	func testStoryComments() throws {
		XCTAssertTrue(app.staticTexts["·"].firstMatch.waitForExistence(timeout: 30), "No cards in Home's feed")
		sleep(2)
		guard app.staticTexts["Your story"].exists else { throw XCTSkip("Signed out: no comments") }
		let frames: [CGRect] = app.images.allElementsBoundByIndex.map(\.frame)
		let faces = frames.filter { (f: CGRect) -> Bool in f.width >= 60 && f.width <= 100 && f.minY < 400 && f.minX >= 100 }
		guard let face = faces.first else { return XCTFail("No one's story in Home's strip") }
		app.windows.firstMatch.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: face.midX, dy: face.midY)).tap()
		let close = app.buttons["Close"]
		XCTAssertTrue(close.waitForExistence(timeout: 10), "The stories didn't open")
		// The page in front's: its neighbours, drawn either side, have theirs too.
		let width = app.windows.firstMatch.frame.width
		// From one snapshot, as each slide redraws its row as it goes on.
		func snapshotFrame(_ label: String, prefix: Bool = false) -> CGRect? {
			func all(_ node: XCUIElementSnapshot) -> [XCUIElementSnapshot] { [node] + node.children.flatMap(all) }
			let found = ((try? all(app.snapshot())) ?? []).filter { $0.elementType == .button && (prefix ? $0.label.localizedCaseInsensitiveContains(label) : $0.label == label) }.map { $0.frame }
			return found.first { (f: CGRect) -> Bool in f.minX >= 0 && f.maxX <= width + 1 }
		}
		XCTAssertTrue(app.buttons["Comments"].firstMatch.waitForExistence(timeout: 10), "No 💬 on the story")
		sleep(1)
		guard let comments = snapshotFrame("Comments"), let heart = snapshotFrame("favorite", prefix: true), let more = snapshotFrame("More"), let pause = snapshotFrame("Pause") else { return XCTFail("No 💬, ♡, ⏸ or ⋯ on the story in front") }
		let cross = close.frame
		var lines = ["💬 \(comments) centre \(comments.midX), \(comments.midY)", "♡ \(heart) centre \(heart.midX), \(heart.midY)", "⏸ \(pause) centre \(pause.midX), \(pause.midY)", "⋯ \(more) centre \(more.midX), \(more.midY)", "✕ \(cross) centre \(cross.midX), \(cross.midY)"]
		XCTAssertEqual(comments.width, 44, accuracy: 0.5)
		XCTAssertEqual(comments.height, 44, accuracy: 0.5)
		XCTAssertEqual(pause.midY, cross.midY, accuracy: 1, "The ⏸ isn't on the ⋯ and ✕'s line")
		XCTAssertEqual(more.midY, cross.midY, accuracy: 1, "The ⋯ isn't on the ✕'s line")
		XCTAssertEqual(more.midX - pause.midX, 44, accuracy: 0.5, "The ⏸ isn't just before the ⋯")
		XCTAssertGreaterThan(comments.midY, app.windows.firstMatch.frame.height / 2, "The 💬 isn't at the story's foot")
		XCTAssertEqual(heart.midY, comments.midY, accuracy: 1, "The ♡ isn't on the 💬's line")
		XCTAssertEqual(heart.midX - comments.midX, 44, accuracy: 0.5, "The ♡ isn't just after the 💬")
		XCTAssertGreaterThan(heart.maxX, width - 60, "The ♡ isn't at the story's right")
		shot("story-comments-row")
		// Which story the page in front shows, as VoiceOver reads it ("… 2 of 5").
		func showing() -> String {
			let slides = app.images.matching(NSPredicate(format: "value CONTAINS ' of '")).allElementsBoundByIndex
			return slides.first { $0.frame.minX >= -1 && $0.frame.minX < width / 2 }.flatMap { $0.value as? String } ?? ""
		}
		let tapped = showing()
		app.windows.firstMatch.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: comments.midX, dy: comments.midY)).tap()
		let grabber = app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS[c] 'grabber'")).firstMatch
		XCTAssertTrue(grabber.waitForExistence(timeout: 10), "No sheet came up")
		// The story under the sheet, as it came up (it may have gone on in the moment the tap took).
		let read = showing()
		let before = read.isEmpty ? tapped : read
		lines.append("story as tapped \"\(tapped)\"; as the sheet came up \"\(read)\"")
		sleep(3)
		func all(_ node: XCUIElementSnapshot) -> [XCUIElementSnapshot] { [node] + node.children.flatMap(all) }
		let sheets = try all(app.snapshot()).map(\.frame).filter { (f: CGRect) -> Bool in abs(f.width - width) < 0.5 && f.minY > 20 && f.minY <= grabber.frame.minY + 1 && f.height > 300 }
		let sheet = sheets.max { $0.minY < $1.minY }
		lines.append("grabber \(grabber.frame); sheet \(sheet.map { "\($0)" } ?? "none")")
		shot("story-comments-sheet")
		sleep(3)
		// Six seconds under the sheet: the story is where it was.
		let after = showing()
		shot("story-comments-sheet-later")
		lines.append("story as the sheet came up \"\(before)\"; 6 s later, under it \"\(after)\"")
		XCTAssertEqual(before, after, "The story went on under the sheet")
		// Let go of the sheet: the stories are still there.
		let top = grabber.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
		top.press(forDuration: 0.05, thenDragTo: top.withOffset(CGVector(dx: 0, dy: 700)))
		XCTAssertTrue(grabber.waitForNonExistence(timeout: 5), "The sheet didn't go")
		XCTAssertTrue(close.exists, "The stories closed under the sheet")
		shot("story-comments-after")
		let measured = lines.joined(separator: "\n")
		print("comments:\n" + measured)
		if let dir = ProcessInfo.processInfo.environment["GRAIN_SHOTS"] {
			try? measured.write(toFile: dir + "/comments.txt", atomically: true, encoding: .utf8)
		}
	}

	/// Signed in, the Notifications tab says how many came since they were
	/// last seen; opened, the badge goes, and they are marked seen
	/// (`updateSeen`), so a fresh launch shows none. The tab's frame and
	/// value go to GRAIN_SHOTS/badge.txt.
	func testNotificationsBadge() throws {
		let bar = app.tabBars.firstMatch
		XCTAssertTrue(bar.waitForExistence(timeout: 10))
		XCTAssertTrue(app.staticTexts["·"].firstMatch.waitForExistence(timeout: 30), "No cards in Home's feed")
		guard app.staticTexts["Your story"].exists else { throw XCTSkip("Signed out: no notifications") }
		sleep(3)
		let tab = bar.buttons["Notifications"]
		var lines = ["launch: tab \(tab.frame) value \"\((tab.value as? String) ?? "")\""]
		shot("badge-launch")
		tab.tap()
		sleep(1)
		lines.append("opened: value \"\((tab.value as? String) ?? "")\"")
		sleep(5)
		shot("badge-notifications")
		bar.buttons["Home"].tap()
		app.terminate()
		app.launch()
		XCTAssertTrue(app.staticTexts["·"].firstMatch.waitForExistence(timeout: 30))
		sleep(5)
		lines.append("relaunched: value \"\((app.tabBars.firstMatch.buttons["Notifications"].value as? String) ?? "")\"")
		shot("badge-relaunch")
		let measured = lines.joined(separator: "\n")
		print("badge:\n" + measured)
		if let dir = ProcessInfo.processInfo.environment["GRAIN_SHOTS"] {
			try? measured.write(toFile: dir + "/badge.txt", atomically: true, encoding: .utf8)
		}
	}

	/// A gallery of several pictures in Home's feed is a carousel: one
	/// picture at a time across the screen, in a frame no taller than 9:16,
	/// dots centred over its foot saying which; a swipe goes on to the next;
	/// a tap opens the gallery, whose pictures are a carousel too. What it
	/// measured goes to GRAIN_SHOTS/carousel.txt.
	func testCarousel() throws {
		XCTAssertTrue(app.staticTexts["·"].firstMatch.waitForExistence(timeout: 30), "No cards in Home's feed")
		let width = app.windows.firstMatch.frame.width
		let dots = app.otherElements.matching(NSPredicate(format: "label BEGINSWITH 'Picture 1 of '")).firstMatch
		for _ in 0..<12 where !(dots.exists && dots.frame.minY > 150 && dots.frame.maxY < 700) {
			app.swipeUp(velocity: .slow)
		}
		XCTAssertTrue(dots.exists, "No gallery of several pictures in Home's feed")
		sleep(2)
		var lines: [String] = []
		func measure(_ where: String) -> CGRect? {
			func all(_ node: XCUIElementSnapshot) -> [XCUIElementSnapshot] { [node] + node.children.flatMap(all) }
			let mark = dots.frame
			let images: [CGRect] = ((try? all(app.snapshot())) ?? []).filter { $0.elementType == .image }.map { $0.frame }
			let page = images.first { (f: CGRect) -> Bool in
				let around = f.minY < mark.minY && f.maxY >= mark.maxY
				return around && abs(f.minX) <= 0.5 && abs(f.width - width) <= 0.5
			}
			lines.append("\(`where`): dots \(mark) centre x \(mark.midX) \"\(dots.label)\"; frame \(page.map { "\($0)" } ?? "none") ratio \(page.map { "\($0.width / $0.height)" } ?? "-") dots above its foot \(page.map { "\($0.maxY - mark.maxY)" } ?? "-")")
			XCTAssertEqual(mark.midX, width / 2, accuracy: 0.5, "The dots aren't centred")
			if let page {
				XCTAssertEqual(page.width, width, accuracy: 0.5, "The frame isn't the screen's width")
				XCTAssertGreaterThanOrEqual(page.width / page.height, 9.0 / 16.0 - 0.01, "The frame is taller than 9:16")
				XCTAssertEqual(page.maxY - mark.maxY, 10, accuracy: 0.5, "The dots aren't 10 above the foot")
			}
			return page
		}
		let page = measure("feed")
		shot("carousel-first")
		guard let page else { return XCTFail("No frame around the dots") }
		// A swipe goes on to the second.
		let middle = app.windows.firstMatch.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: page.midX, dy: page.midY))
		middle.press(forDuration: 0.05, thenDragTo: middle.withOffset(CGVector(dx: -width * 0.6, dy: 0)))
		let second = app.otherElements.matching(NSPredicate(format: "label BEGINSWITH 'Picture 2 of '")).firstMatch
		XCTAssertTrue(second.waitForExistence(timeout: 5), "A swipe didn't go on to the second picture")
		lines.append("after a swipe: \"\(second.label)\"")
		sleep(1)
		shot("carousel-second")
		// A tap opens the gallery, not a lightbox.
		middle.tap()
		XCTAssertTrue(app.navigationBars.buttons.element(boundBy: 0).waitForExistence(timeout: 10))
		sleep(4)
		XCTAssertFalse(app.buttons["Close"].exists, "A tap opened a lightbox")
		if dots.waitForExistence(timeout: 10) { _ = measure("gallery screen") }
		shot("carousel-gallery")
		let measured = lines.joined(separator: "\n")
		print("carousel:\n" + measured)
		if let dir = ProcessInfo.processInfo.environment["GRAIN_SHOTS"] {
			try? measured.write(toFile: dir + "/carousel.txt", atomically: true, encoding: .utf8)
		}
	}

	/// Signed in, Home's feed has "Suggested for you" after its fifth
	/// gallery: a shelf of cards whose Follow buttons stand on one line.
	/// Never taps Follow. What it measured goes to GRAIN_SHOTS/shelf.txt.
	func testSuggestedShelf() throws {
		XCTAssertTrue(app.staticTexts["·"].firstMatch.waitForExistence(timeout: 30), "No cards in Home's feed")
		guard app.staticTexts["Your story"].exists else { throw XCTSkip("Signed out: nothing is suggested") }
		let title = app.staticTexts["Suggested for you"]
		for _ in 0..<30 where !(title.exists && title.frame.minY > 0 && title.frame.minY < 700) {
			app.swipeUp(velocity: .slow)
		}
		XCTAssertTrue(title.exists, "No \"Suggested for you\" in Home's feed")
		// Its title near the top, the shelf under it on screen, moved slowly
		// and held so it stops where it is let go.
		let screen = app.windows.firstMatch
		let off = title.frame.minY - 180
		if abs(off) > 20 {
			let from = screen.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.6))
			from.press(forDuration: 0.1, thenDragTo: from.withOffset(CGVector(dx: 0, dy: -off)), withVelocity: .slow, thenHoldForDuration: 0.5)
		}
		sleep(3)
		// Read from one snapshot, as the feed's lazy rows come and go.
		func all(_ node: XCUIElementSnapshot) -> [XCUIElementSnapshot] { [node] + node.children.flatMap(all) }
		let found = try all(app.snapshot())
		let top = title.frame.maxY
		let follows = found.filter { $0.elementType == .button && $0.label == "Follow" && $0.frame.minY > top && $0.frame.minY < top + 400 }.map(\.frame)
		let texts = found.filter { $0.elementType == .staticText && $0.frame.minY > top && $0.frame.maxY < (follows.first?.minY ?? top + 400) }.map { "\($0.label) \($0.frame)" }
		var lines = ["title \(title.frame)"]
		lines += follows.map { "Follow \($0)" }
		lines += texts
		let measured = lines.joined(separator: "\n")
		print("shelf:\n" + measured)
		if let dir = ProcessInfo.processInfo.environment["GRAIN_SHOTS"] {
			try? measured.write(toFile: dir + "/shelf.txt", atomically: true, encoding: .utf8)
		}
		XCTAssertGreaterThan(follows.count, 1, "Fewer than two Follow buttons on the shelf")
		for frame in follows {
			XCTAssertEqual(frame.minY, follows[0].minY, accuracy: 0.5, "A Follow isn't in line with the first")
		}
		for (a, b) in zip(follows, follows.dropFirst()) {
			XCTAssertEqual(b.midX - a.midX, 152 + 12, accuracy: 0.5, "Cards aren't 152 wide, 12 apart")
		}
		// A card's words are only cut short: no "more" on the shelf.
		let shelfBottom = follows.first?.maxY ?? top + 400
		let mores = found.filter { $0.elementType == .button && $0.label == "more" && $0.frame.minY > top && $0.frame.maxY < shelfBottom }
		XCTAssertTrue(mores.isEmpty, "\(mores.count) cut-short texts on the shelf offer more")
		shot("shelf")

		// A card's face (not its Follow) opens that person's profile.
		let first = follows[0]
		let name = found.first { $0.elementType == .staticText && $0.frame.minY > top && $0.frame.maxY < first.minY && abs($0.frame.midX - first.midX) < 1 }?.label
		let face = found.first { $0.elementType == .image && $0.frame.width >= 60 && $0.frame.minY > top && $0.frame.maxY < first.minY && abs($0.frame.midX - first.midX) < 2 }?.frame
		guard let face, let name else { return XCTFail("No face or name on the first card") }
		screen.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: face.midX, dy: face.midY)).tap()
		sleep(4)
		shot("shelf-tapped")
		XCTAssertTrue(app.staticTexts[name].waitForExistence(timeout: 15), "\(name)'s profile didn't open")
		XCTAssertTrue(app.staticTexts["galleries"].waitForExistence(timeout: 10), "What opened isn't a Grain profile")
		sleep(3)
		shot("shelf-profile")
	}

	/// Signed in, one's own profile offers "Edit profile" where others' offer
	/// Follow; it opens the form filled with one's name, bio and picture.
	/// Never saves: it is cancelled. What it read goes to GRAIN_SHOTS/edit-profile.txt.
	func testEditProfile() throws {
		let bar = app.tabBars.firstMatch
		XCTAssertTrue(bar.waitForExistence(timeout: 10))
		bar.buttons["Profile"].tap()
		guard app.navigationBars.buttons["Settings"].waitForExistence(timeout: 20) else { throw XCTSkip("Signed out: no profile of one's own") }
		let edit = app.buttons["Edit profile"]
		XCTAssertTrue(edit.waitForExistence(timeout: 15), "No \"Edit profile\" on one's own profile")
		XCTAssertFalse(app.buttons["Follow"].exists, "One's own profile offers Follow")
		var lines = ["Edit profile \(edit.frame)"]
		sleep(2)
		shot("edit-profile-button")
		edit.tap()
		let cancel = app.buttons["Cancel"]
		XCTAssertTrue(cancel.waitForExistence(timeout: 10), "The form didn't open")
		sleep(3)
		lines.append("Cancel \(cancel.frame)")
		// At full height: its toolbar near the top of the screen, not halfway down.
		XCTAssertLessThan(cancel.frame.minY, 150, "The form opened as a half sheet")
		for field in app.textFields.allElementsBoundByIndex + app.textViews.allElementsBoundByIndex {
			lines.append("\(field.elementType == .textField ? "field" : "text") \(field.frame) label \"\(field.label)\" value \"\((field.value as? String) ?? "")\"")
			XCTAssertFalse(field.label.isEmpty, "A field of the form has no label to be read by")
		}
		let picture = app.images["The current picture"]
		if picture.exists { lines.append("picture \(picture.frame)") }
		shot("edit-profile-form")
		cancel.tap()
		XCTAssertTrue(cancel.waitForNonExistence(timeout: 5), "Cancel didn't close the form")
		let measured = lines.joined(separator: "\n")
		print("edit-profile:\n" + measured)
		if let dir = ProcessInfo.processInfo.environment["GRAIN_SHOTS"] {
			try? measured.write(toFile: dir + "/edit-profile.txt", atomically: true, encoding: .utf8)
		}
	}

	/// Signed in, someone's profile whose followers one follows says so
	/// under its name ("Followed by …", their faces before it), and opens the
	/// list of them. Tries the authors of Home's feed in turn for one; the
	/// line's frame goes to GRAIN_SHOTS/faces.txt.
	func testKnownFollowers() throws {
		let bar = app.tabBars.firstMatch
		XCTAssertTrue(app.staticTexts["·"].firstMatch.waitForExistence(timeout: 30), "No cards in Home's feed")
		guard app.staticTexts["Your story"].exists else { throw XCTSkip("Signed out: no one's followers are known") }
		sleep(2)
		let known = app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH 'Followed by'")).firstMatch
		var tried: Set<String> = []
		var found: String?
		for _ in 0..<12 where found == nil {
			let authors = app.buttons.allElementsBoundByIndex.filter { $0.frame.minX > 50 && $0.frame.minX < 80 && $0.frame.minY > 250 && $0.frame.maxY < 760 && !tried.contains($0.label) }
			guard let author = authors.first else {
				app.swipeUp(velocity: .slow)
				continue
			}
			let name = author.label
			tried.insert(name)
			author.tap()
			if known.waitForExistence(timeout: 8) {
				found = name
			} else {
				app.navigationBars.buttons.element(boundBy: 0).tap()
				sleep(2)
			}
		}
		guard let found else { throw XCTSkip("None of \(tried.sorted()) has followers one follows") }
		sleep(3)
		let line = known.frame
		let measured = "\(found): \"\(known.label)\" text \(line)"
		print("faces:", measured)
		if let dir = ProcessInfo.processInfo.environment["GRAIN_SHOTS"] {
			try? measured.write(toFile: dir + "/faces.txt", atomically: true, encoding: .utf8)
		}
		shot("faces")
		known.tap()
		sleep(5)
		XCTAssertFalse(known.exists && known.isHittable, "Tapping the line opened nothing")
		shot("known-followers")
		_ = bar
	}

	/// Signed in, one's own profile ends with its panes (Galleries, Favorites,
	/// Stories): a row of equal buttons across the screen, the one chosen
	/// selected, each chosen in turn; someone else's has one pane, so no row.
	/// The frames measured go to GRAIN_SHOTS/profile-panes.txt.
	func testProfilePanes() throws {
		let bar = app.tabBars.firstMatch
		XCTAssertTrue(bar.waitForExistence(timeout: 10))
		bar.buttons["Profile"].tap()
		guard app.navigationBars.buttons["Settings"].waitForExistence(timeout: 20) else { throw XCTSkip("Signed out: no profile of one's own") }
		let labels = ["Galleries", "Favorites", "Stories"]
		let first = app.buttons[labels[0]]
		XCTAssertTrue(first.waitForExistence(timeout: 20), "No panes on one's own profile")
		// The row up the screen, clear of the tab bar: dragged slowly and held,
		// so it stops where it is let go rather than flying off the top.
		let off = first.frame.minY - 160
		if off > 20 {
			let from = app.windows.firstMatch.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.8))
			from.press(forDuration: 0.1, thenDragTo: from.withOffset(CGVector(dx: 0, dy: -off)), withVelocity: .slow, thenHoldForDuration: 0.5)
		}
		sleep(2)
		let width = app.windows.firstMatch.frame.width
		var lines: [String] = []
		for label in labels {
			app.buttons[label].tap()
			sleep(3)
			let buttons = labels.map { app.buttons[$0] }
			let frames = buttons.map(\.frame)
			let chosen = buttons.map(\.isSelected)
			// The pane's first tile right under the row's line.
			let rowBottom = frames[0].maxY
			let firstTile = try self.tile(at: 0, under: rowBottom)
			let gap = firstTile.map { "\($0.minY - rowBottom)" } ?? "-"
			lines.append("\(label) chosen: row bottom \(rowBottom), first tile \(firstTile.map { "\($0)" } ?? "none"), gap \(gap)")
			if let firstTile { XCTAssertEqual(firstTile.minY, rowBottom, accuracy: 0.5, "\(label)'s first tile isn't flush under the row") }
			lines.append("\(label) chosen: " + zip(labels, zip(frames, chosen)).map { "\($0) \($1.0) selected=\($1.1)" }.joined(separator: "  "))
			for (i, frame) in frames.enumerated() {
				XCTAssertEqual(frame.width, width / 3, accuracy: 0.5, "\(labels[i]) isn't a third of the width")
				XCTAssertEqual(frame.minY, frames[0].minY, accuracy: 0.5, "\(labels[i]) isn't on the row")
				if i > 0 { XCTAssertEqual(frame.minX, frames[i - 1].maxX, accuracy: 0.5, "\(labels[i]) doesn't follow \(labels[i - 1])") }
			}
			XCTAssertEqual(frames[0].minX, 0, accuracy: 0.5)
			XCTAssertEqual(frames[2].maxX, width, accuracy: 0.5)
			XCTAssertEqual(chosen, labels.map { $0 == label }, "\(label) isn't the one selected")
			shot("profile-\(label.lowercased())")
		}
		let measured = lines.joined(separator: "\n")
		print("profile-panes:\n" + measured)
		if let dir = ProcessInfo.processInfo.environment["GRAIN_SHOTS"] {
			try? measured.write(toFile: dir + "/profile-panes.txt", atomically: true, encoding: .utf8)
		}

		// A story picked from the Stories pane (its second) opens the archive at it.
		let second = try tile(at: width / 3, under: app.buttons["Stories"].frame.maxY)
		guard let second else { return XCTFail("No second story in the Stories pane") }
		app.windows.firstMatch.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: second.midX, dy: second.midY)).tap()
		let slides = app.images.matching(NSPredicate(format: "value CONTAINS ' of '")).firstMatch
		XCTAssertTrue(slides.waitForExistence(timeout: 15), "The archive didn't open")
		let said = (slides.value as? String) ?? ""
		print("archive:", said)
		if let dir = ProcessInfo.processInfo.environment["GRAIN_SHOTS"] {
			try? said.write(toFile: dir + "/archive.txt", atomically: true, encoding: .utf8)
		}
		XCTAssertTrue(said.hasSuffix("2 of \(said.split(separator: " ").last ?? "")"), "The archive didn't open at the second story: \(said)")
		shot("archive-second")
		app.navigationBars.buttons.element(boundBy: 0).tap()

		// Someone else's: an author of Home's feed, whose one pane has no row.
		bar.buttons["Home"].tap()
		XCTAssertTrue(app.staticTexts["·"].firstMatch.waitForExistence(timeout: 30), "No cards in Home's feed")
		sleep(2)
		let author = app.buttons.allElementsBoundByIndex.first { $0.frame.minX > 50 && $0.frame.minX < 80 && $0.frame.minY > 300 && $0.frame.maxY < 760 }
		guard let author else { return XCTFail("No author in Home's feed") }
		let name = author.label
		author.tap()
		XCTAssertTrue(app.navigationBars.buttons.element(boundBy: 0).waitForExistence(timeout: 10))
		sleep(4)
		for _ in 0..<3 { app.swipeUp(velocity: .slow) }
		sleep(2)
		XCTAssertFalse(app.buttons["Galleries"].exists, "\(name)'s profile has a row for one pane")
		XCTAssertFalse(app.buttons["Favorites"].exists, "\(name)'s profile has Favorites")
		shot("profile-other")
	}

	/// The frame of a pane's tile starting at `x`, its top within a little
	/// of `top` (the row's line), read from one snapshot.
	private func tile(at x: CGFloat, under top: CGFloat) throws -> CGRect? {
		func all(_ node: XCUIElementSnapshot) -> [XCUIElementSnapshot] { [node] + node.children.flatMap(all) }
		let frames: [CGRect] = try all(app.snapshot()).map { $0.frame }
		let tiles: [CGRect] = frames.filter { (f: CGRect) -> Bool in
			let left = abs(f.minX - x) < 2
			let sized = f.width > 100 && f.width < 140
			let under = f.minY >= top - 1 && f.minY < top + 60
			return left && sized && under
		}
		return tiles.min { $0.minY < $1.minY }
	}

	/// Signed in, one's own story, the strip's first, opens over the tabs:
	/// with none, saying so, with a way to add to it.
	func testOpeningYourStory() throws {
		XCTAssertTrue(app.staticTexts["·"].firstMatch.waitForExistence(timeout: 30), "No cards in Home's feed")
		sleep(2)
		guard app.staticTexts["Your story"].exists else { throw XCTSkip("Signed out: no story of one's own") }
		let faces = app.images.allElementsBoundByIndex.filter { $0.frame.width >= 60 && $0.frame.width <= 100 && $0.frame.minY < 400 && $0.frame.minX >= 0 }
		guard let face = faces.first else { return XCTFail("No story in Home's strip") }
		face.tap()
		XCTAssertTrue(app.buttons["Close"].waitForExistence(timeout: 10), "Your story didn't open")
		sleep(4)
		shot("your-story")
		app.buttons["Close"].tap()
	}

	/// Signed in, someone's story has its ⋯ at the end of its top row, just
	/// before the ✕; open, the story waits under it rather than going on.
	func testStoryMenu() throws {
		XCTAssertTrue(app.staticTexts["·"].firstMatch.waitForExistence(timeout: 30), "No cards in Home's feed")
		sleep(2)
		guard app.staticTexts["Your story"].exists else { throw XCTSkip("Signed out: a story has no menu") }
		let frames: [CGRect] = app.images.allElementsBoundByIndex.map(\.frame)
		let faces = frames.filter { (frame: CGRect) -> Bool in
			frame.width >= 60 && frame.width <= 100 && frame.minY < 400 && frame.minX >= 100
		}
		guard let face = faces.first else { return XCTFail("No one's story in Home's strip") }
		app.windows.firstMatch.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: face.midX, dy: face.midY)).tap()
		let close = app.buttons["Close"]
		XCTAssertTrue(close.waitForExistence(timeout: 10), "The stories didn't open")
		sleep(2)
		let more = app.buttons.matching(NSPredicate(format: "label != 'Close'")).allElementsBoundByIndex.first { $0.frame.minY < 160 && $0.frame.midX > close.frame.minX - 80 && $0.frame.midX < close.frame.minX }
		guard let more else { return XCTFail("No ⋯ before the ✕") }
		// Measured with the menu closed: on one line, the ⋯ just before the ✕,
		// both 44-point targets, their glyphs centred in them 36 points apart.
		let dots = more.frame
		let cross = close.frame
		let measured = "⋯ \(dots)  ✕ \(cross)  centres y \(dots.midY) / \(cross.midY)  centres x \(dots.midX) / \(cross.midX)  overlap \(dots.maxX - cross.minX)"
		print("story-row:", measured)
		if let dir = ProcessInfo.processInfo.environment["GRAIN_SHOTS"] {
			try? measured.write(toFile: dir + "/story-row.txt", atomically: true, encoding: .utf8)
		}
		XCTAssertEqual(dots.width, 44, accuracy: 0.5, "The ⋯ isn't a 44-point target")
		XCTAssertEqual(dots.height, 44, accuracy: 0.5, "The ⋯ isn't a 44-point target")
		XCTAssertEqual(dots.midY, cross.midY, accuracy: 1, "The ⋯ and the ✕ aren't on one line")
		XCTAssertEqual(cross.midX - dots.midX, 36, accuracy: 1, "The ⋯ isn't just before the ✕")
		shot("story-row")
		more.tap()
		sleep(1)
		shot("story-menu")
		sleep(6)
		shot("story-menu-later")
	}

	/// A story of Home's strip opens the stories over the tabs; dragged
	/// sideways past a quarter of the width it goes on to the next person's;
	/// dragged down it closes. Midway through the sideways drag it holds a
	/// moment, and leaves GRAIN_SHOTS/holding for a screenshot from outside
	/// (`xcrun simctl io booted screenshot`), as XCUITest takes none mid-drag.
	func testPagingStories() {
		XCTAssertTrue(app.staticTexts["·"].firstMatch.waitForExistence(timeout: 30), "No cards in Home's feed")
		sleep(2)
		// Someone's story, not your own (signed in, the strip's first), which may have none.
		let yours = app.staticTexts["Your story"].exists
		let faces = app.images.allElementsBoundByIndex.filter { $0.frame.width >= 60 && $0.frame.width <= 100 && $0.frame.minY < 400 && $0.frame.minX >= (yours ? 100 : 0) }
		guard let face = faces.first else { return XCTFail("No story in Home's strip") }
		face.tap()
		let close = app.buttons["Close"]
		XCTAssertTrue(close.waitForExistence(timeout: 10), "The stories didn't open")
		sleep(4)
		shot("story")

		let screen = app.windows.firstMatch
		let from = screen.coordinate(withNormalizedOffset: CGVector(dx: 0.85, dy: 0.6))
		let to = screen.coordinate(withNormalizedOffset: CGVector(dx: 0.45, dy: 0.6))
		if let dir = ProcessInfo.processInfo.environment["GRAIN_SHOTS"] {
			FileManager.default.createFile(atPath: dir + "/holding", contents: Data())
		}
		from.press(forDuration: 0.05, thenDragTo: to, withVelocity: .slow, thenHoldForDuration: 4)
		sleep(3)
		shot("story-next")
		XCTAssertTrue(close.exists, "The stories closed on a sideways drag")

		let top = screen.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.35))
		top.press(forDuration: 0.05, thenDragTo: screen.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.95)))
		XCTAssertTrue(close.waitForNonExistence(timeout: 5), "A drag down didn't close the stories")
		shot("story-closed")
	}

	/// Home's bar buttons sit in the navigation bar, nothing of them above
	/// the stories strip; someone's profile has Follow across its width and
	/// its ⋯ at the avatar row's trailing edge, a 44 point target, centred on
	/// the avatar. What it measured goes to GRAIN_SHOTS/profile-look.txt.
	func testProfileLook() throws {
		XCTAssertTrue(app.staticTexts["·"].firstMatch.waitForExistence(timeout: 30), "No cards in Home's feed")
		sleep(2)
		let nav = app.navigationBars.firstMatch
		let barButtons = nav.buttons.allElementsBoundByIndex.filter { $0.frame.minX > 200 }
		var lines = ["nav bar \(nav.frame)"] + barButtons.map { "bar button \"\($0.label)\" \($0.frame)" }
		shot("look-home")
		let author = app.buttons.allElementsBoundByIndex.first { $0.frame.minX > 50 && $0.frame.minX < 80 && $0.frame.minY > 250 && $0.frame.maxY < 760 }
		guard let author else { return XCTFail("No author in Home's feed") }
		author.tap()
		let more = app.buttons["More"].firstMatch
		XCTAssertTrue(more.waitForExistence(timeout: 15), "No ⋯ on the profile")
		sleep(3)
		let window = app.windows.firstMatch.frame
		lines.append("window \(window)")
		lines.append("⋯ \(more.frame)")
		let follow = app.buttons["Follow"].firstMatch
		if follow.exists { lines.append("Follow \(follow.frame)") }
		let avatar = app.images.allElementsBoundByIndex.first { $0.frame.width >= 70 && $0.frame.width <= 90 && $0.frame.minY < 300 }
		if let avatar { lines.append("avatar \(avatar.frame)") }
		for tab in ["Galleries", "Favorites", "Stories"] where app.buttons[tab].exists {
			lines.append("tab \(tab) \(app.buttons[tab].frame) selected \(app.buttons[tab].isSelected)")
		}
		shot("look-profile")
		// One's own, signed in: no large title, the gear a bar button, Edit profile across.
		app.tabBars.firstMatch.buttons["Profile"].tap()
		let settings = app.navigationBars.buttons["Settings"]
		if settings.waitForExistence(timeout: 20) {
			sleep(3)
			lines.append("own: settings \(settings.frame)")
			lines.append("own: large title \(app.navigationBars.staticTexts["Profile"].exists)")
			let edit = app.buttons["Edit profile"]
			if edit.exists { lines.append("own: Edit profile \(edit.frame)") }
			let ownMore = app.buttons["More"].firstMatch
			if ownMore.exists { lines.append("own: ⋯ \(ownMore.frame)") }
			let ownAvatar = app.images.allElementsBoundByIndex.first { $0.frame.width >= 70 && $0.frame.width <= 90 && $0.frame.minY < 300 }
			if let ownAvatar { lines.append("own: avatar \(ownAvatar.frame)") }
			for tab in ["Galleries", "Favorites", "Stories"] where app.buttons[tab].exists {
				lines.append("own: tab \(tab) \(app.buttons[tab].frame) selected \(app.buttons[tab].isSelected)")
			}
			shot("look-own-profile")
			XCTAssertFalse(app.navigationBars.staticTexts["Profile"].exists, "A title over one's own profile")
			if edit.exists { XCTAssertGreaterThan(edit.frame.width, window.width - 60, "Edit profile doesn't span the profile") }
		}
		let measured = lines.joined(separator: "\n")
		print("profile-look:\n" + measured)
		if let dir = ProcessInfo.processInfo.environment["GRAIN_SHOTS"] {
			try? measured.write(toFile: dir + "/profile-look.txt", atomically: true, encoding: .utf8)
		}
		XCTAssertGreaterThanOrEqual(more.frame.width, 44)
		XCTAssertGreaterThan(more.frame.maxX, window.maxX - 30, "The ⋯ isn't at the row's trailing edge")
		if let avatar { XCTAssertEqual(more.frame.midY, avatar.frame.midY, accuracy: 2, "The ⋯ isn't centred on the avatar") }
		if follow.exists { XCTAssertGreaterThan(follow.frame.width, window.width - 60, "Follow doesn't span the profile") }
	}

	private func shot(_ name: String) {
		let png = XCUIScreen.main.screenshot().pngRepresentation
		let attachment = XCTAttachment(data: png, uniformTypeIdentifier: "public.png")
		attachment.name = name
		attachment.lifetime = .keepAlways
		add(attachment)
		guard let dir = ProcessInfo.processInfo.environment["GRAIN_SHOTS"] else { return }
		try? FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
		try? png.write(to: URL(fileURLWithPath: dir).appendingPathComponent("\(name).png"))
	}
}

/// What the pasteboard held, read off the main thread.
private final class Copied: @unchecked Sendable {
	var text = ""
}
