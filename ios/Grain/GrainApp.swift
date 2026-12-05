import HUDKit
import SafariServices
import SwiftUI

/// Grain on iOS: the iOS counterpart of the web shell in web/,
/// web/grain.social.json's tabs along the foot, each
/// a navigation stack of HUD's server-resolved views drawn by HUDKit, its
/// tool calls made on the HUD server's /mcp, signed in or as a guest.
/// Launched with `-server <url>`, it calls that server; a Debug build
/// launched with `-open <path>` opens that route, as a link would (`just
/// parity` opens each screen so, Debug builds having no grain.social
/// links). Its app delegate is HUDKit's push delegate, which hands the
/// shell's push APNs's token and the notifications tapped; a grain.social
/// link opens as its route.
@main
struct GrainApp: App {
	@UIApplicationDelegateAdaptor(PushAppDelegate.self) private var delegate
	@State private var shell = Shell()

	init() {
		Titles.apply(GrainConfig.bundled)
	}

	var body: some Scene {
		WindowGroup {
			ShellView(shell: shell)
				.onAppear {
					delegate.push = shell.push
					#if DEBUG
					if let path = UserDefaults.standard.string(forKey: "open") { shell.openPath(path) }
					#endif
				}
				.onOpenURL { url in
					guard url.host() == "grain.social" else { return }
					let query = url.query(percentEncoded: true).map { "?\($0)" } ?? ""
					shell.openPath(url.path(percentEncoded: true) + query)
				}
		}
	}
}

/// The tab bar, each tab its own stack, drawn in the app's look, in the
/// scheme the account chose (light or dark), else the device's; each tab
/// with a `badge` (Notifications, Messages) badged with how many are new on
/// it (`Badges`), counted at launch, as the app comes to the front, and
/// every minute: but one with `on` while the app's event source answers,
/// which counts it a moment after an entry it fits. The source is asked
/// while the app is active, as the account the tabs started as.
struct ShellView: View {
	@Bindable var shell: Shell
	@Environment(\.colorScheme) private var scheme
	@Environment(\.scenePhase) private var phase

	var body: some View {
		let tabs = shell.config.tabs
		TabView(selection: Binding(get: { shell.selected }, set: { shell.choose($0) })) {
			ForEach(tabs.indices, id: \.self) { i in
				TabStack(shell: shell, tab: i)
					.tabItem { Label(tabs[i].label, systemImage: tabs[i].symbol) }
					.badge(shell.badges[i])
					.tag(i)
			}
		}
		// Every tab drawn anew as the tabs start afresh (another account), as the web loads its page anew.
		.id(shell.starts)
		.tint(shell.config.color(.primary))
		.environment(\.hudTheme, shell.config.theme(shell.preferredScheme ?? scheme))
		.preferredColorScheme(shell.preferredScheme)
		.sheet(item: $shell.page) { page in
			SafariView(url: page.url).ignoresSafeArea()
		}
		.fullScreenCover(item: $shell.stories) { stories in
			StoryPager(stories: stories, shell: shell)
		}
		.sheet(item: Binding(get: { shell.sheet?.overStories == false ? shell.sheet : nil }, set: { if $0 == nil { shell.sheet = nil } })) { sheet in
			SheetScreen(shell: shell, sheet: sheet)
		}
		.sheet(isPresented: $shell.askingSignIn) {
			SignInSheet(shell: shell)
		}
		.onChange(of: phase) { _, now in
			if now == .active { shell.badges.countAll() }
		}
		.task {
			while !Task.isCancelled {
				try? await Task.sleep(for: .seconds(60))
				shell.badges.minute(sourced: shell.events?.ok == true)
			}
		}
		// Cancelled as the app leaves the front (push covers the rest), or the tabs start afresh as another account.
		.task(id: EventsRun(active: phase == .active, starts: shell.starts)) {
			guard phase == .active, let events = shell.events else { return }
			await events.run()
		}
	}
}

/// When the app's event source is asked: while the app is active, by the loop of the account the tabs started as.
private struct EventsRun: Equatable {
	let active: Bool
	let starts: Int
}

/// A call shown as a sheet over what is open, as Grain's story comments:
/// full height, its grabber showing, in the app's look (a sheet takes none
/// from what it is over: over the stories, dark); what opens from it opens
/// on the tab.
struct SheetScreen: View {
	let shell: Shell
	let sheet: SheetLevel
	@Environment(\.colorScheme) private var scheme

	var body: some View {
		NavigationStack {
			LevelScreen(level: sheet.level, shell: shell, tab: sheet.tab, inSheet: true)
				.navigationTitle(sheet.level.title ?? "")
				.navigationBarTitleDisplayMode(.inline)
				// Over a tab, not a tab's root: no feeds strip, whose tabs swap the screen in place.
				.environment(\.stackRoot, false)
		}
		.environment(\.hudTheme, sheet.overStories ? shell.config.dark : shell.config.theme(scheme))
		.presentationDetents([.large])
		.presentationDragIndicator(.visible)
	}
}

/// One tab's navigation stack: its root, titled by the tab, and what opened over it.
struct TabStack: View {
	let shell: Shell
	let tab: Int

	var body: some View {
		@Bindable var shell = shell
		let config = shell.config.tabs[tab]
		// One's own profile heads itself: no title over it, the bar inline.
		let titled = config.titled || shell.roots[tab] == nil
		NavigationStack(path: $shell.paths[tab]) {
			Group {
				if let root = shell.roots[tab] {
					LevelScreen(level: root, shell: shell, tab: tab)
				} else {
					ScrollView {
						SignInAsk(shell: shell, words: "Sign in to see your \(config.label.lowercased())")
					}
					.background(.tileSurface)
				}
			}
			// A wordmark (Home's "grain") in place of the label, in the display face titles take.
			.navigationTitle(titled ? config.wordmark ?? config.label : "")
			.navigationBarTitleDisplayMode(titled ? .large : .inline)
			.navigationDestination(for: Level.self) { level in
				LevelScreen(level: level, shell: shell, tab: tab)
					// Past the root, the title its view's Bar gives (Followers, a gallery's), as the web shell's levels take theirs.
					.navigationTitle(level.title ?? "")
					.navigationBarTitleDisplayMode(.inline)
					// Pushed over the tab's root: no feeds strip, whose tabs swap the screen in place.
					.environment(\.stackRoot, false)
			}
		}
	}
}

struct SafariView: UIViewControllerRepresentable {
	let url: URL

	func makeUIViewController(context: Context) -> SFSafariViewController {
		SFSafariViewController(url: url)
	}

	func updateUIViewController(_ controller: SFSafariViewController, context: Context) {}
}
