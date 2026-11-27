import HUDKit
import SwiftUI

/// People's stories, as a `pages` list (Grain's stories strip) opened them,
/// or one story's screen alone (a `pager` route's call: a profile's Stories
/// cover, a story's link, a notification's): one page per call, each read
/// as a level (a tab chosen on it swapped in there), and the one in front.
/// Only the page tapped may open the form its call opens at (Your story's
/// `compose`, with none), and only until it is left (`opensForms`), as the
/// web's pager. Where it does, no stories are drawn: that form alone is
/// (`alone`), over the tabs, and it closing, sent or not, closes them, as
/// Grain's Your story with none goes to the camera and back.
@MainActor @Observable
final class Stories: Identifiable {
	let tab: Int
	let levels: [Level]
	private(set) var at: Int
	/// The page tapped, as the stories opened.
	let tapped: Int
	/// Whether the page tapped was left: from then on, no page opens a form by itself.
	private(set) var leftTapped = false
	/// Whether the page tapped's call opens at a form (its `compose`).
	let composes: Bool

	init(_ pages: Pages, tab: Int) {
		self.tab = tab
		levels = pages.calls.map(Level.init)
		let at = min(max(pages.at, 0), max(pages.calls.count - 1, 0))
		self.at = at
		tapped = at
		composes = pages.calls.indices.contains(at) && pages.calls[at].args["compose"] != nil
	}

	/// Whether page `i` may open the form its call opens at by itself.
	func opensForms(_ i: Int) -> Bool { i == tapped && !leftTapped }

	/// Whether the page tapped is drawn as its form alone: its call opens at
	/// one, and until it answers afresh (not its tree as last drawn, which
	/// may be either), it may be only that; once it has, where it is.
	var alone: Bool {
		guard composes, !leftTapped else { return false }
		let level = levels[tapped]
		guard let drawn = level.drawn, !level.refreshing, !level.swapping else { return true }
		return drawn.opensAtForm
	}

	/// To page `to`: leaving the page tapped, no page opens a form by itself again.
	func move(to: Int) {
		if at == tapped, to != tapped { leftTapped = true }
		at = to
	}
}

/// The stories over the tabs, full screen on black, paged as Grain's iOS
/// app pages people's stories (StoryViewer, DragToDismiss): the page in
/// front with its neighbours either side read and drawn ahead, inactive.
/// Dragged sideways, the page follows the finger, shrinking and fading as
/// the neighbour that way comes in, growing; let go past a quarter of the
/// width, or flicked, it goes on with a spring, else springs back; with no
/// neighbour that way, it gives as a rubber band. Its `Slides` running off
/// an end goes on the same way: past the last page, the stories close.
/// Dragged down, it follows and shrinks a little, and past a third of the
/// height, or flicked, it closes. Taps and holds go to the page's `Slides`.
struct StoryPager: View {
	let stories: Stories
	let shell: Shell
	@State private var dx: CGFloat = 0
	@State private var dy: CGFloat = 0
	@State private var lock: Lock?
	/// A page turn or a close animating: no drag, no turn, until it is done.
	@State private var moving = false
	/// Closing by fading, as when the last page ran out.
	@State private var fading = false
	@State private var size: CGSize = .zero

	private enum Lock {
		case sideways, down, none
	}

	private static let spring = Animation.spring(response: 0.28, dampingFraction: 0.88)

	private var width: CGFloat { max(size.width, 1) }
	private var height: CGFloat { max(size.height, 1) }
	/// How far the drag sideways has gone, 0 to 1.
	private var swipe: CGFloat { min(abs(dx) / width, 1) }
	/// How far the drag down has gone, 0 to 1.
	private var down: CGFloat { min(dy / 300, 1) }

	var body: some View {
		Group {
			if stories.alone {
				// Your story with none: its form alone over the tabs, nothing drawn
				// meanwhile; it closing, sent or not, closes the stories.
				page(stories.tapped, alone: { shell.closeStories() })
			} else {
				pager
			}
		}
		.presentationBackground(.clear)
	}

	/// Page `i`, wired to the stories; with `alone`, drawn as its form alone.
	private func page(_ i: Int, alone: (@MainActor () -> Void)? = nil) -> some View {
		StoryPage(
			level: stories.levels[i],
			shell: shell,
			active: i == stories.at && !fading,
			opensForms: stories.opensForms(i),
			alone: alone,
			open: { call in
				shell.closeStories()
				shell.open(call, in: stories.tab)
			},
			replace: { shell.replace(stories.levels[i], with: $0) },
			end: { way in if i == stories.at { end(way) } },
			// A story deleted (an action that leaves): the stories close.
			leave: { fadeAway() },
			// Its comments as a sheet over it, the story held meanwhile.
			sheet: { shell.openSheet($0, in: stories.tab) },
			wrote: { shell.wrote(on: stories.levels[i], in: stories.tab) },
			held: shell.sheet != nil
		)
		.id(ObjectIdentifier(stories.levels[i]))
	}

	private var pager: some View {
		let shown = max(stories.at - 1, 0)...min(stories.at + 1, stories.levels.count - 1)
		return ZStack {
			Color.black
				.opacity(1 - down)
				.ignoresSafeArea()
			ZStack {
				ForEach(Array(shown), id: \.self) { i in
					page(i)
						.offset(x: offset(i))
						.scaleEffect(scale(i))
						.opacity(opacity(i))
						.zIndex(i == stories.at ? 1 : 0)
						.allowsHitTesting(i == stories.at)
				}
			}
			// The slides' top row ends before the ✕, their ⋯ just before it.
			.environment(\.slidesTrailing, Self.close - Space.s3)
			.overlay(alignment: .topTrailing) {
				Button {
					fadeAway()
				} label: {
					Image(systemName: "xmark")
						.font(.body.weight(.semibold))
						.foregroundStyle(.white)
						.frame(width: Self.close, height: 44)
						.contentShape(.rect)
				}
				.accessibilityLabel("Close")
				// Centred on the slides' top row (its face 32 high, 18 down).
				.padding(.top, Space.s3)
			}
			.offset(y: dy)
			.scaleEffect(1 - down * 0.1)
			.opacity(fading ? 0 : 1)
			.scaleEffect(fading ? 0.92 : 1)
		}
		.onGeometryChange(for: CGSize.self) { $0.size } action: { size = $0 }
		.contentShape(.rect)
		.simultaneousGesture(drag)
		.environment(\.hudTheme, shell.config.dark)
		.preferredColorScheme(.dark)
		.sheet(item: Binding(get: { shell.sheet?.overStories == true ? shell.sheet : nil }, set: { if $0 == nil { shell.sheet = nil } })) { sheet in
			SheetScreen(shell: shell, sheet: sheet)
		}
	}

	/// The room the ✕ takes at the end of the slides' top row.
	private static let close: CGFloat = 44

	// MARK: Each page's place

	private func offset(_ i: Int) -> CGFloat {
		if i == stories.at { return dx }
		return dx + (i > stories.at ? width : -width)
	}

	/// The neighbour coming in: the one on the side the page is dragged from.
	private func coming(_ i: Int) -> Bool {
		(i > stories.at && dx < 0) || (i < stories.at && dx > 0)
	}

	private func scale(_ i: Int) -> CGFloat {
		if i == stories.at { return 1 - swipe * 0.08 }
		return coming(i) ? 0.92 + swipe * 0.08 : 0.92
	}

	private func opacity(_ i: Int) -> Double {
		if i == stories.at { return 1 - swipe }
		return coming(i) ? swipe : 0
	}

	// MARK: Dragging

	private var drag: some Gesture {
		DragGesture(minimumDistance: 15)
			.onChanged { value in
				guard !moving else { return }
				let t = value.translation
				if lock == nil {
					lock = abs(t.width) > abs(t.height) ? .sideways : t.height > 0 ? .down : Lock.none
				}
				switch lock {
				case .sideways:
					dx = neighbour(forward: t.width < 0) != nil ? min(max(t.width, -width), width) : rubber(t.width)
				case .down:
					dy = max(t.height, 0)
				default:
					break
				}
			}
			.onEnded { value in
				defer { lock = nil }
				guard !moving else { return }
				switch lock {
				case .sideways:
					let t = value.translation.width
					let flick = value.velocity.width
					let forward = t < 0
					let far = abs(t) > width * 0.25 || (abs(flick) > 500 && (flick < 0) == forward)
					if far, neighbour(forward: forward) != nil {
						turn(forward: forward)
					} else {
						withAnimation(Self.spring) { dx = 0 }
					}
				case .down:
					if dy > height * 0.35 || value.velocity.height > 1200 {
						throwDown()
					} else {
						withAnimation(Self.spring) { dy = 0 }
					}
				default:
					break
				}
			}
	}

	/// A drag past an end, given as a rubber band: less the further it goes.
	private func rubber(_ t: CGFloat) -> CGFloat {
		let give = (1 - 1 / (abs(t) * 0.55 / width + 1)) * width
		return t < 0 ? -give : give
	}

	private func neighbour(forward: Bool) -> Int? {
		let to = stories.at + (forward ? 1 : -1)
		return stories.levels.indices.contains(to) ? to : nil
	}

	// MARK: Going on, and closing

	/// A page's `Slides` ran off an end: on to the next page (past the last,
	/// closing), or back to the previous one (before the first, nothing).
	private func end(_ way: Way) {
		guard !moving, lock == nil else { return }
		switch way {
		case .next:
			if neighbour(forward: true) != nil { turn(forward: true) } else { fadeAway() }
		case .previous:
			if neighbour(forward: false) != nil { turn(forward: false) }
		}
	}

	private func turn(forward: Bool) {
		guard let to = neighbour(forward: forward), !moving else { return }
		moving = true
		withAnimation(Self.spring, completionCriteria: .removed) {
			dx = forward ? -width : width
		} completion: {
			var still = Transaction()
			still.disablesAnimations = true
			withTransaction(still) {
				stories.move(to: to)
				dx = 0
			}
			moving = false
		}
	}

	/// Close by fading and shrinking, as Grain does when the last story ends.
	private func fadeAway() {
		guard !moving else { return }
		moving = true
		withAnimation(.easeOut(duration: 0.2)) {
			fading = true
		} completion: {
			shell.closeStories()
		}
	}

	/// Close by throwing it on down, off the screen.
	private func throwDown() {
		moving = true
		withAnimation(.easeIn(duration: 0.22)) {
			dy = height + 100
		} completion: {
			shell.closeStories()
		}
	}
}

/// One page of the stories: its call's answer drawn by HUDKit with a
/// context of its own, in front or drawn ahead (`active`); with `alone`,
/// only the form its call opens at (`OpenedForm`), once it answers afresh,
/// nothing before, `alone` told as it closes or its write reads it again.
private struct StoryPage: View {
	let level: Level
	let shell: Shell
	let active: Bool
	/// Whether a form its call opens at may open by itself (the page tapped, until left).
	let opensForms: Bool
	/// Drawn as its form alone: told as that is done, sent or not.
	let alone: (@MainActor () -> Void)?
	let open: @MainActor (Call) -> Void
	let replace: @MainActor (Call) -> Void
	let end: @MainActor (Way) -> Void
	let leave: @MainActor () -> Void
	let sheet: @MainActor (Call) -> Void
	/// The account wrote on it (`Shell.wrote`).
	let wrote: @MainActor () -> Void
	/// A sheet is up over it: its slides wait where they are.
	let held: Bool
	@State private var context: ViewContext
	/// What is drawn: the level's answer its context was wired for.
	@State private var shown: Drawn?

	init(
		level: Level,
		shell: Shell,
		active: Bool,
		opensForms: Bool,
		alone: (@MainActor () -> Void)?,
		open: @escaping @MainActor (Call) -> Void,
		replace: @escaping @MainActor (Call) -> Void,
		end: @escaping @MainActor (Way) -> Void,
		leave: @escaping @MainActor () -> Void,
		sheet: @escaping @MainActor (Call) -> Void,
		wrote: @escaping @MainActor () -> Void,
		held: Bool
	) {
		self.level = level
		self.shell = shell
		self.active = active
		self.opensForms = opensForms
		self.alone = alone
		self.open = open
		self.replace = replace
		self.end = end
		self.leave = leave
		self.sheet = sheet
		self.wrote = wrote
		self.held = held
		let context = ViewContext()
		context.opensForms = opensForms
		context.active = active
		context.held = held
		_context = State(initialValue: context)
	}

	var body: some View {
		Group {
			if let alone {
				// Nothing until it answers afresh, but a view, so it loads.
				if let drawn = shown, !level.refreshing, !level.swapping {
					OpenedForm(drawn: drawn, context: context, done: alone)
				} else {
					Color.clear
				}
			} else if level.needsSignIn {
				SignInAsk(shell: shell, words: "Sign in to see this")
			} else if let drawn = shown {
				ResultView(drawn: drawn, context: context, onRetry: retry)
			} else {
				// A story never seen here loads as a story would draw: HUD's story skeleton.
				SkeletonView(node: Skeleton.recall(level.call, otherwise: Skeleton.slides), delayed: true)
			}
		}
		.frame(maxWidth: .infinity, maxHeight: .infinity)
		.hudText()
		.task(id: ObjectIdentifier(level)) {
			if level.drawn == nil { await level.load(shell.client) }
		}
		// Each answer drawn once its context is wired for it.
		.onChange(of: Answer(level: ObjectIdentifier(level), count: level.answers), initial: true) {
			configure()
			shown = level.drawn
		}
		.onChange(of: level.slow && level.swapping, initial: true) { _, slow in context.pending = slow }
		.onChange(of: opensForms) { context.opensForms = opensForms }
		.onChange(of: active) {
			context.opensForms = opensForms
			context.active = active
		}
		.onChange(of: held) { context.held = held }
	}

	private var retry: () -> Void {
		let level = level
		let client = shell.client
		return { Task { await level.load(client) } }
	}

	private func configure() {
		context.wire(level: level, shell: shell, open: open, root: nil, replace: replace, pages: nil, sheet: sheet, leave: leave, wrote: wrote)
		context.onEnd = end
		// Sent alone, the stories close rather than read its page again.
		if let alone { context.onReload = { alone() } }
	}
}
