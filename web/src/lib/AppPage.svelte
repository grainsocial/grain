<script lang="ts">
	import { onMount } from 'svelte';
	import { Shell, type Answer, type App, type Navigation, type Screen } from '@hud/shell';
	import type { AccountsData } from '@hud/shell/server';
	import { say } from '@hud/renderer';
	import { afterNavigate, beforeNavigate, goto, replaceState } from '$app/navigation';
	import { page, updated } from '$app/state';
	import { HOST } from '#lib/app.ts';

	/**
	 * Grain as @hud/shell draws it, for any page: the screen the server read
	 * for its URL (a route's, or the sign-in screen), and what the layout
	 * read for every page, the app file in the page's language among it.
	 */
	let {
		screen,
		under = null,
		data
	}: {
		screen: Screen;
		under?: Promise<Answer> | null;
		data: {
			app: App;
			lang: string;
			signedIn: boolean;
			origin: string;
			now: number;
			counts: Promise<Record<number, number>> | null;
			picture: string | null;
			accounts: AccountsData | null;
		};
	} = $props();

	// The shell's history is SvelteKit's shallow routing: each entry's state
	// is `page.state.here`, made with `goto(…, { shallow })`, and the page the
	// server drew is entered once SvelteKit's router has it.
	const navigation: Navigation = {
		get here() {
			return page.state.here;
		},
		go: (url, here, replace) =>
			goto(url, { state: { here }, shallow: true, replace, persistState: true }),
		entered: (run) =>
			afterNavigate(({ type }) => {
				if (type === 'enter') run();
			})
	};

	// After a deploy (SvelteKit's version check, vite.config.ts), the next
	// move loads its page anew, from the new build, rather than drawing it
	// with this one.
	beforeNavigate(({ to, willUnload, cancel }) => {
		if (!updated.current || willUnload || !to?.url) return;
		cancel();
		location.href = to.url.href;
	});

	/** The site itself, schema.org's WebSite and Organization, said on the home page alone, as grain.social says it. */
	const site = $derived(
		JSON.stringify({
			'@context': 'https://schema.org',
			'@graph': [
				{
					'@type': 'WebSite',
					name: 'Grain',
					alternateName: 'grain.social',
					url: `${data.origin}/`
				},
				{
					'@type': 'Organization',
					name: 'Grain',
					url: `${data.origin}/`,
					logo: `${data.origin}/icon-512.png`,
					sameAs: [
						'https://bsky.app/profile/grain.social',
						'https://apps.apple.com/app/id6747730230'
					]
				}
			]
		})
	);

	// Back on a group's page from connecting Grain to it at its host, or
	// making its galleries members-only (grain-serve's
	// /groups/connect/callback, `?connect=`): what came of it, said once in
	// a toast, and taken off the address so a reload doesn't say it again.
	const CONNECTED = new Map<string, [text: string, alert: boolean]>([
		['connected', ['Grain is connected. Its galleries show here.', false]],
		['members-only', ["Only members see this group's galleries now.", false]],
		['refused', ['Only a group admin can connect Grain.', true]],
		['pool-refused', ["Your role can't make galleries members-only. Ask an admin.", true]],
		['failed', ["Grain couldn't connect to the group. Try again.", true]]
	]);
	onMount(() => {
		const url = new URL(location.href);
		const told = CONNECTED.get(url.searchParams.get('connect') ?? '');
		if (!told) return;
		say(told[0], told[1], 6000);
		url.searchParams.delete('connect');
		replaceState(url, page.state);
	});

	// Svelte ends a component's script at the first literal closing tag it meets, even in a string, so the tag's name is put together.
	const TAG = 'script';
</script>

<svelte:head>
	<!-- Safari's banner for Grain's iOS app, opening this page in it. -->
	<meta
		name="apple-itunes-app"
		content="app-id=6747730230, app-argument={data.origin + page.url.pathname + page.url.search}"
	/>
	{#if page.url.pathname === '/'}
		{@html `<${TAG} type="application/ld+json">${site}</${TAG}>`}
	{/if}
</svelte:head>

<Shell
	app={data.app}
	lang={data.lang}
	host={HOST}
	{navigation}
	{screen}
	{under}
	signedIn={data.signedIn}
	origin={data.origin}
	path={page.url.pathname + page.url.search}
	now={data.now}
	counts={data.counts}
	picture={data.picture}
	accounts={data.accounts}
/>
