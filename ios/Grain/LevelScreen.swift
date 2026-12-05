import HUDKit
import SwiftUI

/// One level of a tab's stack, as the web shell's:
/// its call's answer drawn by HUDKit's TreeView, its `Bar` lifted into the
/// navigation bar, a page more loaded as the foot of its list comes near
/// (HUDKit's `PageFoot`), pulled down to read it afresh; while it loads,
/// its tree as last drawn, else its screen's skeleton as last drawn. Each
/// time it shows (opened, gone back to, its tab chosen again) its call is
/// read afresh, a thin line moving under the bar meanwhile, and the answer
/// drawn in place of what was, where it was scrolled; a read afresh that
/// fails leaves what is drawn, saying so in a small button that tries
/// again. What opens from it is pushed on the tab's stack; a tab chosen in
/// it swaps its call in, the tree staying until the answer comes, its page
/// list a skeleton once that is slow. A call that needs an account says so,
/// with a way to sign in; one refused for want of a permission asks as
/// HUDKit's `PermissionAsk`: a permission set's, which the account's server
/// grants shortly, with Try again; one the app asks for itself with Sign in
/// again, the same account, back on this screen.
struct LevelScreen: View {
	let level: Level
	let shell: Shell
	let tab: Int
	/// Drawn in a sheet: what opens from it opens on the tab's stack, the
	/// sheet and the stories closed; a tab chosen in it stays in the sheet.
	var inSheet = false
	@State private var context = ViewContext()
	/// What is drawn: the level's answer its context was wired for, so a
	/// tree never draws with the wiring of the one before it.
	@State private var shown: Drawn?
	/// Pulled down to read it afresh: the pull's spinner shows, not the line.
	@State private var pulled = false
	/// On screen: opened, gone back to, its tab chosen; not under another screen, or in a tab left.
	@State private var front = false
	/// False pushed over the tab's root, where the feeds strip draws nothing (`Drawn.leadsWithBleed`).
	@Environment(\.stackRoot) private var stackRoot
	@Environment(\.webAuthenticationSession) private var web

	var body: some View {
		Group {
			if let via = level.permission {
				let screen = level.title ?? shell.config.tabs[tab].label
				switch via {
				case .set:
					PermissionAsk(app: shell.config.name, screen: screen, retry: { [level, shell] in await level.load(shell.client, retry: true) })
				case .direct:
					PermissionAsk(app: shell.config.name, screen: screen, signInAgain: { [level, shell, web] in
						Task { await shell.signInAgain(reading: level, using: web) }
					})
				}
			} else if !level.needsSignIn, let drawn = shown, drawn.pagesItself {
				ResultView(drawn: drawn, context: context, onRetry: retry)
			} else {
				ScrollView {
					LazyVStack(alignment: .leading, spacing: Space.s3) {
						if level.needsSignIn {
							SignInAsk(shell: shell, words: "Sign in to see this")
						} else if let drawn = shown {
							ResultView(drawn: drawn, context: context, onRetry: retry)
							// No page more of a list on its way out.
							if !level.swapping { foot }
						} else {
							// Its screen as last drawn, shown once the load is slow.
							SkeletonView(node: Skeleton.recall(level.call), delayed: true)
						}
					}
					.frame(maxWidth: .infinity, alignment: .leading)
					.padding(.horizontal, Space.s3)
					.environment(\.listBleed, Space.s3)
					// A place's map first meets the bar, pinned or not, and its skeleton's while it loads: no padding over it.
					.padding(.top, leadsWithBleed ? 0 : Space.s2)
					.padding(.bottom, Space.s2)
				}
			}
		}
		.hudText()
		.background(.tileSurface)
		// Over what is drawn, so marking it moves nothing.
		.overlay(alignment: .top) {
			if level.refreshing && !pulled {
				RefreshingLine()
			} else if let error = level.refreshError, !level.refreshing {
				RefreshFailed(error: error, retry: retry)
			}
		}
		.refreshable {
			level.told = []
			pulled = true
			await level.load(shell.client)
			pulled = false
		}
		// Read afresh each time it shows, a load kept going as it is covered.
		.task(id: ObjectIdentifier(level)) {
			let level = level
			let client = shell.client
			Task { await level.load(client) }
		}
		// Each answer (a tab's swapped in, a page more, a read afresh) drawn once its context is wired for it,
		// as read anew: a list's `shown` (notifications marked seen) is called for it.
		.onChange(of: Answer(level: ObjectIdentifier(level), count: level.answers), initial: true) {
			configure()
			context.read = level.answers
			shown = level.drawn
		}
		// A tab's call slow to come: the page list a skeleton, the rest as it is.
		.onChange(of: level.slow && level.swapping, initial: true) { _, slow in context.pending = slow }
		// An account's row read (its name, its picture): Settings' Accounts draws it.
		.onChange(of: shell.accounts) { context.accounts = level.viewer == nil ? nil : shell.hostAccounts }
		// In front only while it shows: a list's `shown` waits under another screen, or in a tab left.
		.onAppear {
			context.active = true
			front = true
		}
		.onDisappear {
			context.active = false
			front = false
			Task { await shell.feedback.flush() }
		}
		// While it shows, a tree with `events` (a conversation, the inbox) is read again, in place, as the app's
		// event source answers an entry it fits, or a gap: the source asked as often as it says meanwhile.
		.task(id: Listening(level: ObjectIdentifier(level), events: front ? shown?.events : nil)) {
			guard front, let events = shown?.events, let loop = shell.events else { return }
			let level = level
			let client = shell.client
			let id = loop.listen(on: events.on, every: events.every) { Task { try? await level.reload(client) } }
			while !Task.isCancelled {
				try? await Task.sleep(for: .seconds(3600))
			}
			loop.unlisten(id)
		}
	}

	private var retry: () -> Void {
		let level = level
		let client = shell.client
		return { Task { await level.load(client) } }
	}

	/// Whether what is drawn, or the skeleton drawn while it loads, leads with what bleeds.
	private var leadsWithBleed: Bool {
		if level.needsSignIn { return false }
		if let shown { return shown.leadsWithBleed(root: stackRoot) }
		return Skeleton.leadsWithBleed(Skeleton.recall(level.call), root: stackRoot)
	}

	/// Its page more: HUDKit's foot, asking as it comes near the bottom and
	/// again as each page comes while it is still near, its next read with
	/// its loading as `loadMore` leaves them (not the tree drawn a moment before).
	private var foot: some View {
		PageFoot(next: level.drawn?.nextPage, loading: level.loadingMore, error: level.moreError) { await level.loadMore(shell.client) }
	}

	private func configure() {
		let shell = shell
		let level = level
		let tab = tab
		if inSheet {
			context.wire(
				level: level,
				shell: shell,
				open: { shell.openFromSheet($0, in: tab) },
				root: nil,
				replace: { shell.replace(level, with: $0) },
				pages: nil,
				sheet: { shell.openSheet($0, in: tab) },
				leave: { shell.sheet = nil },
				wrote: { shell.wrote(on: level, in: tab) }
			)
		} else {
			context.wire(
				level: level,
				shell: shell,
				open: { shell.open($0, in: tab) },
				root: { shell.openInRoot($0, in: tab) },
				replace: { shell.replace(level, with: $0) },
				pages: { shell.openStories($0, in: tab) },
				sheet: { shell.openSheet($0, in: tab) },
				leave: { shell.leave(level, in: tab) },
				wrote: { shell.wrote(on: level, in: tab) }
			)
		}
	}
}

/// Which answer of which level a screen draws: its context is wired afresh as it changes.
struct Answer: Hashable {
	let level: ObjectIdentifier
	let count: Int
}

/// What a screen listens to the app's event source for: its level's tree's `events`, while it shows.
struct Listening: Equatable {
	let level: ObjectIdentifier
	let events: TreeEvents?
}

extension ViewContext {
	/// Wire it for `level`'s result, as the HUD app wires its own
	/// (HUD's ios/App/StepScreen.swift): its trust, where its clicks go (`open`, a
	/// call asked for in its tab's root's place to `root`, a tab's call to
	/// `replace`, a `pages` list's item to `pages`, a sheet's
	/// call to `sheet`), how its screen closes after an action that leaves
	/// (`leave`), and what its feed is told. Writes need the account: a
	/// result made as none draws no actions, no forms and no Sign out; each
	/// done (an action, a tool that writes) is told (`wrote`); after a
	/// procedure called (as updateSeen), every badge is counted again, a
	/// moment later. A view's Sign out (`{host: signOut}`) signs the shell out,
	/// and its `Accounts` lists the accounts kept on the device, switching
	/// and adding through the shell; signed out, a form's Sign in to comment
	/// (a Compose's `signIn`) asks the shell to sign in.
	@MainActor
	func wire(
		level: Level,
		shell: Shell,
		open: @escaping @MainActor (Call) -> Void,
		root: (@MainActor (Call) -> Void)?,
		replace: @escaping @MainActor (Call) -> Void,
		pages: (@MainActor (Pages) -> Void)?,
		sheet: (@MainActor (Call) -> Void)?,
		leave: @escaping @MainActor () -> Void,
		wrote: @escaping @MainActor () -> Void
	) {
		let ui: JSON? = if case .tree(let ui) = level.drawn { ui } else { nil }
		trusted = ui?["trusted"] == .bool(true)
		// An account a mention names opens in the app the tree is of, where
		// it has a page (`ui.people`), else across its apps.
		let people = ui?["people"]?.string
		onOpenActor = { actor in
			if let people {
				open(Call("describe_app", ["domain": .string(people), "actor": .string(actor)]))
			} else {
				open(Call("describe_repo", ["actor": .string(actor)]))
			}
		}
		onOpenLink = { shell.openLink($0) }
		onReplace = replace
		onLeave = leave
		onSheet = sheet
		// A call asked for in the tab's root's place (My feeds' feeds); in a sheet, as any.
		if let root {
			onRoot = { call, _ in root(call) }
		} else {
			onRoot = nil
		}
		player = shell.player
		playerOrigin = AnyHashable(level)
		if level.viewer == nil {
			onAction = nil
			onTool = nil
			onUpload = nil
			onHost = nil
			onSignIn = { shell.askSignIn() }
			accounts = nil
		} else {
			onSignIn = nil
			accounts = shell.hostAccounts
			onHost = { what in
				switch what {
				case .signOut: Task { await shell.signOut() }
				}
			}
			onAction = { (call: ActionCall) async throws -> String? in
				let result = try await shell.client.call(call.tool)
				if result.isError { throw HUDError.tool(result.text.isEmpty ? "The action failed." : result.text) }
				wrote()
				// Notifications marked seen, a conversation read: the badges count afresh. A setting set: the scheme too, and Home's root (the first feed pinned, My feeds reordered).
				if case .call(let method, _, _) = call {
					shell.badges.countSoon()
					if method == shell.config.scheme?.after { Task { await shell.refreshScheme() } }
					Task { await shell.rechoose(after: method) }
				}
				return result.created
			}
			onTool = { call in
				let result = try await shell.client.call(call)
				if result.isError { throw HUDError.tool(result.text.isEmpty ? "HUD couldn't do that." : result.text) }
				if LastTree.writes.contains(call.name) { wrote() }
				return result.structuredContent ?? [:]
			}
			if let session = shell.session {
				let uploads = WorkspaceClient(base: shell.serverURL, session: session)
				onUpload = { bytes, progress in
					try await uploads.uploadBlob(bytes) { fraction in Task { @MainActor in progress(fraction) } }
				}
			} else {
				onUpload = nil
			}
		}
		onMore = {
			await level.loadMore(shell.client)
			if let error = level.moreError { throw HUDError.tool(error) }
		}
		onReload = { try await shell.reload(level) }
		// A list that pages itself (a profile's panes, Explore's recent galleries), signed in or not.
		onListMore = { call in try Drawn(await shell.client.call(call)).listPage() }
		wire(report: ui?["report"], level: level, shell: shell, open: open, pages: pages)
	}

	/// What a tree's feed is told (`ui.report`, `{ feed, seen }`), where
	/// `seen` says it may be: each item's `report` as it comes on screen, as
	/// it is opened, and with the event of an interaction it asks for.
	@MainActor
	private func wire(report: JSON?, level: Level, shell: Shell, open: @escaping @MainActor (Call) -> Void, pages: (@MainActor (Pages) -> Void)?) {
		guard let feed = report?["feed"]?.string, report?["seen"] == .bool(true) else {
			onCall = { call, _ in open(call) }
			if let pages { onPages = { found, _ in pages(found) } } else { onPages = nil }
			onSeen = nil
			onInteraction = nil
			return
		}
		let opened = { (report: JSON?) in
			if let report { shell.feedback.add(feed, report.merged(with: ["event": .string(Interactions.clickthrough)])) }
		}
		onCall = { call, report in
			opened(report)
			open(call)
		}
		if let pages {
			onPages = { found, report in
				opened(report)
				pages(found)
			}
		} else {
			onPages = nil
		}
		onSeen = { report in
			guard let uri = report["item"]?.string, !level.told.contains(uri) else { return }
			level.told.insert(uri)
			shell.feedback.add(feed, report.merged(with: ["event": .string(Interactions.seen)]))
		}
		onInteraction = { event, report in
			try await shell.feedback.now(feed, report.merged(with: ["event": .string(event)]))
		}
	}
}

/// Asking to sign in, in place of what needs an account.
struct SignInAsk: View {
	let shell: Shell
	let words: String

	var body: some View {
		ContentUnavailableView {
			Label(words, systemImage: "person.crop.circle.badge.questionmark")
		} description: {
			Text("This needs your account.")
		} actions: {
			if !shell.signedIn {
				Button("Sign in") { shell.askSignIn() }
					.buttonStyle(.borderedProminent)
			}
		}
		.frame(maxWidth: .infinity)
		.padding(.top, Space.s5)
	}
}

/// A level's tree being read afresh: a short stroke of the tint moving
/// along a thin line under the bar, over what is drawn.
struct RefreshingLine: View {
	@State private var along = false

	var body: some View {
		GeometryReader { box in
			Capsule()
				.fill(.tint)
				.frame(width: box.size.width / 4, height: 2)
				.offset(x: along ? box.size.width : -box.size.width / 4)
		}
		.frame(height: 2)
		.clipped()
		.allowsHitTesting(false)
		.onAppear {
			withAnimation(.easeInOut(duration: 0.9).repeatForever(autoreverses: false)) { along = true }
		}
		.accessibilityElement()
		.accessibilityLabel("Refreshing")
	}
}

/// A level's tree not read afresh: what is drawn stays, and a small
/// button over its top says so and tries again.
struct RefreshFailed: View {
	let error: String
	let retry: () -> Void

	var body: some View {
		Button(action: retry) {
			Label("Couldn't refresh", systemImage: "arrow.clockwise")
				.font(.caption)
				.padding(.horizontal, Space.s3)
				.padding(.vertical, Space.s1)
				.background(.thinMaterial, in: Capsule())
		}
		.buttonStyle(.plain)
		.foregroundStyle(.secondary)
		.padding(.top, Space.s2)
		.accessibilityHint(error)
	}
}
