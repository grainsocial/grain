import HUDKit
import SafariServices
import SwiftUI

/// Grain on iOS: the iOS counterpart of the web shell in next/
/// (next/src/App.svelte), next/grain.social.json's tabs along the foot, each
/// a navigation stack of HUD's server-resolved views drawn by HUDKit, its
/// tool calls made on the HUD server's /mcp, signed in or as a guest.
/// Launched with `-server <url>`, it calls that server. Its app delegate is
/// HUDKit's push delegate, which hands the shell's push APNs's token and
/// the notifications tapped; a grain.social link opens as its route.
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
				.onAppear { delegate.push = shell.push }
				.onOpenURL { url in
					guard url.host() == "grain.social" else { return }
					let query = url.query(percentEncoded: true).map { "?\($0)" } ?? ""
					shell.openPath(url.path(percentEncoded: true) + query)
				}
		}
	}
}

/// The tab bar, each tab its own stack, drawn in the app's look, in the
/// scheme the account chose (light or dark), else the device's; the
/// notifications tab badged with how many came since they were last seen,
/// asked at launch, as the app comes to the front, and every minute.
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
					.badge(i == shell.notificationsTab ? shell.unread : 0)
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
			if now == .active { Task { await shell.refreshUnread() } }
		}
		.task {
			while !Task.isCancelled {
				try? await Task.sleep(for: .seconds(60))
				await shell.refreshUnread()
			}
		}
	}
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
