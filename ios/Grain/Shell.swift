import AuthenticationServices
import HUDKit
import SwiftUI

/// The app's state, as the web shell's: the server it
/// calls, the accounts kept on the device and the one in use, if any, the
/// tab chosen, and each tab's navigation stack: its root, the tab's call
/// (its guest call signed out), and the levels opened over it. Signing in
/// or out, or switching accounts, starts every tab afresh.
@MainActor @Observable
final class Shell {
	let config = GrainConfig.bundled
	/// The HUD server whose tools are called: the one `-server <url>` names
	/// at launch, else the build's (`defaultServer`).
	let serverURL = Shell.chosenServer()
	/// What a view's player plays through: one for the app.
	let player = AudioPlayer()
	/// Push, as the app file declares it: the device registered as the
	/// account signed in, and a tapped notification's path opened.
	let push: Push?

	/// The account calls are made as; nil for no one.
	private(set) var session: AccountSession?
	var selected = 0
	/// Each tab's root level; nil where it needs an account.
	private(set) var roots: [Level?] = []
	/// Each tab's root call as chosen, signed in, by its `first` (Home, the
	/// first feed pinned); its own call until that answers.
	@ObservationIgnored private var chosen: [Call?] = []
	/// A root chosen afresh for the tab on show with levels over its root
	/// (My feeds, reordered), by its place: taken once its stack is back at
	/// its root, never from under those levels.
	@ObservationIgnored private var pending: [Int: Call] = [:]
	/// Each tab's levels over its root.
	var paths: [[Level]] = [] {
		didSet {
			for (tab, call) in pending where paths.indices.contains(tab) && paths[tab].isEmpty {
				pending[tab] = nil
				take(call, as: tab)
			}
		}
	}
	/// A web page shown in Safari, over the app.
	var page: Page?
	/// People's stories, paged through over the tabs.
	var stories: Stories?
	/// A call shown as a sheet over what is open (a story's comments).
	var sheet: SheetLevel?
	/// Each tab's badge, counted as the account the tabs started as (`start`); none signed out.
	private(set) var badges: Badges!
	/// The app file's event source asked for the account signed in, while
	/// the app is in front (ShellView runs it); nil signed out, or where the
	/// app names none. Its entries count the badges with `on` again, and
	/// read again the screen on show whose tree has `events` (LevelScreen).
	private(set) var events: EventLoop?
	/// The scheme the account chose (Grain's theme preference): light or
	/// dark forced; nil, the device's, as it is signed out.
	private(set) var preferredScheme: ColorScheme?
	/// Whether signing in shows.
	var askingSignIn = false
	private(set) var signingIn = false
	/// Why the last sign-in did not happen.
	var signInError: String?
	/// The accounts kept on the device, as Settings' Accounts lists them: in
	/// the order they were first kept here (not reordered by use, as the
	/// web's), each with its picture, name and handle as its own profile
	/// answered (`rows`), else the handle it was kept with.
	private(set) var accounts: [HostAccount] = []
	/// Each account's row as its own profile answered it, read with its own
	/// tokens, by DID, and until when it is drawn without being read again.
	@ObservationIgnored private var rows: [String: (row: HostAccount, until: Date)] = [:]
	/// How many times every tab started afresh (`start`): the tabs are drawn
	/// anew each time, as the web loads its page anew, so no screen keeps
	/// what it held as the account before (an open form, where it scrolled).
	private(set) var starts = 0
	@ObservationIgnored private(set) var feedback: Interactions!

	/// The HUD server the build calls: its `GRAIN_SERVER` build setting
	/// (project.yml), in Info.plist as `GrainServer`: https://grain.social
	/// unless the build named another.
	static let defaultServer: URL = {
		guard let given = Bundle.main.object(forInfoDictionaryKey: "GrainServer") as? String,
			let url = URL(string: given), url.host() != nil
		else { fatalError("Info.plist's GrainServer, the GRAIN_SERVER build setting, is no server's URL.") }
		return url
	}()

	init() {
		push = GrainConfig.bundled.push.map { Push(plan: $0) }
		feedback = Interactions { [weak self] feed, interactions in
			guard let self else { return (0, nil) }
			let result = try await self.client.call(Call("send_interactions", ["feed": .string(feed), "interactions": .array(interactions)]))
			if result.isError { throw HUDError.tool(result.text.isEmpty ? "send_interactions failed." : result.text) }
			return (Int(result.structuredContent?["sent"]?.number ?? 0), result.structuredContent?["reason"]?.string)
		}
		session = AccountSession.restore(serverURL, ended: ended)
		push?.open = { [weak self] path in self?.openPath(path) }
		start()
	}

	private static func chosenServer() -> URL {
		UserDefaults.standard.string(forKey: "server").flatMap(URL.init(string:)) ?? defaultServer
	}

	var client: HUDClient {
		HUDClient(base: serverURL, session: session)
	}

	var signedIn: Bool { session != nil }

	/// Every tab from its root, as the account (or no one) sees it, no
	/// screen's last tree kept from before (`LastTree`, one account's
	/// alone) and every screen drawn anew (`starts`), a tab with `first`
	/// from the root the account's data chooses (`chosenRoot`: Home, the
	/// first feed pinned), which its root level waits for before it draws;
	/// the accounts kept listed afresh; signed in, the device registered for
	/// push as the account, as grain-ios does once someone is signed in
	/// (asking leave to notify the first time).
	private func start() {
		LastTree.clear()
		pending = [:]
		chosen = config.tabs.map { $0.root(signedIn: signedIn) }
		let session = session
		roots = config.tabs.enumerated().map { tab, plan in
			guard let call = plan.root(signedIn: signedIn) else { return nil }
			let root = Level(call: call)
			if session != nil, plan.first != nil {
				root.choosing = Task { [weak self] in
					guard let self else { return call }
					let chosen = await self.chosenRoot(of: tab)
					if self.session === session { self.chosen[tab] = chosen }
					return chosen
				}
			}
			return root
		}
		paths = config.tabs.map { _ in [] }
		stories = nil
		sheet = nil
		page = nil
		starts += 1
		startAccount()
	}

	/// What the account in use (or no one) brings beside the tabs: the
	/// accounts kept listed afresh, the badges counted and the event source
	/// asked as it, its scheme, and signed in, the device registered for
	/// push as the account. Signed in again as the same account (a
	/// permission approved), only this starts afresh, the tabs left as they are.
	private func startAccount() {
		let session = session
		listAccounts()
		readAccounts()
		preferredScheme = nil
		let serverURL = serverURL
		badges = Badges(tabs: config.tabs, icon: notificationsTab, shown: { [weak self] in self?.selected ?? -1 }) { [weak self] call in
			guard let session else { return nil }
			guard let result = try? await HUDClient(base: serverURL, session: session).call(call), !result.isError, self?.session === session else { return nil }
			return result.structuredContent
		}
		events = session.flatMap { session in
			config.events.map { source in
				EventLoop(source: source) { call in
					let result = try await HUDClient(base: serverURL, session: session).call(call)
					if result.isError { throw HUDError.tool(result.text.isEmpty ? "\(call.name) failed." : result.text) }
					return result.structuredContent ?? [:]
				}
			}
		}
		if let events { badges.listen(events) }
		badges.countAll()
		Task { await refreshScheme() }
		if let push, let session {
			let client = HUDClient(base: serverURL, session: session)
			Task { await push.signedIn(client) }
		}
	}

	/// The root a tab's `first` chooses from the account's data, signed in
	/// (HUDKit's `TabFirst`, as the web shell's `rootsOf`): the screen of the
	/// first feed pinned that a route has; its own call signed out, or where
	/// the query fails or chooses none.
	private func chosenRoot(of tab: Int) async -> Call {
		let plan = config.tabs[tab]
		guard let first = plan.first, let session else { return plan.call }
		let client = HUDClient(base: serverURL, session: session)
		guard let result = try? await client.call(first.call), !result.isError else { return plan.call }
		return first.root(in: result.structuredContent, own: plan.call, ownPath: plan.path, routes: config.routes) ?? plan.call
	}

	/// After `method` (Grain's preferences set: My feeds reordered), the root
	/// of each tab whose `first.after` it is chosen again: a tab not on show,
	/// or at its root, takes it at once, its stack starting at it; the tab on
	/// show with levels over its root once they are gone back from.
	func rechoose(after method: String) async {
		guard let session else { return }
		for (tab, plan) in config.tabs.enumerated() where plan.first?.after == method {
			let call = await chosenRoot(of: tab)
			guard self.session === session else { return }
			pending[tab] = nil
			guard call != chosen[tab] else { continue }
			if tab == selected && !paths[tab].isEmpty {
				pending[tab] = call
			} else {
				take(call, as: tab)
			}
		}
	}

	/// A root chosen afresh, taken by its tab: its stack starts at it, drawn
	/// as the account last drew it, where that is kept, until it answers.
	private func take(_ call: Call, as tab: Int) {
		chosen[tab] = call
		roots[tab] = level(call)
	}

	/// Choose a tab: the one on screen again goes back to its root, and at
	/// its root reads its call afresh.
	func choose(_ tab: Int) {
		// Opened, what it counts is on screen: its badge goes.
		badges.clear(tab)
		if tab == selected {
			if !paths[tab].isEmpty {
				Task { await feedback.flush() }
				paths[tab] = []
			} else if let root = roots[tab] {
				Task { await root.load(client) }
			}
		}
		selected = tab
	}

	/// Open a call over the tab's stack, its tree as last drawn at once,
	/// where one is kept; a story's (a `pager` route's call: a profile's
	/// Stories cover, a story's link) as the one page of the stories, over
	/// the tab. What the level on top told its feed goes first.
	func open(_ call: Call, in tab: Int) {
		if Route.pager(call, in: config.routes) { return openStories(Pages(calls: [call], at: 0), in: tab) }
		Task { await feedback.flush() }
		paths[tab].append(level(call))
	}

	/// Open a call a view asks for in its tab's root's place (`root`, My
	/// feeds' feeds): over the tab's stack, as `open` does, and once it
	/// answers, where it is still on top and its strip offers it and the
	/// tab's root (`Level.offers`), it is chosen there, as the strip's tab
	/// is: the levels under it go and it is the tab's root, as the web
	/// shell's `chosenInRoot`. Else it stays pushed.
	func openInRoot(_ call: Call, in tab: Int) {
		open(call, in: tab)
		guard let level = paths[tab].last, level.call == call else { return }
		let client = client
		Task {
			await level.load(client)
			let root = chosen[tab] ?? config.tabs[tab].root(signedIn: signedIn)
			guard paths[tab].last === level, let root, level.offers(root) else { return }
			roots[tab] = level
			paths[tab] = []
		}
	}

	/// A level of `call`, drawing its tree as the account last drew it,
	/// where one is kept, until its call answers afresh.
	private func level(_ call: Call) -> Level {
		let level = Level(call: call)
		level.recall(as: session?.did)
		return level
	}

	/// Open a path of the app's routes (a tapped notification's, a
	/// grain.social link's) over the tab its route names, else the first,
	/// with nothing covering it; a story's (a `pager` route's) as the one
	/// page of the stories over the screen its route's `under` is, opened
	/// first on that screen's tab, so closing the story leaves that screen.
	/// A path no route has opens nothing. An account its call names by DID
	/// (`{actor:did}`) that the path names by handle is resolved first, so a
	/// story's link opens its archive at that story.
	func openPath(_ path: String) {
		Task {
			guard let screen = await Route.screen(path, in: config.routes, resolve: resolveActor) else { return }
			let under = screen.pager ? screen.under.flatMap { Route.screen($0, in: config.routes) } : nil
			let tab = (under ?? screen).tab.flatMap { label in config.tabs.firstIndex { $0.label == label } } ?? 0
			let closing = screen.pager && (sheet != nil || page != nil)
			sheet = nil
			page = nil
			uncovered(after: closing) {
				self.selected = tab
				if let under { self.open(under.call, in: tab) }
				self.open(screen.call, in: tab)
			}
		}
	}

	/// A handle's DID, as HUD's `describe_repo` resolves it; the handle as it
	/// is where it cannot.
	private func resolveActor(_ actor: String) async -> String {
		guard let result = try? await client.call(Call("describe_repo", ["actor": .string(actor)])), !result.isError else { return actor }
		return result.structuredContent?["did"]?.string ?? actor
	}

	/// Show a call as a sheet over what is open: the tab's stack, or the
	/// stories, which stay as they are, held, while it is up.
	func openSheet(_ call: Call, in tab: Int) {
		Task { await feedback.flush() }
		sheet = SheetLevel(level: level(call), tab: tab, overStories: stories != nil)
	}

	/// What opens from inside a sheet: the sheet and the stories close, and
	/// it opens on the tab's stack; a story's, as the stories, once the
	/// sheet has gone.
	func openFromSheet(_ call: Call, in tab: Int) {
		sheet = nil
		guard Route.pager(call, in: config.routes) else {
			closeStories()
			return open(call, in: tab)
		}
		uncovered(after: true) { self.open(call, in: tab) }
	}

	/// The tab whose icon is notifications, whose count badges the app's icon.
	var notificationsTab: Int? {
		config.tabs.firstIndex { $0.icon == "notification" }
	}

	/// Ask which scheme the account chose, as the app's `scheme` says
	/// (`social.grain.actor.getPreferences`' theme), signed in: light or dark
	/// forced, else the device's; signed out, the device's; the call failing,
	/// it stays as it was.
	func refreshScheme() async {
		guard let session, let scheme = config.scheme else {
			preferredScheme = nil
			return
		}
		let client = HUDClient(base: serverURL, session: session)
		guard let result = try? await client.call(scheme.call), !result.isError, self.session === session else { return }
		let answer = result.structuredContent?["response"] ?? result.structuredContent
		preferredScheme = SchemeChoice.scheme(in: answer, at: scheme.at)
	}

	/// A tab chosen in a view (a tab's root, a level pushed, the sheet, a
	/// story): its call drawn in that level's place, as the web shell's
	/// `swap`. The level stays, what it drew drawn until the call answers
	/// (or the new call's tree as last drawn, where one is kept), so the
	/// screen's head (its tabs, the stories strip) stays where it is.
	func replace(_ level: Level, with call: Call) {
		Task { await feedback.flush() }
		level.swap(to: call)
		let client = client
		Task { await level.load(client) }
	}

	/// A level read again after its own write (an action that reloads, as a
	/// camera's Pin). One in a tab's root place by its strip (a feed chosen
	/// in Home's strip) that the write takes out of the strip (unpinned)
	/// becomes a screen pushed over the tab's root, its back and title
	/// drawn, as the web shell's `unswapped`; a level pushed stays pushed.
	func reload(_ level: Level) async throws {
		let wasInStrip = level.inStrip
		try await level.reload(client)
		guard wasInStrip, !level.inStrip, let tab = roots.firstIndex(where: { $0 === level }) else { return }
		let root = chosen[tab] ?? config.tabs[tab].root(signedIn: signedIn)
		guard let root, root != level.call else { return }
		roots[tab] = self.level(root)
		paths[tab].insert(level, at: 0)
	}

	/// An action that leaves has written on `level`'s screen (a gallery
	/// deleted): pushed, it goes, with any over it, and the level it came
	/// from reads afresh, so what was deleted leaves it; a tab's root reads
	/// afresh.
	func leave(_ level: Level, in tab: Int) {
		Task { await feedback.flush() }
		let below: Level?
		if let at = paths[tab].firstIndex(of: level) {
			paths[tab].removeSubrange(at...)
			below = paths[tab].last ?? roots[tab]
		} else {
			below = roots[tab] === level ? level : nil
		}
		guard let below else { return }
		let client = client
		Task { await below.load(client) }
	}

	/// The account wrote on `level`'s screen (an action, a compose sent):
	/// the trees it drew are let go, so no screen opens drawn as it was
	/// before, and the levels under it on its tab's stack (under a sheet,
	/// the tab's top) read afresh at once. Every other level reads afresh
	/// as it shows again.
	func wrote(on level: Level, in tab: Int) {
		LastTree.forget(session?.did)
		let stack = roots[tab].map { [$0] + paths[tab] } ?? paths[tab]
		let under = stack.firstIndex(of: level).map { stack[..<$0] } ?? stack.suffix(1)
		let client = client
		for below in under where below !== level {
			Task { await below.load(client) }
		}
	}

	/// Open a tapped link: one to the app's own site as its screen, over the
	/// tab it was tapped in (a story's as the stories); any other in the
	/// in-app browser.
	func openLink(_ url: URL) {
		if let screen = ownScreen(url) {
			let tab = sheet?.tab ?? selected
			if sheet != nil { return openFromSheet(screen.call, in: tab) }
			return uncovered { self.open(screen.call, in: tab) }
		}
		uncovered { self.page = Page(url: url) }
	}

	/// The screen a link to the app's own site is, as the web shell opens
	/// it in place (its pages, Terms and the rest, and any route's path);
	/// nil for another site's, or a path the app has no screen for.
	private func ownScreen(_ url: URL) -> Route.Screen? {
		guard url.scheme == "https", let host = url.host(),
			host == config.domain || host == "www." + config.domain
		else { return nil }
		let query = url.query(percentEncoded: true).map { "?" + $0 } ?? ""
		return Route.screen(url.path(percentEncoded: true) + query, in: config.routes)
	}

	/// Ask to sign in: over the tabs, the stories closed first.
	func askSignIn() {
		uncovered { self.askingSignIn = true }
	}

	/// Page through people's stories over the tabs, from the one opened.
	func openStories(_ pages: Pages, in tab: Int) {
		Task { await feedback.flush() }
		stories = Stories(pages, tab: tab)
	}

	/// Close the stories at once: their pager animated their going itself.
	func closeStories() {
		guard stories != nil else { return }
		Task { await feedback.flush() }
		var still = Transaction()
		still.disablesAnimations = true
		withTransaction(still) {
			if sheet?.overStories == true { sheet = nil }
			stories = nil
		}
	}

	/// Do `next` once nothing covers the tabs, as a sheet shows over them,
	/// never over the stories: the stories closed first, and where a sheet
	/// was just closed (`after`), once it has gone, as the stories show only
	/// once it has.
	private func uncovered(after closing: Bool = false, _ next: @escaping @MainActor () -> Void) {
		guard stories != nil || closing else { return next() }
		closeStories()
		Task {
			try? await Task.sleep(for: .milliseconds(450))
			next()
		}
	}

	/// What a session tells when it ends, signing out or by a refused
	/// renewal: the app goes on as the account used before it, else signed
	/// out. Another account's (its row read with its own tokens) leaves the
	/// accounts listed.
	private var ended: AccountSession.Ended {
		{ [weak self] gone in
			guard let self else { return }
			guard self.session === gone else { return self.listAccounts() }
			self.session = AccountSession.restore(self.serverURL, ended: self.ended)
			self.start()
		}
	}

	/// The accounts as Settings' `Accounts` draws them, switching and adding
	/// through the shell; nil signed out.
	var hostAccounts: HostAccounts? {
		guard let session else { return nil }
		return HostAccounts(
			list: accounts, current: session.did,
			use: { did in Task { await self.use(did) } },
			add: { self.askSignIn() }
		)
	}

	/// Go on as another account kept on the device, `did`, as the web loads
	/// its page anew: what feeds were told goes first as the account in use,
	/// and the device's push token is unregistered as it; then every tab
	/// starts afresh as `did` (`start`), registered for push as it, nothing
	/// of the account before drawn again.
	func use(_ did: String) async {
		guard let before = session, did != before.did else { return }
		await feedback.flush()
		guard session === before else { return }
		guard let found = AccountSession.restore(serverURL, did: did, ended: ended) else { return listAccounts() }
		await push?.signingOut()
		session = found
		start()
	}

	/// Where the order the accounts were first kept in is kept, by the
	/// server's origin, as the accounts are: DIDs, no secret.
	private var orderKey: String { "accounts.order " + (AuthServer.origin(of: serverURL) ?? serverURL.absoluteString) }
	/// How long an account's row is drawn without being read again, as the web's.
	private static let rowLife: TimeInterval = 600

	/// The accounts kept, listed afresh in the order they were first kept
	/// (those kept before the order was, the one used longest ago first),
	/// each its row as read, else its handle as kept; rows of those no
	/// longer kept let go.
	private func listAccounts() {
		let kept = AccountSession.kept(serverURL)
		let dids = Set(kept.map(\.did))
		var order = UserDefaults.standard.stringArray(forKey: orderKey) ?? []
		order.removeAll { !dids.contains($0) }
		order += kept.reversed().map(\.did).filter { !order.contains($0) }
		UserDefaults.standard.set(order, forKey: orderKey)
		rows = rows.filter { dids.contains($0.key) }
		let handles = Dictionary(kept.map { ($0.did, $0.handle) }, uniquingKeysWith: { first, _ in first })
		accounts = order.map { did in rows[did]?.row ?? HostAccount(did: did, handle: handles[did] ?? nil) }
	}

	/// Read each account's row, as the app file's `frame.account.picture`
	/// says, with its own tokens: the one in use's each time the tabs
	/// start, another's once its row is older than `rowLife`. One whose
	/// read fails keeps the row it had.
	private func readAccounts() {
		guard let plan = config.accountPicture, let current = session else { return }
		for account in accounts where account.did == current.did || (rows[account.did]?.until ?? .distantPast) < .now {
			let reader = account.did == current.did ? current : AccountSession.restore(serverURL, did: account.did, inUse: false, ended: ended)
			guard let reader else { continue }
			let fallback = account.handle
			Task {
				let client = HUDClient(base: serverURL, session: reader)
				guard let result = try? await client.call(plan.call), !result.isError else { return }
				// Signed out of meanwhile: no row kept for it.
				guard let at = accounts.firstIndex(where: { $0.did == account.did }) else { return }
				let row = Self.row(of: account.did, result.structuredContent, plan, handle: fallback)
				rows[account.did] = (row, Date.now.addingTimeInterval(Self.rowLife))
				accounts[at] = row
			}
		}
	}

	/// An account's row from its own profile's answer: its picture (an https
	/// URL), name and handle where the plan's paths find them, else the
	/// handle it was kept with.
	nonisolated static func row(of did: String, _ answer: JSON?, _ plan: (call: Call, at: String?, name: String?, handle: String?), handle kept: String?) -> HostAccount {
		let data = answer?["response"] ?? answer
		func text(_ path: String?) -> String? {
			guard let path else { return nil }
			let found = path.split(separator: ".").reduce(data) { $0?[String($1)] }
			return found?.string.flatMap { $0.isEmpty ? nil : $0 }
		}
		let picture = text(plan.at).flatMap { $0.hasPrefix("https://") ? $0 : nil }
		return HostAccount(did: did, handle: text(plan.handle) ?? kept, name: text(plan.name), picture: picture)
	}

	/// Sign in to the server as `handle` (or a DID), in the system's browser
	/// sheet, the handle sent as the request's `login_hint`, as the HUD app
	/// does; or, with `create`, as a new account made at the server's
	/// sign-up PDS (`prompt=create`, no hint): every tab then starts afresh
	/// as the account. With `again`, the account in use signs in again (a
	/// permission it is to approve): signed in as it, the tabs stay as they
	/// are and `again`'s screen is read afresh.
	func signIn(_ handle: String = "", create: Bool = false, again: Level? = nil, using web: WebAuthenticationSession) async {
		guard !signingIn else { return }
		signingIn = true
		signInError = nil
		defer { signingIn = false }
		var hint = Substring(handle.trimmingCharacters(in: .whitespaces))
		if hint.hasPrefix("@") { hint = hint.dropFirst() }
		let was = session?.did
		do {
			let auth = try await AuthServer.discover(serverURL)
			let request = SignInRequest(server: auth, hint: String(hint), create: create)
			let callback = try await authenticate(request.url, using: web)
			let tokens = try await auth.exchange(request.code(from: callback), for: request)
			let same = again != nil && tokens.did == was
			if session != nil, !same {
				await feedback.flush()
				// The account signed in until now stops getting this device's pushes.
				await push?.signingOut()
			}
			let kept = same ? accounts.first { $0.did == was }?.handle : nil
			let named = kept ?? (create || hint.isEmpty || hint.hasPrefix("did:") ? nil : hint.lowercased())
			session = try AccountSession.start(request, tokens: tokens, handle: named, ended: ended)
			askingSignIn = false
			guard same, let again else { return start() }
			startAccount()
			await again.load(client)
		} catch let error as ASWebAuthenticationSessionError where error.code == .canceledLogin {
		} catch {
			signInError = error.localizedDescription
		}
	}

	/// Where signing in at `url` came back to: the system's browser sheet's
	/// answer; or, in a Debug build launched with `-signInVia <dir>`, a
	/// browser's elsewhere: `url` is written to `<dir>/authorize`, and the
	/// URL it came back to read from `<dir>/callback` once something writes
	/// it. `just parity` signs in so, approving in Chromium, as the
	/// simulator's WebKit keeps no secure cookies of a PDS at
	/// http://localhost, as the local world's is.
	private func authenticate(_ url: URL, using web: WebAuthenticationSession) async throws -> URL {
		#if DEBUG
		if let dir = UserDefaults.standard.string(forKey: "signInVia") {
			let asked = URL(fileURLWithPath: dir).appendingPathComponent("authorize")
			let back = URL(fileURLWithPath: dir).appendingPathComponent("callback")
			try? FileManager.default.removeItem(at: back)
			try url.absoluteString.write(to: asked, atomically: true, encoding: .utf8)
			for _ in 0..<600 {
				if let text = try? String(contentsOf: back, encoding: .utf8), let callback = URL(string: text) { return callback }
				try await Task.sleep(for: .milliseconds(300))
			}
			throw SignInError.invalid("Nothing came back to \(back.path).")
		}
		#endif
		return try await web.authenticate(using: url, callbackURLScheme: AuthServer.callbackScheme, preferredBrowserSession: .shared)
	}

	/// Sign the account in use in again, its DID the hint, so its server asks
	/// it to approve the app's permissions as they are now, back on `level`'s
	/// screen: what a screen refused for a permission the app asks for itself
	/// offers (`PermissionAsk`'s Sign in again).
	func signInAgain(reading level: Level, using web: WebAuthenticationSession) async {
		guard let did = session?.did else { return askSignIn() }
		await signIn(did, again: level, using: web)
	}

	/// Sign out: what feeds were told goes first, and the device's push
	/// token is unregistered as the account; then the session is revoked
	/// and dropped (`ended`).
	func signOut() async {
		guard let session else { return }
		await feedback.flush()
		await push?.signingOut()
		await session.signOut()
	}
}

/// A web page shown in Safari.
struct Page: Identifiable {
	let url: URL
	var id: URL { url }
}

/// A call shown as a sheet: its level, the tab what opens from it opens
/// in, and whether it is over the stories (else over the tabs).
struct SheetLevel: Identifiable {
	let level: Level
	let tab: Int
	let overStories: Bool
	var id: ObjectIdentifier { ObjectIdentifier(level) }
}

/// One level of a tab's stack: the call it draws (a tab chosen in it swaps
/// another in), what it answered (grown by each page more), or until then
/// its tree as the account last drew it (`LastTree`), and whether it
/// needed an account it was not made as.
@MainActor @Observable
final class Level: Hashable {
	private(set) var call: Call
	/// What its call answered; while a swapped-in call is on its way, what
	/// the call before answered (`drawnCall`).
	var drawn: Drawn? {
		didSet { answers += 1 }
	}
	/// The call whose answer is drawn.
	private(set) var drawnCall: Call?
	/// How many times what is drawn changed: what a screen wires its context
	/// afresh by, as each answer, or a page more, comes.
	private(set) var answers = 0
	/// Its call has been out longer than `Skeleton.delay`.
	private(set) var slow = false
	/// The tree it draws is being read afresh: a tree as last drawn, or a
	/// level shown again.
	private(set) var refreshing = false
	/// Why reading what it draws afresh failed the last time, what is
	/// drawn left as it was; nil once it answers.
	private(set) var refreshError: String?
	var loadingMore = false
	var moreError: String?
	/// The account the latest result was made for; nil for no one.
	var viewer: Viewer?
	var needsSignIn = false
	/// Where the permission its call was last refused for want of comes
	/// from (HUDKit's `ToolFailure.via`): a permission set's, which the
	/// account's server grants shortly, or one the app asks for itself, which
	/// the account approves by signing in again. Its screen asks as
	/// `PermissionAsk`. Nil once it answers, or fails otherwise.
	private(set) var permission: PermissionVia?
	/// The posts this level has told its feed were seen.
	@ObservationIgnored var told: Set<String> = []
	/// How many items the first page of what is drawn holds: those past
	/// them came a page more at a time.
	@ObservationIgnored private var firstPage = 0
	/// The calls a load is out for, each with the loads of it asked for
	/// meanwhile (a level shown again, pulled down), which wait for its
	/// answer: one load of a call at a time.
	@ObservationIgnored private var loading: [Call: [CheckedContinuation<Void, Never>]] = [:]
	/// The call a tab's root draws being chosen still, from the account's
	/// data (Home's, the first feed pinned): its loads wait for it.
	@ObservationIgnored var choosing: Task<Call, Never>?

	init(call: Call) {
		self.call = call
	}

	/// Whether it draws the answer of a call before its own, while that is on its way.
	var swapping: Bool {
		drawn != nil && drawnCall != call
	}

	/// Draw `call` in its place (a tab chosen in it), once `load` brings its
	/// answer: until then, what it drew stays.
	func swap(to call: Call) {
		self.call = call
		slow = false
		refreshing = false
		refreshError = nil
		moreError = nil
	}

	/// Draw its call's tree as `account` (nil, no one) last drew it, where
	/// one is kept: it is drawn until its call answers afresh.
	func recall(as account: String?) {
		guard let kept = LastTree.recall(call, as: account) else { return }
		let tree = Drawn.tree(kept.ui)
		viewer = kept.viewer
		needsSignIn = false
		permission = nil
		firstPage = tree.pageCount ?? 0
		drawnCall = call
		drawn = tree
	}

	nonisolated static func == (a: Level, b: Level) -> Bool { a === b }
	nonisolated func hash(into hasher: inout Hasher) { hasher.combine(ObjectIdentifier(self)) }

	/// Its screen's title, as its tree's `Bar` names it (the first found
	/// depth-first through the Stacks at its top, the one HUDKit lifts into
	/// the navigation bar), as the web shell's levels take theirs; nil while
	/// it loads, or where its view names none.
	var title: String? {
		guard case .tree(let ui)? = drawn else { return nil }
		return Self.bar(ui["root"])?["p"]?["title"]?.string
	}

	private nonisolated static func bar(_ node: JSON?) -> JSON? {
		switch node?["c"]?.string {
		case "Bar": node
		case "Stack": (node?["k"]?.array ?? []).lazy.compactMap { bar($0) }.first
		default: nil
		}
	}

	/// Whether its tree's `Tabs` strip (the first found depth-first, as the
	/// web shell's `inStrip`) offers this screen itself, its tab `selected`:
	/// a feed of Home's strip, as a pinned camera's.
	var inStrip: Bool {
		guard case .tree(let ui)? = drawn, let strip = Self.strip(ui["root"]) else { return false }
		return (strip["p"]?["items"]?.array ?? []).contains { $0["selected"] == .bool(true) }
	}

	/// Whether its strip offers this screen itself (`inStrip`) and `root`
	/// beside it, as the web shell's `swappedTab`: Following, Home's strip
	/// over it ending with it, offers Home's root.
	func offers(_ root: Call) -> Bool {
		guard inStrip, case .tree(let ui)? = drawn, let strip = Self.strip(ui["root"]) else { return false }
		return (strip["p"]?["items"]?.array ?? []).contains { item in
			guard let found = item["open"]?["call"], let name = found["name"]?.string else { return false }
			return Call(name, found["args"]?.object ?? [:]) == root
		}
	}

	private nonisolated static func strip(_ node: JSON?) -> JSON? {
		if node?["c"]?.string == "Tabs" { return node }
		return (node?["k"]?.array ?? []).lazy.compactMap { strip($0) }.first
	}

	/// Call it afresh, its answer drawn only while it still draws that call
	/// (no tab chosen since), its tree kept as its screen's last
	/// (`LastTree`) and its shape as its skeleton; past `Skeleton.delay`,
	/// it is `slow`. Where none of its own is drawn, its tree as last drawn
	/// is, where one is kept. A tree of its call drawn is `refreshing`
	/// until the answer comes, and stays where the call fails. A load
	/// cancelled leaves what was drawn as it was; one already out for its
	/// call is waited for, so a pull's spinner ends as its answer comes. A
	/// tab's root whose call is being chosen (`choosing`) waits for it first
	/// and draws what it chose. With `retry`, a person asked for it again (a
	/// permission's Try again), which the call says (`place.hud/retry`).
	func load(_ client: HUDClient, retry: Bool = false) async {
		if let choosing {
			let chosen = await choosing.value
			self.choosing = nil
			if chosen != call { swap(to: chosen) }
		}
		let asked = call
		guard loading[asked] == nil else {
			await withCheckedContinuation { loading[asked, default: []].append($0) }
			return
		}
		let account = client.session?.did
		if drawnCall != asked { recall(as: account) }
		let revalidating: Bool = if drawnCall == asked, case .tree? = drawn { true } else { false }
		loading[asked] = []
		refreshing = revalidating
		let timer = Task {
			try? await Task.sleep(for: Skeleton.delay)
			if !Task.isCancelled, call == asked { slow = true }
		}
		defer {
			timer.cancel()
			// Those waiting for it go on, whatever call it draws by now.
			for waiting in loading.removeValue(forKey: asked) ?? [] { waiting.resume() }
			if call == asked {
				slow = false
				refreshing = false
			}
		}
		do {
			let sent = Date()
			let result = try await client.call(asked, retry: retry)
			guard call == asked else { return }
			let fresh = Drawn(result)
			// Refused for want of a permission: asked for in place of what was drawn, a tree as last drawn or not.
			let wanted = result.isError ? ToolFailure(result).via : nil
			if revalidating, wanted == nil, case .error(let message) = fresh {
				refreshError = message
				return
			}
			viewer = result.isError ? nil : result.viewer
			needsSignIn = false
			permission = wanted
			refreshError = nil
			show(fresh, of: asked, as: account, sent: sent)
		} catch is CancellationError {
		} catch let error as URLError where error.code == .cancelled {
		} catch {
			guard call == asked else { return }
			needsSignIn = (error as? HUDError) == HUDError.signIn
			if revalidating && !needsSignIn {
				refreshError = error.localizedDescription
				return
			}
			if needsSignIn { viewer = nil }
			permission = nil
			show(.error(error.localizedDescription), of: asked, as: account, sent: .now)
		}
	}

	/// Read it again, its answer drawn in place once it came, while it still
	/// draws that call; a failure thrown in the server's words, what is drawn
	/// left as it was.
	func reload(_ client: HUDClient) async throws {
		let asked = call
		let sent = Date()
		let result = try await client.call(asked)
		let fresh = Drawn(result)
		if case .error(let message) = fresh { throw HUDError.tool(message) }
		guard call == asked else { return }
		viewer = result.viewer
		needsSignIn = false
		permission = nil
		refreshError = nil
		show(fresh, of: asked, as: client.session?.did, sent: sent)
	}

	/// Draw `call`'s answer as `account` asked it (at `sent`). A tree is
	/// kept as its screen's last, and its shape as its skeleton. In place of
	/// a tree of the same call, the pages loaded past its first stay after
	/// the fresh first page, with the next page as it was, so the list stays
	/// as long and where it was scrolled.
	private func show(_ answer: Drawn, of call: Call, as account: String?, sent: Date) {
		var answer = answer
		if case .tree(let ui) = answer {
			Skeleton.remember(call, ui: ui)
			LastTree.remember(call, as: account, ui: ui, viewer: viewer, asked: sent)
			let first = answer.pageCount ?? 0
			if drawnCall == call, let drawn { answer = drawn.refreshed(by: answer, past: firstPage) }
			firstPage = first
		}
		drawnCall = call
		drawn = answer
	}

	/// A page more, its tree's `next`; dropped where another call's answer
	/// is drawn by the time it comes.
	func loadMore(_ client: HUDClient) async {
		guard !loadingMore, let drawn, let next = drawn.nextPage else { return }
		let of = drawnCall
		loadingMore = true
		moreError = nil
		defer { loadingMore = false }
		do {
			let page = Drawn(try await client.call(next))
			guard drawnCall == of else { return }
			if case .error(let message) = page {
				moreError = message
			} else if let grown = self.drawn?.appending(page) {
				self.drawn = grown
			} else {
				moreError = "The next page is not of this list."
			}
		} catch {
			guard drawnCall == of else { return }
			moreError = error.localizedDescription
		}
	}
}
