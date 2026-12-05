import HUDKit
import SwiftUI

/// The app as web/grain.social.json says it is, as the web shell reads it
/// its name, its tabs, each a tool call drawn as the root
/// of its own navigation stack, and its look, a palette for light and one for
/// dark. Signed out, a tab draws its `guest` call instead: another call, or
/// "call" for the same one; a tab without one asks to sign in. Signed in, a
/// tab with `first` draws the root the account's data chooses (Home, the
/// first feed pinned: Shell's `chosenRoot`).
struct GrainConfig: Sendable {
	struct Tab: Sendable, Identifiable {
		let label: String
		let icon: String
		/// The word its root screen is titled with, drawn as the app's logo, in place of `label`.
		let wordmark: String?
		let call: Call
		/// The call signed out; nil where it needs an account.
		let guest: Call?
		/// Its URL path at its root, where it has one of its own (Home's `/`).
		let path: String?
		/// Where its root is chosen from the account's data, signed in.
		let first: TabFirst?
		/// How many are new on it, signed in (Notifications' and Messages' unread counts).
		let badge: Badge?
		var id: String { label }

		/// The call it draws, signed in or not, before `first` chooses; nil where it needs an account.
		func root(signedIn: Bool) -> Call? {
			signedIn ? call : guest
		}

		/// Whether its root screen has a title: not one's own profile (an
		/// app's view of an actor, `describe_app`), which heads itself with its
		/// avatar and name, as Grain's iOS app's has an empty inline one.
		var titled: Bool { call.name != "describe_app" }

		/// Its icon as Grain's iOS app draws it, an SF Symbol.
		var symbol: String {
			switch icon {
			case "feed": "photo.on.rectangle"
			case "search": "magnifyingglass"
			case "compass": "safari"
			case "notification": "bell"
			case "send": "paperplane"
			case "people": "person"
			default: "square"
			}
		}
	}

	let domain: String
	let name: String
	let tabs: [Tab]
	/// Its look's palettes as HUDKit themes, by scheme.
	let light: Theme?
	let dark: Theme?
	/// Where the account chose light or dark, signed in: a call, the path to
	/// the choice in its answer (in a query's `response`), and the procedure
	/// after which it is asked again, as the web shell's `scheme` (theme.ts).
	let scheme: (call: Call, at: String, after: String?)?
	/// Its screens as URL paths, as the web shell's (routes.ts): what a
	/// tapped notification or a grain.social link opens.
	let routes: [Route]
	/// How the device registers for push, and what a tapped notification
	/// opens (HUD's docs/views.md, Push); nil where the file has no `push`.
	let push: PushPlan?
	/// Its sign-in screen (HUD's docs/views.md, Sign-in): heading, lines,
	/// whether it offers a new account, and who matches a typed handle;
	/// nil where the file has no `signIn`.
	let signIn: SignInPlan?
	/// What a row of the accounts shows, as the web shell's (`frame.account.picture`):
	/// the call each account's own profile is read with, and the paths of its
	/// picture, name and handle in the answer (in a query's `response`).
	let accountPicture: (call: Call, at: String?, name: String?, handle: String?)?
	/// What changed in the account's data, asked in one loop while the app
	/// is in front: its screens and badges read again by it (HUD's
	/// docs/views.md, "Event sources"); nil where the file names none.
	let events: EventSource?

	/// A tab's count: a call, the path to the number in its answer (in a
	/// query's `response`), and the entries of the app's event source that
	/// have it counted again (`on`); nil for one counted each minute alone.
	struct Badge: Sendable {
		let call: Call
		let count: String
		let on: [JSON]?
	}

	/// The one bundled with the app.
	static let bundled: GrainConfig = {
		guard let url = Bundle.main.url(forResource: "grain.social", withExtension: "json"),
			let data = try? Data(contentsOf: url),
			let json = try? JSONDecoder().decode(JSON.self, from: data)
		else { fatalError("grain.social.json is missing from the bundle.") }
		return GrainConfig(json)
	}()

	init(_ json: JSON) {
		domain = json.str("domain") ?? "grain.social"
		name = json.str("name") ?? domain
		tabs = (json["tabs"]?.array ?? []).compactMap { tab in
			guard let label = tab.str("label"), let call = Self.call(tab["call"]) else { return nil }
			let guest: Call? = tab["guest"]?.string == "call" ? call : Self.call(tab["guest"])
			let badge = Self.call(tab["badge"]?["call"]).map { Badge(call: $0, count: tab["badge"]?.str("count") ?? "count", on: tab["badge"]?["on"]?.array) }
			return Tab(label: label, icon: tab.str("icon") ?? "", wordmark: tab.str("wordmark"), call: call, guest: guest, path: tab.str("path"), first: TabFirst(tab["first"]), badge: badge)
		}
		events = EventSource(json["events"])
		let look = json["look"]
		let faces = Typefaces(body: Self.family(look?["fonts"]?.str("sans")), display: Self.family(look?["fonts"]?.str("display")))
		light = Self.theme(look?["light"], scheme: "light", name: name, faces: faces)
		dark = Self.theme(look?["dark"], scheme: "dark", name: name, faces: faces)
		scheme = Self.call(json["scheme"]?["call"]).flatMap { call in
			json["scheme"]?.str("at").map { (call, $0, json["scheme"]?.str("after")) }
		}
		routes = Route.all(in: json)
		push = PushPlan(json["push"])
		signIn = SignInPlan(app: json)
		let picture = json["frame"]?["account"]?["picture"]
		accountPicture = Self.call(picture?["call"]).map { ($0, picture?.str("at"), picture?.str("name"), picture?.str("handle")) }
	}

	/// A `{name, args}`.
	private static func call(_ json: JSON?) -> Call? {
		guard let name = json?.str("name") else { return nil }
		return Call(name, json?["args"]?.object ?? [:])
	}

	/// The family a CSS font list names first (`"Plus Jakarta Sans", -apple-system, …`),
	/// where the app bundles it (Fonts/, `UIAppFonts`); else nil, the system's.
	private static func family(_ list: String?) -> String? {
		guard let first = list?.split(separator: ",").first else { return nil }
		let family = first.trimmingCharacters(in: CharacterSet(charactersIn: "\"' ").union(.whitespaces))
		return UIFont.familyNames.contains(family) ? family : nil
	}

	/// A palette as a HUDKit theme, as `place.hud.defs#theme` has one, its text in `faces`.
	private static func theme(_ palette: JSON?, scheme: String, name: String, faces: Typefaces) -> Theme? {
		guard let palette else { return nil }
		var theme = Theme(["key": .string("grain-\(scheme)"), "name": .string(name), "colorScheme": .string(scheme), "palette": palette])
		theme?.typefaces = faces
		return theme
	}

	/// A palette colour for both schemes, following the system's.
	func color(_ role: Palette.Role) -> Color {
		let light = light?.palette?.colors[role]
		let dark = dark?.palette?.colors[role]
		return Color(UIColor { traits in
			let rgb = traits.userInterfaceStyle == .dark ? dark ?? light : light ?? dark
			guard let rgb else { return .label }
			return UIColor(red: CGFloat(rgb.red) / 255, green: CGFloat(rgb.green) / 255, blue: CGFloat(rgb.blue) / 255, alpha: 1)
		})
	}

	/// The theme for `scheme`.
	func theme(_ scheme: ColorScheme) -> Theme? {
		scheme == .dark ? dark ?? light : light ?? dark
	}
}

/// Titles in Syne ExtraBold, as the web shell sets its (`look.fonts.display`):
/// the bundled variable Syne (Fonts/Syne.ttf, `UIAppFonts`) at weight 800.
/// Without it, the system's, heavy and wide.
@MainActor
enum Titles {
	static func apply(_ config: GrainConfig) {
		let text = UIColor(config.color(.text))
		let bar = UINavigationBar.appearance()
		bar.largeTitleTextAttributes = [
			.font: display(size: 34),
			.foregroundColor: text,
		]
		bar.titleTextAttributes = [
			.font: display(size: 18),
			.foregroundColor: text,
		]
	}

	/// The variable font's weight axis, `wght`.
	private static let weightAxis = 0x7767_6874

	/// Syne at weight 800, `size` points.
	static func display(size: CGFloat) -> UIFont {
		guard let syne = UIFont(name: "Syne-Regular", size: size) else {
			return .systemFont(ofSize: size, weight: .heavy, width: .expanded)
		}
		let variation = UIFontDescriptor.AttributeName(rawValue: kCTFontVariationAttribute as String)
		return UIFont(descriptor: syne.fontDescriptor.addingAttributes([variation: [weightAxis: 800]]), size: size)
	}
}
