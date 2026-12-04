<script lang="ts">
	import { onMount } from 'svelte';
	import { ErrorMessage, Loading, Tree, type UiNode, type UiTree } from '@hud/renderer';

	let { data, form } = $props();

	/** The Turnstile action the widget names, which grain-serve holds a token to (`admission::ACTION`). */
	const ACTION = 'start-group';

	type Turnstile = {
		render(el: HTMLElement, options: Record<string, unknown>): string;
		remove(id: string): void;
	};
	type Turnstiled = { turnstile?: Turnstile; onGrainTurnstile?: () => void };

	const DAY = 86_400_000;

	const standing = $derived(data.eligibility);
	/** The group host, by its name: where the admission goes. */
	const host = $derived(standing?.host ? new URL(standing.host).host : null);
	const ready = $derived(standing?.eligible === true && host !== null && data.siteKey !== null);
	/** Whether the page is hydrated: until then its date is written as the server wrote it (en-US, UTC), then in the reader's locale and time zone, as the app's components write dates. */
	let hydrated = $state(false);
	/** How old, in days, an account must be, as grain-serve says: a week unless it is set otherwise. */
	const days = $derived(standing?.minimumAgeDays ?? 7);
	/** The requirement, in words. */
	const age = $derived(days === 7 ? 'a week' : days === 1 ? 'a day' : `${days} days`);
	/** When the account is old enough, written as a date: where it is not yet. */
	const openOn = $derived.by(() => {
		const made = standing?.accountCreatedAt ? Date.parse(standing.accountCreatedAt) : NaN;
		if (standing?.oldEnough !== false || Number.isNaN(made)) return null;
		const format = hydrated
			? new Intl.DateTimeFormat(undefined, { dateStyle: 'medium' })
			: new Intl.DateTimeFormat('en-US', { dateStyle: 'medium', timeZone: 'UTC' });
		return format.format(made + days * DAY);
	});

	const text = (value: string, style = 'body'): UiNode => ({
		c: 'Text',
		p: { runs: [{ text: value }], style }
	});
	const button = (label: string, url: string): UiNode => ({
		c: 'Link',
		p: { label, style: 'button', open: { url } }
	});
	/** Where the account can't go on, why, and the way back. */
	const stopped = (
		title: string,
		words: string,
		action: UiNode | null = button('Back to Groups', '/groups')
	): UiNode => ({
		c: 'Empty',
		p: { icon: 'people', title, text: words },
		k: action ? [action] : []
	});

	/** Why the account can't start a group from here, where it can't. */
	const why = $derived.by((): UiNode | null => {
		if (!standing) return null;
		if (!host) return stopped("Starting a group from Grain isn't open yet", 'Check back soon.');
		if (standing.labeledSpam)
			return stopped("Grain can't vouch for this account right now", 'You can still join groups.');
		if (standing.accountAge === 'noHistory')
			return stopped(
				"Grain can't vouch for this account",
				"Grain tells how old an account is from its did:plc history, and this account's DID is a did:web."
			);
		if (standing.accountAge === 'unknown')
			return stopped(
				"Grain couldn't check how old your account is",
				'Try again in a moment.',
				button('Try again', '/groups/start')
			);
		if (!standing.eligible)
			return stopped(
				openOn ? `You can start a group on ${openOn}` : "Grain can't vouch for this account yet",
				`Grain vouches for accounts at least ${age} old.`
			);
		if (!data.siteKey)
			return stopped("Starting a group from Grain isn't open here yet", 'Check back soon.');
		return null;
	});

	/** The page as the app's views draw one: who it is for, what Grain checks, and why not, where it stops. */
	const page = $derived.by((): UiTree => {
		const met = standing?.oldEnough === true;
		const check: UiNode = {
			c: 'List',
			p: { style: 'rows' },
			items: [
				{
					k: [
						{
							c: 'Row',
							p: { gap: 'sm', align: 'center' },
							k: [
								{
									c: 'Icon',
									p: met
										? { name: 'check', tint: 'green', label: 'Done' }
										: { name: 'clock', tint: 'gray', label: 'Not yet' }
								},
								text(`Your account is at least ${age} old`)
							]
						}
					]
				}
			]
		};
		const lead = host
			? `Groups live at ${host}. Grain checks a few things first, then sends you there signed in and ready to start one.`
			: "Starting a group from Grain isn't open yet.";
		return {
			v: 1,
			trusted: true,
			root: {
				c: 'Stack',
				p: { gap: 'lg' },
				k: [
					{
						c: 'Header',
						p: { ...(host && { kicker: host }), title: 'Start a group', subtitle: lead }
					},
					check,
					...(why ? [why] : [])
				]
			}
		};
	});

	/** Turnstile's widget, once it is drawn; whether it passed, which the button waits for; and whether the form is on its way. */
	let box: HTMLElement | undefined = $state();
	let passed = $state(false);
	let sending = $state(false);

	/**
	 * The form sent: once, its button held. The form stays on the page, its
	 * widget's token in it, as the browser takes it after this: one taken off
	 * the page now is never sent (Chrome cancels it, the form not
	 * connected), so the page is hidden under the loading state, not removed.
	 */
	function send(event: SubmitEvent) {
		if (sending) event.preventDefault();
		sending = true;
	}

	// The widget, drawn explicitly so the button knows when it passed: its
	// token goes with the form as `cf-turnstile-response`, which grain-serve
	// verifies. A form sent leaves the page, and one refused draws it anew,
	// so a token is never sent twice.
	onMount(() => {
		hydrated = true;
		if (!ready || !box) return;
		const w = window as unknown as Turnstiled;
		let id: string | undefined;
		const render = () => {
			id = w.turnstile!.render(box!, {
				sitekey: data.siteKey,
				action: ACTION,
				theme: 'auto',
				callback: () => (passed = true),
				'expired-callback': () => (passed = false),
				'error-callback': () => (passed = false)
			});
			delete w.onGrainTurnstile;
		};
		if (w.turnstile) render();
		else {
			w.onGrainTurnstile = render;
			const script = document.createElement('script');
			script.src =
				'https://challenges.cloudflare.com/turnstile/v0/api.js?onload=onGrainTurnstile&render=explicit';
			script.async = true;
			document.head.append(script);
		}
		return () => {
			delete w.onGrainTurnstile;
			if (id !== undefined) w.turnstile?.remove(id);
		};
	});
</script>

<svelte:head>
	<title>Start a group · Grain</title>
	<meta name="robots" content="noindex" />
</svelte:head>

<main>
	<a class="back" href="/groups">‹ Groups</a>
	{#if !standing}
		<ErrorMessage
			title="Grain couldn't check your account"
			message="Try again in a moment."
			onretry={() => location.reload()}
		/>
	{:else}
		{#if sending}
			<Loading label={`Sending you to ${host}…`} />
		{/if}
		<div class="page" hidden={sending}>
			<Tree ui={page} onopenlink={(url) => location.assign(url)} />
			{#if form?.error}
				<ErrorMessage title="Grain couldn't send you on" message={form.error} />
			{/if}
			{#if ready}
				<form method="POST" onsubmit={send}>
					<div class="turnstile" bind:this={box}></div>
					<button class="button" type="submit" disabled={!passed || sending} aria-busy={sending}
						>Continue to {host}</button
					>
				</form>
			{/if}
		</div>
	{/if}
</main>

<style>
	/* As the app's screens: its reading width, centred, at the frame's padding. */
	main {
		box-sizing: border-box;
		max-width: 40rem;
		margin: 0 auto;
		padding: var(--hud-space-4);
		color: var(--color-text-primary);
		font-family: var(--font-sans);
	}

	.back {
		display: inline-block;
		margin-bottom: var(--hud-space-4);
		color: var(--color-text-info);
		font-weight: var(--font-weight-semibold);
		text-decoration: none;
	}

	.page {
		display: flex;
		flex-direction: column;
		gap: var(--hud-space-4);
	}

	.page[hidden] {
		display: none;
	}

	.turnstile {
		min-height: 65px;
		margin-bottom: var(--hud-space-4);
	}

	/* The page's one act, as the renderer draws a view's button. */
	.button {
		padding: var(--hud-space-2) var(--hud-space-4);
		border: var(--border-width-regular) solid var(--color-background-action);
		border-radius: var(--border-radius-full);
		background: var(--color-background-action);
		color: var(--color-text-on-action);
		font: inherit;
		font-size: var(--font-text-sm-size);
		font-weight: var(--font-weight-semibold);
		cursor: pointer;
	}

	.button:disabled {
		opacity: 0.5;
		cursor: default;
	}

	.button:focus-visible {
		outline: 2px solid var(--color-ring-primary);
		outline-offset: 2px;
	}
</style>
