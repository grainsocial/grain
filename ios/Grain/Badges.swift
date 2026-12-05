import HUDKit
import SwiftUI
import UserNotifications

/// The tabs' badges, as the web shell counts them (HUD's web/shell
/// Shell.svelte): each tab with a `badge` (Notifications, Messages) shows
/// the count its call answers, for the account the shell started as. None
/// on the tab on show (`shown`), whose list is on screen, and cleared as a
/// tab is chosen. Counted at first and as the app comes to the front
/// (`countAll`), each minute (`minute`: but a badge with `on` while the
/// app's event source answers), a moment after a procedure call
/// (`countSoon`), and a badge with `on` a moment after an entry of the
/// source it fits (`listen`). One count of a tab out at a time: one asked
/// for meanwhile is made once it answers. `ask` makes a call as the account
/// and answers its `structuredContent`; nil where it fails, or the account
/// changed. The app's icon is badged with the `icon` tab's count
/// (Notifications'), as grain-ios's is.
@MainActor @Observable
final class Badges {
	/// How long after an entry, or a procedure call, a badge is counted: one count for a burst.
	static let soon: Duration = .milliseconds(500)

	private var counts: [Int: Int] = [:] {
		didSet {
			guard let icon, counts[icon] != oldValue[icon] else { return }
			UNUserNotificationCenter.current().setBadgeCount(counts[icon] ?? 0)
		}
	}
	private let tabs: [GrainConfig.Tab]
	private let icon: Int?
	private let shown: @MainActor () -> Int
	private let ask: @MainActor (Call) async -> JSON?
	@ObservationIgnored private var counting: Set<Int> = []
	@ObservationIgnored private var again: Set<Int> = []
	@ObservationIgnored private var soon: [Int: Task<Void, Never>] = [:]

	init(tabs: [GrainConfig.Tab], icon: Int?, shown: @escaping @MainActor () -> Int, ask: @escaping @MainActor (Call) async -> JSON?) {
		self.tabs = tabs
		self.icon = icon
		self.shown = shown
		self.ask = ask
		if icon != nil { UNUserNotificationCenter.current().setBadgeCount(0) }
	}

	/// A tab's count: 0 for one without a badge, or none counted yet.
	subscript(tab: Int) -> Int { counts[tab] ?? 0 }

	/// A tab chosen: what it counts is on screen.
	func clear(_ tab: Int) {
		counts[tab] = nil
	}

	/// A tab's badge, as its call answers it; the call failing, it stays as it was.
	func count(_ tab: Int) async {
		guard tabs.indices.contains(tab), let badge = tabs[tab].badge else { return }
		guard counting.insert(tab).inserted else {
			again.insert(tab)
			return
		}
		let answer = await ask(badge.call)
		counting.remove(tab)
		if let found = (answer?["response"] ?? answer)?.at(badge.count)?.number {
			counts[tab] = tab == shown() ? 0 : Int(found)
		}
		if again.remove(tab) != nil { await count(tab) }
	}

	/// Every badge counted.
	func countAll() {
		for tab in tabs.indices {
			Task { await count(tab) }
		}
	}

	/// The minute's counts: a badge with `on` only while the source does not answer (`sourced` false).
	func minute(sourced: Bool) {
		for (tab, plan) in tabs.enumerated() where plan.badge != nil && !(sourced && plan.badge?.on != nil) {
			Task { await count(tab) }
		}
	}

	/// A tab's badge counted `Badges.soon` from now, once for all asked meanwhile; every badge without a tab.
	func countSoon(_ tab: Int? = nil) {
		guard let tab else { return tabs.indices.forEach { countSoon($0) } }
		guard tabs.indices.contains(tab), tabs[tab].badge != nil, soon[tab] == nil else { return }
		soon[tab] = Task {
			try? await Task.sleep(for: Self.soon)
			soon[tab] = nil
			await count(tab)
		}
	}

	/// Each badge with `on` counted soon after an answer of `loop`'s holding an entry it fits, or with `gap`.
	func listen(_ loop: EventLoop) {
		for (tab, plan) in tabs.enumerated() {
			guard let on = plan.badge?.on else { continue }
			loop.listen(on: on) { [weak self] in self?.countSoon(tab) }
		}
	}
}
