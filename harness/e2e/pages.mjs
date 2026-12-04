// What the flows share: the world they run over, and how a screen is
// opened, signed in to and written from, as a person does it.

import { expect } from '@playwright/test';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { logs, TURNSTILE_TOKEN } from './setup.mjs';

export const world = JSON.parse(process.env.E2E_WORLD);
export const who = Object.fromEntries(world.accounts.map((a) => [a.handle.split('.')[0], a]));
export const url = (path) => world.base + path;

/// Cloudflare's Turnstile script, as /groups/start loads it, faked: its
/// widget passes at once, putting the testing key's token in the form as
/// the real one does (a hidden `cf-turnstile-response`) and telling the
/// page, and the page's `onload` is called as the script's URL names it.
const TURNSTILE = `(() => {
	let drawn = 0;
	const widgets = new Map();
	window.turnstile = {
		render(el, options) {
			const input = document.createElement('input');
			input.type = 'hidden';
			input.name = 'cf-turnstile-response';
			input.value = ${JSON.stringify(TURNSTILE_TOKEN)};
			el.append(input);
			const id = String(++drawn);
			widgets.set(id, input);
			options.callback?.(input.value);
			return id;
		},
		remove(id) {
			widgets.get(id)?.remove();
			widgets.delete(id);
		}
	};
	const onload = new URL(document.currentScript.src).searchParams.get('onload');
	if (onload) window[onload]?.();
})();`;

/// What the browsers said that a screen did not show: errors, and requests
/// that failed, newest last.
export const said = [];

/// A browser of its own, signed in to no one, its page ready to open. It
/// reaches the web, the image CDN and the PDS, and nothing else: anything
/// off the world is refused, so no flow reads or writes past it, and
/// Cloudflare's Turnstile script is the fake above.
export const browse = async (browser) => {
	const context = await browser.newContext();
	const local = new Set(
		['127.0.0.1', 'localhost', world.base, world.cdn].map((at) =>
			at.includes('//') ? new URL(at).hostname : at
		)
	);
	await context.route(
		(u) => !local.has(u.hostname),
		(route) => route.abort('blockedbyclient')
	);
	await context.route('https://challenges.cloudflare.com/turnstile/v0/api.js*', (route) =>
		route.fulfill({ contentType: 'text/javascript', body: TURNSTILE })
	);
	const page = await context.newPage();
	// What the browser said, for a flow that fails to show.
	page.on('console', (m) => m.type() === 'error' && said.push(`console: ${m.text()}`));
	page.on('pageerror', (e) => said.push(`page error: ${e.message}`));
	page.on('requestfailed', (r) => said.push(`failed: ${r.url()} ${r.failure()?.errorText}`));
	return page;
};

/// The records of `collection` in `name`'s public repo, read from their PDS.
export const records = async (name, collection) => {
	const asked = `${world.pds}/xrpc/com.atproto.repo.listRecords?repo=${who[name].did}&collection=${collection}&limit=100`;
	return (await fetch(asked).then((r) => r.json())).records ?? [];
};

/// The record `rkey` of `collection` in `name`'s public repo: null for none.
export const record = async (name, collection, rkey) => {
	const asked = `${world.pds}/xrpc/com.atproto.repo.getRecord?repo=${who[name].did}&collection=${collection}&rkey=${rkey}`;
	const res = await fetch(asked);
	return res.ok ? res.json() : null;
};

/// Until the page is still: its scripts loaded and the server's drawing
/// hydrated, as a click before that reaches no handler.
export const ready = (page) => page.waitForLoadState('networkidle');

/// `page` at `path` of the web, ready.
export const go = async (page, path) => {
	await page.goto(path.startsWith('http') ? path : url(path));
	await ready(page);
};

/// Until `check` passes on `page` read anew: what one account wrote reaches
/// another's screen through the index, and a screen drawn from a cached
/// answer is read again rather than waited on. `check` is handed an
/// `expect` that gives up soon.
export const anew = (page, check, timeout = 30_000) =>
	expect(async () => {
		await page.reload();
		await ready(page);
		await check(expect.configure({ timeout: 3_000 }));
	}).toPass({ timeout });

/// Until `check` passes on what `read` answers, read anew each time.
export const eventually = (read, check, timeout = 15_000) =>
	expect(async () => check(await read())).toPass({ timeout });

/// The sidebar.
export const nav = (page) => page.getByRole('navigation', { name: 'Main' });

/// Signs in as `name` from the sidebar's Sign in: the web's sign-in screen
/// (its handle the login hint), HUD's own page, which goes on to the
/// account's PDS, then the PDS's page to sign in and approve on, which
/// sends the browser back through HUD to the screen it started from.
export const signIn = async (page, name) => {
	const back = page.url();
	await nav(page).getByRole('link', { name: 'Sign in' }).click();
	const screen = page.getByRole('region', { name: 'Log in with your atmosphere account' });
	await screen.getByRole('combobox', { name: 'Your handle' }).fill(who[name].handle);
	await screen.getByRole('button', { name: 'Sign in', exact: true }).click();
	await page.waitForURL((u) => u.origin === world.base && u.pathname === '/oauth/authorize');
	await expect(page.getByRole('textbox', { name: 'Your handle' })).toHaveValue(who[name].handle);
	await page.getByRole('button', { name: 'Continue' }).click();
	const pds = new URL(world.pds).origin;
	await page.waitForURL((u) => u.origin === pds);
	await page.getByRole('textbox', { name: 'Password' }).fill(who[name].password);
	await page.getByRole('button', { name: 'Sign in' }).click();
	await page.getByRole('button', { name: /^(accept|authorize|allow)$/i }).click();
	await page.waitForURL(back);
	await ready(page);
	await expect(nav(page).getByRole('button', { name: 'Log out' })).toBeVisible();
};

/// A photo, as a camera would hand one over: a JPEG drawn by the page's own
/// canvas, `width` by `height`, for a file input to take.
export const photo = async (page, name, [width, height] = [1200, 800]) => {
	const data = await page.evaluate(
		([w, h]) => {
			const canvas = document.createElement('canvas');
			canvas.width = w;
			canvas.height = h;
			const g = canvas.getContext('2d');
			const sky = g.createLinearGradient(0, 0, 0, h);
			sky.addColorStop(0, '#f4b183');
			sky.addColorStop(1, '#2e5c8a');
			g.fillStyle = sky;
			g.fillRect(0, 0, w, h);
			g.fillStyle = '#1d2b36';
			g.fillRect(0, h * 0.7, w, h * 0.3);
			return canvas.toDataURL('image/jpeg', 0.85).split(',')[1];
		},
		[width, height]
	);
	return { name, mimeType: 'image/jpeg', buffer: Buffer.from(data, 'base64') };
};

/// Whether `image` is drawn: loaded, from wherever its source is.
export const drawn = (image) => image.evaluate((i) => i.complete && i.naturalWidth > 0);

/// What the servers logged of a call they failed: grain-serve's requests
/// answered with an error of its own (5xx, or a method it does not
/// implement), and HUD's tool calls that failed or whose view lost a join.
export const failures = () => {
	const lines = (name) =>
		readFileSync(join(logs, `${name}.log`), 'utf8')
			.split('\n')
			.filter((l) => l.startsWith('{'))
			.map((l) => JSON.parse(l));
	const serve = lines('grain-serve')
		.filter((l) => l.message === 'request' && l.level === 'ERROR')
		.map((l) => `grain-serve ${l['http.response.status_code']} ${l['url.path']}: ${l.error}`);
	const hud = lines('hud')
		.filter((l) => (l.message === 'mcp tool' && l.is_error) || l.message === 'a query join failed')
		.map((l) => `hud ${l.message} ${l['gen_ai.tool.name'] ?? l.method}: ${l.why ?? ''}`);
	return [...serve, ...hud];
};
