import XCTest

/// Grain's Locations, from Explore's Places "See all", signed in or not: a
/// map of every place (about a thousand) over the top places' cards. How
/// long it takes to show its map and first pins, and that a pin opens its
/// place, go to GRAIN_SHOTS/locations.txt, with its screens.
final class LocationsTests: XCTestCase {
	private var app: XCUIApplication!
	private var said: [String] = []

	override func setUp() {
		continueAfterFailure = false
		let env = ProcessInfo.processInfo.environment
		app = XCUIApplication()
		app.launchArguments = env["GRAIN_SERVER"].map { ["-server", $0] } ?? []
		app.launch()
	}

	func testLocationsMapsEveryPlaceAndAPinOpensIt() throws {
		// A teardown block, as a failed assertion stops the test past any `defer`.
		addTeardownBlock { self.write() }
		let bar = app.tabBars.firstMatch
		XCTAssertTrue(bar.waitForExistence(timeout: 10))
		bar.buttons["Explore"].tap()
		let seeAll = app.buttons.matching(NSPredicate(format: "label == 'See all'"))
		XCTAssertTrue(seeAll.element(boundBy: 1).waitForExistence(timeout: 30), "No Places See all")
		let started = Date()
		seeAll.element(boundBy: 1).tap()
		// Screens alone, every half second: no accessibility snapshot, whose
		// cost (seconds, with a thousand pins) is the test's, not the app's.
		for i in 1...8 {
			usleep(500_000)
			shot("after-\(String(format: "%.1f", Date().timeIntervalSince(started)))s-\(i)")
		}
		let map = app.descendants(matching: .any)["map"]
		XCTAssertTrue(map.waitForExistence(timeout: 60), "No map")
		// Gatherings tapped into until a place's own pin shows on the map, which opens its galleries.
		var pin: (label: String, at: CGPoint)?
		for taps in 0..<5 {
			let seen = try marks(app.snapshot())
			let frame = seen.map
			let inside = { (f: CGRect) in frame.insetBy(dx: 8, dy: 8).contains(CGPoint(x: f.midX, y: f.midY)) }
			let gatherings = seen.gatherings.filter { inside($0.frame) }
			// A place gathered into another keeps its view, under the gathering.
			let pins = seen.pins.filter { pin in
				inside(pin.frame) && !pin.label.isEmpty && !seen.gatherings.contains { $0.frame.insetBy(dx: -6, dy: -6).intersects(pin.frame) }
			}
			note("after \(taps) taps: map \(frame), \(seen.pins.count) pins (\(pins.count) on it) and \(seen.gatherings.count) gatherings (\(gatherings.count) on it): \(gatherings.prefix(6).map(\.label))")
			if let first = pins.first {
				pin = (first.label, CGPoint(x: first.frame.midX, y: first.frame.midY))
				break
			}
			guard let gathering = gatherings.first else { break }
			tap(at: CGPoint(x: gathering.frame.midX, y: gathering.frame.midY))
			sleep(2)
			shot("closer-\(taps + 1)")
		}
		guard let pin else { return XCTFail("No place's pin on the map") }
		let name = pin.label.components(separatedBy: ", ").dropLast().joined(separator: ", ")
		note("tapping \(pin.label) at \(pin.at)")
		let tapped = Date()
		tap(at: pin.at)
		for i in 1...6 {
			usleep(500_000)
			shot("opened-\(String(format: "%.1f", Date().timeIntervalSince(tapped)))s-\(i)")
		}
		let first = name.components(separatedBy: ", ")[0]
		let header = app.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", first)).firstMatch
		XCTAssertTrue(header.waitForExistence(timeout: 60), "The pin didn't open \(name)")
		note("\(name)'s page: \(header.label) at \(header.frame), found \(Self.seconds(since: tapped)) s after the tap")
		shot("location")
	}

	/// The map's frame, and its pins and gatherings, each its label and frame, in one snapshot.
	private func marks(_ root: XCUIElementSnapshot) -> (map: CGRect, pins: [(label: String, frame: CGRect)], gatherings: [(label: String, frame: CGRect)]) {
		var found: (map: CGRect, pins: [(label: String, frame: CGRect)], gatherings: [(label: String, frame: CGRect)]) = (.zero, [], [])
		func walk(_ node: XCUIElementSnapshot) {
			switch node.identifier {
			case "map": found.map = node.frame
			case "map-pin": found.pins.append((node.label, node.frame))
			case "map-gathering": found.gatherings.append((node.label, node.frame))
			default: break
			}
			node.children.forEach(walk)
		}
		walk(root)
		return found
	}

	private func tap(at point: CGPoint) {
		app.coordinate(withNormalizedOffset: .zero).withOffset(CGVector(dx: point.x, dy: point.y)).tap()
	}

	private static func seconds(since start: Date) -> String {
		String(format: "%.2f", Date().timeIntervalSince(start))
	}

	private func note(_ line: String) {
		said.append(line)
	}

	private func write() {
		guard let dir = ProcessInfo.processInfo.environment["GRAIN_SHOTS"] else { return }
		try? FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
		try? said.joined(separator: "\n").write(toFile: "\(dir)/locations.txt", atomically: true, encoding: .utf8)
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
