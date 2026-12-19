import SwiftUI

/// Grain's launch screen, which HUDShell keeps up until grain.social's first
/// page can be seen: Grain's background (`LaunchBackground`, the color
/// alone `UILaunchScreen` shows, so this carries on from it unseen), then
/// "grain" rising in letter by letter, then, if the page is still on its
/// way, a bar sweeping under it. With Reduce Motion, the wordmark is there
/// at once and nothing moves. Android's `GrainLaunch` draws the same.
struct GrainLaunch: View {
	@Environment(\.colorScheme) private var scheme
	@Environment(\.accessibilityReduceMotion) private var still
	@State private var start = Date.now

	var body: some View {
		ZStack {
			Color("LaunchBackground")
			TimelineView(.animation(paused: still)) { context in
				let t = still ? .infinity : context.date.timeIntervalSince(start)
				VStack(spacing: Self.gap) {
					HStack(spacing: 0) {
						ForEach(Array(Self.word.enumerated()), id: \.offset) { index, letter in
							let rise = Self.rise(t - Double(index) * Self.stagger)
							Text(String(letter))
								.font(.custom("Syne-ExtraBold", fixedSize: Self.size))
								.tracking(Self.size * Self.tracking)
								.foregroundStyle(scheme == .dark ? Self.markDark : Self.markLight)
								.opacity(rise)
								.offset(y: (1 - rise) * Self.lift)
						}
					}
					bar(t)
				}
				.offset(y: -Self.raised)
			}
		}
		.ignoresSafeArea()
		.accessibilityHidden(true)
	}

	/// The bar: its track, and on it a dash sweeping left to right, shown
	/// once the letters are in and the page still isn't.
	private func bar(_ t: Double) -> some View {
		let shown = still ? 0 : min(max((t - Self.barAt) / Self.barIn, 0), 1)
		let sweep = still ? 0 : Self.sweepCurve.value(at: (max(t - Self.barAt, 0) / Self.sweep).truncatingRemainder(dividingBy: 1))
		let dash = Self.barWidth * 0.45
		return Capsule()
			.fill(scheme == .dark ? Self.trackDark : Self.trackLight)
			.frame(width: Self.barWidth, height: Self.barHeight)
			.overlay(alignment: .leading) {
				Capsule()
					.fill(Self.primary)
					.frame(width: dash, height: Self.barHeight)
					.offset(x: (-1.1 + 3.5 * sweep) * dash)
			}
			.clipShape(Capsule())
			.opacity(shown)
	}

	/// How far a letter is in, 0 to 1, `t` seconds after it started.
	private static func rise(_ t: Double) -> Double {
		riseCurve.value(at: min(max(t / riseFor, 0), 1))
	}

	private static let word = "grain"
	/// The wordmark's size and tracking, as grain.social's (Syne ExtraBold, -0.035em).
	private static let size: CGFloat = 64
	private static let tracking: CGFloat = -0.035
	/// Each letter rises this far, over `riseFor`, `stagger` after the one before.
	private static let lift: CGFloat = 20
	private static let riseFor = 0.55
	private static let stagger = 0.07
	private static let riseCurve = UnitCurve.bezier(startControlPoint: UnitPoint(x: 0.2, y: 0.8), endControlPoint: UnitPoint(x: 0.2, y: 1))
	/// The bar comes in at `barAt`, over `barIn`, and sweeps once every `sweep`.
	private static let barAt = 0.9
	private static let barIn = 0.25
	private static let sweep = 1.1
	private static let sweepCurve = UnitCurve.bezier(startControlPoint: UnitPoint(x: 0.45, y: 0.05), endControlPoint: UnitPoint(x: 0.55, y: 0.95))
	private static let barWidth: CGFloat = 56
	private static let barHeight: CGFloat = 3
	private static let gap: CGFloat = 26
	/// The wordmark sits a little above the middle, as an eye takes the middle.
	private static let raised: CGFloat = 20

	// web/grain.social.json's look: text, border and primary, light and dark.
	private static let markLight = Color(red: 0x0D / 255, green: 0x14 / 255, blue: 0x24 / 255)
	private static let markDark = Color(red: 0xE2 / 255, green: 0xE8 / 255, blue: 0xF0 / 255)
	private static let trackLight = Color(red: 0xE2 / 255, green: 0xE6 / 255, blue: 0xEF / 255)
	private static let trackDark = Color(red: 0x1E / 255, green: 0x29 / 255, blue: 0x3B / 255)
	private static let primary = Color(red: 0x4A / 255, green: 0x5D / 255, blue: 0xF9 / 255)
}

#Preview {
	GrainLaunch()
}
