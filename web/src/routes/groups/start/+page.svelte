<script lang="ts">
	import { onMount } from 'svelte';
	import { ErrorMessage, Glyph, Loading } from '@hud/renderer';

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

	/** Turnstile's widget, once it is drawn; whether it passed, which the button waits for; and whether the form is on its way. */
	let box: HTMLElement | undefined = $state();
	let passed = $state(false);
	let sending = $state(false);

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
	{#if sending}
		<Loading label={`Sending you to ${host}…`} />
	{:else if !standing}
		<ErrorMessage
			title="Grain couldn't check your account"
			message="Try again in a moment."
			onretry={() => location.reload()}
		/>
	{:else}
		{#if host}<p class="kicker">{host}</p>{/if}
		<h1>Start a group</h1>
		<p class="lead">
			{#if host}Groups live at {host}. Grain checks a few things first, then sends you there signed
				in and ready to start one.{:else}Starting a group from Grain isn't open yet.{/if}
		</p>
		<ul class="checks">
			<li class:met={standing.oldEnough === true}>
				<span class="mark" aria-hidden="true"
					><svg viewBox="0 0 24 24"><Glyph name={standing.oldEnough ? 'check' : 'minus'} /></svg
					></span
				>
				<span>Your account is at least {age} old</span>
			</li>
		</ul>
		{#if form?.error}
			<p class="notice" role="alert">{form.error}</p>
		{/if}
		{#if standing.labeledSpam}
			<p class="notice">Grain can't vouch for this account right now.</p>
		{:else if standing.accountAge === 'noHistory'}
			<p class="notice">
				Grain can only tell how old an account is from its did:plc history, and this account's DID
				is a did:web, so Grain can't vouch for it to start a group.
			</p>
		{:else if standing.accountAge === 'unknown'}
			<p class="notice">
				Grain couldn't check how old your account is just now. Try again in a moment.
			</p>
			<button class="button" type="button" onclick={() => location.reload()}>Try again</button>
		{:else if !standing.eligible}
			<p class="notice">
				{openOn ? `You can start a group on ${openOn}.` : "Grain can't vouch for this account yet."}
			</p>
			<a class="button" href="/groups">Back to Groups</a>
		{:else if host && !data.siteKey}
			<p class="notice">Starting a group from Grain isn't open here yet.</p>
		{:else if ready}
			<form method="POST" onsubmit={() => (sending = true)}>
				<div class="turnstile" bind:this={box}></div>
				<button class="button" type="submit" disabled={!passed}>Continue to {host}</button>
			</form>
		{/if}
	{/if}
</main>

<style>
	main {
		box-sizing: border-box;
		max-width: 36rem;
		margin: 0 auto;
		padding: var(--hud-space-5) var(--hud-space-4);
		color: var(--color-text-primary);
		font-family: var(--font-sans);
	}

	.back {
		display: inline-block;
		margin-bottom: var(--hud-space-4);
		color: var(--color-text-secondary);
		text-decoration: none;
	}

	.kicker {
		margin: 0;
		color: var(--color-text-secondary);
		font-size: var(--font-text-xs-size);
		letter-spacing: 0.06em;
		text-transform: uppercase;
	}

	h1 {
		margin: var(--hud-space-1) 0 var(--hud-space-2);
		font-size: var(--font-heading-lg-size);
		line-height: var(--font-heading-lg-line-height);
	}

	.lead {
		margin: 0 0 var(--hud-space-4);
		color: var(--color-text-secondary);
	}

	.checks {
		margin: 0 0 var(--hud-space-4);
		padding: 0;
		list-style: none;
	}

	.checks li {
		display: flex;
		align-items: center;
		gap: var(--hud-space-2);
		padding: var(--hud-space-1) 0;
		color: var(--color-text-secondary);
	}

	.mark {
		display: inline-grid;
		place-items: center;
		width: 1.25rem;
		height: 1.25rem;
		border-radius: var(--border-radius-full);
		background: var(--color-background-tertiary);
		color: var(--color-text-tertiary);
	}

	.met .mark {
		background: var(--hud-tint-green);
		color: var(--hud-color-on-role);
	}

	.mark svg {
		width: 0.8rem;
		height: 0.8rem;
		fill: none;
		stroke: currentColor;
		stroke-width: 3;
		stroke-linecap: round;
		stroke-linejoin: round;
	}

	.notice {
		margin: 0 0 var(--hud-space-4);
		padding: var(--hud-space-3) var(--hud-space-4);
		border: var(--border-width-regular) solid var(--color-border-warning);
		border-radius: var(--border-radius-md);
		background: var(--color-background-warning);
		color: var(--color-text-warning);
	}

	.turnstile {
		min-height: 65px;
		margin-bottom: var(--hud-space-4);
	}

	.button {
		display: inline-block;
		box-sizing: border-box;
		padding: var(--hud-space-2) var(--hud-space-5);
		border: 0;
		border-radius: var(--border-radius-full);
		background: var(--color-background-action);
		color: var(--color-text-on-action);
		font: inherit;
		font-weight: var(--font-weight-semibold);
		text-align: center;
		text-decoration: none;
		cursor: pointer;
	}

	form .button {
		width: 100%;
	}

	.button:disabled {
		opacity: 0.5;
		cursor: default;
	}
</style>
