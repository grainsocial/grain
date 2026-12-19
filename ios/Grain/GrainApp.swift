import HUDShell
import SwiftUI

/// Grain on iOS: grain.social in one web view, HUD's native shell
/// (HUDShell). The page draws every screen; the shell signs in through
/// the system's sign-in sheet, its answer taken at grain.social's
/// `/auth/callback`, hands the page APNs's token and the notifications
/// tapped (its app delegate, `ShellAppDelegate`), badges the icon as the
/// page says, and opens a grain.social link in the page. Until the first
/// page can be seen, `GrainLaunch` is drawn over it.
@main
struct GrainApp: App {
	@UIApplicationDelegateAdaptor(ShellAppDelegate.self) private var delegate
	/// The sign-in sheet on grain.social alone, whose `webcredentials` name
	/// the app: another server (`-server`) signs in in the web view.
	@State private var shell = Shell(ShellConfiguration(start: server, callbackPath: server.host() == "grain.social" ? "/auth/callback" : nil))

	var body: some Scene {
		WindowGroup {
			ShellView(shell) { GrainLaunch() }.onAppear { delegate.shell = shell }
		}
	}

	/// The site the shell runs: the build's `GRAIN_SERVER` (project.yml), in
	/// Info.plist as `GrainServer`, https://grain.social unless the build
	/// named another; a Debug build launched with `-server <url>`, that one.
	private static let server: URL = {
		#if DEBUG
		if let given = UserDefaults.standard.string(forKey: "server").flatMap(URL.init(string:)), given.host() != nil {
			return given
		}
		#endif
		guard let given = Bundle.main.object(forInfoDictionaryKey: "GrainServer") as? String,
			let url = URL(string: given), url.host() != nil
		else { fatalError("Info.plist's GrainServer, the GRAIN_SERVER build setting, is no server's URL.") }
		return url
	}()
}
