import HUDKit
import SwiftUI

/// Signing in, as grain-ios's LoginView, from what the app file's `signIn`
/// says (HUDKit's `SignInPlan`): over Grain's photo, darkened, its wordmark,
/// the plan's heading and line, the handle field with the accounts its
/// typeahead finds for what is typed (200 ms after typing stops; arrows and
/// tab move through them, return picks one, a tap picks one and signs in),
/// Sign in, Create account where the plan offers one, and its legal line,
/// whose links open in Safari over the sheet. Signing in goes through the
/// HUD server's OAuth (HUDKit's `AuthServer` and `SignInRequest`), in the
/// system's browser sheet; what went wrong shows in red. Without a plan:
/// "Sign in to Grain", and no suggestions.
struct SignInSheet: View {
	let shell: Shell
	@State private var handle = ""
	@State private var searching = false
	@State private var suggestions: [FoundActor] = []
	@State private var search: Task<Void, Never>?
	/// The handle a suggestion filled in, which is not looked up again.
	@State private var picked: String?
	@State private var highlighted: Int?
	@State private var page: Page?
	@Namespace private var highlight
	@FocusState private var typing: Bool
	@Environment(\.webAuthenticationSession) private var web
	@Environment(\.dismiss) private var dismiss

	private var plan: SignInPlan {
		shell.config.signIn ?? SignInPlan(title: "Sign in to \(shell.config.name)", site: URL(string: "https://\(shell.config.domain)"))
	}

	/// The wordmark Home is titled with, else the app's name.
	private var wordmark: String {
		shell.config.tabs.lazy.compactMap(\.wordmark).first ?? shell.config.name
	}

	private var name: String { handle.trimmingCharacters(in: .whitespaces) }
	private var ready: Bool { !name.isEmpty && !shell.signingIn }

	var body: some View {
		NavigationStack {
			GeometryReader { geo in
				ScrollViewReader { proxy in
					ScrollView {
						VStack(spacing: 0) {
							Spacer(minLength: suggestions.isEmpty ? 40 : 20)
							form
							Spacer(minLength: 40)
						}
						.frame(minHeight: geo.size.height)
					}
					.scrollDismissesKeyboard(.interactively)
					.scrollIndicators(.hidden)
					.onChange(of: suggestions) { _, now in
						if now.isEmpty {
							highlighted = nil
						} else {
							if let at = highlighted, at >= now.count { highlighted = now.count - 1 }
							withAnimation { proxy.scrollTo("suggestions", anchor: .bottom) }
						}
					}
					.onChange(of: highlighted) { _, at in
						guard let at, suggestions.indices.contains(at) else { return }
						withAnimation(.easeInOut(duration: 0.2)) { proxy.scrollTo(suggestions[at].id, anchor: .center) }
					}
				}
			}
			.background {
				Image("login-bg")
					.resizable()
					.scaledToFill()
					.overlay(Color.black.opacity(0.4))
					.ignoresSafeArea()
					.accessibilityHidden(true)
			}
			.toolbar {
				ToolbarItem(placement: .cancellationAction) {
					Button("Cancel") { dismiss() }
						.tint(.white)
				}
			}
			.toolbarBackground(.hidden, for: .navigationBar)
		}
		.environment(\.colorScheme, .dark)
		.environment(\.openURL, OpenURLAction { url in
			page = Page(url: url)
			return .handled
		})
		.sheet(item: $page) { page in
			SafariView(url: page.url).ignoresSafeArea()
		}
		.presentationDetents([.large])
		.onChange(of: handle) { lookUp() }
		.onAppear { typing = true }
		.onDisappear { search?.cancel() }
	}

	private var form: some View {
		VStack(spacing: 0) {
			Text(wordmark)
				.font(Font(Titles.display(size: 44)))
				.foregroundStyle(.white)
				.padding(.bottom, suggestions.isEmpty ? 48 : 20)
				.accessibilityAddTraits(.isHeader)
			if suggestions.isEmpty {
				Text(plan.title)
					.font(.title3.weight(.semibold))
					.foregroundStyle(.white)
					.multilineTextAlignment(.center)
					.padding(.bottom, 6)
				if let text = plan.text {
					Text(plan.linked(text))
						.font(.footnote)
						.foregroundStyle(.white.opacity(0.7))
						.tint(.white)
						.multilineTextAlignment(.center)
				}
			}
			VStack(spacing: 16) {
				field
				if !suggestions.isEmpty { list }
				signInButton
				if let create = plan.create { creating(create) }
				if let legal = plan.legal {
					Text(plan.linked(legal))
						.font(.caption2)
						.foregroundStyle(.white.opacity(0.5))
						.tint(.white.opacity(0.7))
						.multilineTextAlignment(.center)
				}
			}
			.padding(24)
			if let failure = shell.signInError {
				Text(failure)
					.font(.caption)
					.foregroundStyle(.red)
					.multilineTextAlignment(.center)
					.padding(.horizontal, 24)
			}
		}
	}

	private var field: some View {
		HStack(spacing: 10) {
			Image(systemName: "at")
				.font(.body.weight(.medium))
				.foregroundStyle(.white.opacity(0.5))
				.accessibilityHidden(true)
			let placeholder = plan.placeholder ?? "alice.bsky.social"
			TextField(placeholder, text: $handle, prompt: Text(placeholder).foregroundStyle(.white.opacity(0.5)))
				.foregroundStyle(.white)
				.textContentType(.username)
				.textInputAutocapitalization(.never)
				.autocorrectionDisabled()
				.keyboardType(.URL)
				.submitLabel(.go)
				.focused($typing)
				.onSubmit(submit)
				.onKeyPress(.downArrow) { move(by: 1) }
				.onKeyPress(.upArrow) { move(by: -1) }
				.onKeyPress(.tab) { move(by: 1, wrap: true) }
				.accessibilityLabel("Your handle")
			if searching {
				ProgressView()
					.tint(.white.opacity(0.7))
					.scaleEffect(0.8)
			}
		}
		.padding(.horizontal, 16)
		.padding(.vertical, 14)
		.background(.white.opacity(0.15), in: .rect(cornerRadius: 12))
		.overlay(RoundedRectangle(cornerRadius: 12).stroke(.white.opacity(0.25), lineWidth: 1))
	}

	private var list: some View {
		VStack(spacing: 0) {
			ForEach(Array(suggestions.enumerated()), id: \.element.id) { i, actor in
				Button { pick(actor) } label: {
					HStack(spacing: 10) {
						SuggestionAvatar(actor: actor)
						VStack(alignment: .leading, spacing: 1) {
							if let name = actor.displayName {
								Text(name)
									.font(.subheadline.weight(.medium))
									.foregroundStyle(.white)
									.lineLimit(1)
							}
							Text("@\(actor.handle)")
								.font(.caption)
								.foregroundStyle(.white.opacity(0.6))
								.lineLimit(1)
						}
						Spacer(minLength: 0)
					}
					.padding(.horizontal, 16)
					.padding(.vertical, 8)
					.background {
						if highlighted == i {
							RoundedRectangle(cornerRadius: 12)
								.fill(shell.config.color(.primary).opacity(0.45))
								.padding(.horizontal, 6)
								.padding(.vertical, 2)
								.matchedGeometryEffect(id: "highlight", in: highlight)
						}
					}
					.contentShape(.rect)
				}
				.buttonStyle(.plain)
				.id(actor.id)
				.accessibilityLabel(actor.displayName.map { "\($0), @\(actor.handle)" } ?? "@\(actor.handle)")
				if i < suggestions.count - 1 {
					Divider()
						.background(.white.opacity(0.15))
						.padding(.leading, 58)
				}
			}
		}
		.padding(.vertical, 4)
		.background(.white.opacity(0.1), in: .rect(cornerRadius: 12))
		.overlay(RoundedRectangle(cornerRadius: 12).stroke(.white.opacity(0.2), lineWidth: 1))
		.id("suggestions")
	}

	private var signInButton: some View {
		Button(action: go) {
			Group {
				if shell.signingIn {
					ProgressView().tint(.black)
				} else {
					Text("Sign in").font(.body.weight(.semibold))
				}
			}
			.frame(maxWidth: .infinity)
			.padding(.vertical, 14)
			.contentShape(.rect)
		}
		.buttonStyle(.plain)
		.background(.white, in: .rect(cornerRadius: 12))
		.foregroundStyle(.black)
		.disabled(!ready)
		.opacity(name.isEmpty ? 0.4 : 1)
	}

	private func creating(_ create: SignInPlan.Create) -> some View {
		VStack(spacing: 8) {
			if let text = create.text {
				Text(text)
					.font(.footnote)
					.foregroundStyle(.white.opacity(0.6))
			}
			Button(action: createAccount) {
				Text(create.label)
					.font(.body.weight(.semibold))
					.frame(maxWidth: .infinity)
					.padding(.vertical, 14)
					.contentShape(.rect)
			}
			.buttonStyle(.plain)
			.background(.white.opacity(0.15), in: .rect(cornerRadius: 12))
			.overlay(RoundedRectangle(cornerRadius: 12).stroke(.white.opacity(0.25), lineWidth: 1))
			.foregroundStyle(.white)
			.disabled(shell.signingIn)
		}
	}

	/// Asks the typeahead for what is typed, 200 ms after typing stops; a
	/// lookup overtaken by more typing is let go.
	private func lookUp() {
		search?.cancel()
		guard let typeahead = plan.typeahead, handle != picked, typeahead.request(for: handle) != nil else {
			searching = false
			suggestions = []
			return
		}
		searching = true
		let typed = handle
		search = Task {
			try? await Task.sleep(for: .milliseconds(200))
			guard !Task.isCancelled else { return }
			let found = await typeahead.search(typed)
			guard !Task.isCancelled else { return }
			suggestions = found
			searching = false
		}
	}

	/// Moves the highlight through the suggestions, as LoginView's
	/// `moveSuggestionHighlight`: `wrap` (tab) goes from the last back to
	/// the first; up from the first lets it go, back to the field.
	private func move(by delta: Int, wrap: Bool = false) -> KeyPress.Result {
		guard !suggestions.isEmpty else { return .ignored }
		let last = suggestions.count - 1
		withAnimation(.spring(response: 0.3, dampingFraction: 0.82)) {
			if let at = highlighted {
				let next = at + delta
				highlighted = next < 0 ? nil : next > last ? (wrap ? 0 : last) : next
			} else {
				highlighted = delta >= 0 ? 0 : last
			}
		}
		return .handled
	}

	/// Return: the highlighted suggestion, else what is typed.
	private func submit() {
		if let at = highlighted, suggestions.indices.contains(at) {
			pick(suggestions[at])
		} else {
			go()
		}
	}

	/// Fills it in and signs in at once, as the button would.
	private func pick(_ actor: FoundActor) {
		picked = actor.handle
		handle = actor.handle
		go()
	}

	private func go() {
		guard ready else { return }
		typing = false
		search?.cancel()
		searching = false
		suggestions = []
		let name = name
		Task { await shell.signIn(name, using: web) }
	}

	private func createAccount() {
		guard !shell.signingIn else { return }
		typing = false
		Task { await shell.signIn(create: true, using: web) }
	}
}

/// A suggestion's face, 32 points: its avatar, else its fallback where
/// that fails to load, else a placeholder.
private struct SuggestionAvatar: View {
	let actor: FoundActor

	var body: some View {
		AsyncImage(url: actor.avatar ?? actor.avatarFallback) { phase in
			if let image = phase.image {
				image.resizable().scaledToFill()
			} else if case .failure = phase, actor.avatar != nil, let fallback = actor.avatarFallback {
				AsyncImage(url: fallback) { phase in
					if let image = phase.image { image.resizable().scaledToFill() } else { placeholder }
				}
			} else {
				placeholder
			}
		}
		.frame(width: 32, height: 32)
		.clipShape(.circle)
		.accessibilityHidden(true)
	}

	private var placeholder: some View {
		Image(systemName: "person.crop.circle.fill")
			.resizable()
			.foregroundStyle(.white.opacity(0.4))
	}
}
