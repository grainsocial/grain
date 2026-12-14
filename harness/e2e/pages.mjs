// What the flows share: the world they run over, and how a screen is
// opened, signed in to and written from, as a person does it.

import { test as base, expect } from '@playwright/test';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { BLUESKY_PROFILES, logs, root, signedIn } from './setup.mjs';

export const world = JSON.parse(process.env.E2E_WORLD);
export const who = Object.fromEntries(world.accounts.map((a) => [a.handle.split('.')[0], a]));
export const url = (path) => world.base + path;

/// What the browsers said that a screen did not show: errors, and requests
/// that failed, newest last.
export const said = [];

/// Playwright's `test`, each flow that failed showing what the browsers
/// said during it.
export const test = base.extend({
	said: [
		async ({}, use, info) => {
			await use(said);
			if (info.status !== info.expectedStatus && said.length)
				console.log(said.slice(-40).join('\n'));
			said.length = 0;
		},
		{ auto: true }
	]
});

/// Where `name`'s browser state is kept once signed in.
const kept = (name) => join(signedIn, `${name}.json`);

/// Keeps the browser state of `page`, signed in as `name`, for the flows
/// after to open `name`'s browsers with (`browse`).
export const keep = (page, name) => page.context().storageState({ path: kept(name) });

/// A browser of its own, its page ready to open: signed in to no one, or
/// as `name` was signed in before (`keep`), sharing that session, with
/// `options` (a phone's viewport, a dark scheme) besides. It reaches the
/// web, the image CDN, the PDS and the group host's page for starting a
/// group, and nothing else: anything off the world is refused, so no flow
/// reads or writes past it.
export const browse = async (browser, name, options = {}) => {
	const state = name ? { storageState: kept(name) } : {};
	const context = await browser.newContext({ ...state, ...options });
	const local = new Set(
		['127.0.0.1', 'localhost', world.base, world.cdn, world.groupHost, world.pictures].map((at) =>
			at.includes('//') ? new URL(at).hostname : at
		)
	);
	await context.route(
		(u) => !local.has(u.hostname),
		(route) => route.abort('blockedbyclient')
	);
	const page = await context.newPage();
	// What the browser said, for a flow that fails to show.
	page.on('console', (m) => m.type() === 'error' && said.push(`console: ${m.text()}`));
	page.on('pageerror', (e) => said.push(`page error: ${e.message}`));
	page.on('requestfailed', (r) => said.push(`failed: ${r.url()} ${r.failure()?.errorText}`));
	return page;
};

/// A picture of `page` as it is, for a pull to show: `target/e2e/shots/<name>.png`,
/// which the check keeps among its outputs whether the flows pass or not.
export const shot = (page, name) =>
	page.screenshot({ path: join(root, 'target/e2e/shots', `${name}.png`) });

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

/// The reports grain-serve's index holds, the oldest first: each its
/// subject, the account it is about, who made it, and for a message, the
/// messages it kept. Read-only, as serve holds the index's write lock.
export const reports = () => {
	const db = new DatabaseSync(world.index, { readOnly: true });
	try {
		const sql = 'SELECT subject_uri, subject_did, reported_by, messages FROM report ORDER BY id';
		return db
			.prepare(sql)
			.all()
			.map((r) => ({ ...r, messages: r.messages ? JSON.parse(r.messages) : null }));
	} finally {
		db.close();
	}
};

/// `name`'s content filters as grain-serve's index keeps them, `{}` for
/// none set. Read-only, as `reports` reads.
export const contentFilters = (name) => {
	const db = new DatabaseSync(world.index, { readOnly: true });
	try {
		const sql = "SELECT value FROM preference WHERE did = ? AND key = 'contentFilters'";
		const row = db.prepare(sql).get(who[name].did);
		return row ? JSON.parse(row.value) : {};
	} finally {
		db.close();
	}
};

/// The devices grain-serve's index holds to push to for `did`: each its
/// token and platform. Read-only, as `reports` reads.
export const pushTokens = (did) => {
	const db = new DatabaseSync(world.index, { readOnly: true });
	try {
		return db
			.prepare('SELECT token, platform FROM push_token WHERE did = ? ORDER BY token')
			.all(did);
	} finally {
		db.close();
	}
};

/// `did`'s private space as grain-serve read it from the member list its
/// PDS publishes (null where it reads none): whether that list is
/// published, whether it names Grain's moderation account writing, and the
/// people it names (Grain's own accounts left out), each its DID and
/// whether it reads and writes. Read-only, as `reports` reads.
export const privateSpace = (did) => {
	const db = new DatabaseSync(world.index, { readOnly: true });
	try {
		const space = db
			.prepare('SELECT published, moderated FROM private_space WHERE did = ?')
			.get(did);
		if (!space) return null;
		const sql = 'SELECT did, read, write FROM private_member WHERE account = ? ORDER BY did';
		const members = db
			.prepare(sql)
			.all(did)
			.map((m) => ({ did: m.did, read: m.read === 1, write: m.write === 1 }));
		return { published: space.published === 1, moderated: space.moderated === 1, members };
	} finally {
		db.close();
	}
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

/// `name`'s profile's name, as the profile screen draws it: on the screen
/// shown, as the shell keeps those it came from, hidden, beside it.
export const profileName = (page, name, shown) =>
	page
		.getByRole('main')
		.getByText(`${shown} @${who[name].handle}`)
		.filter({ visible: true })
		.first();

/// Signs in as `name` from the sidebar's Sign in: the web's sign-in screen
/// (its handle the login hint), HUD's own page, which goes on to the
/// account's PDS, then the PDS's page to sign in and approve on, which
/// sends the browser back through HUD to the screen it started from.
export const signIn = async (page, name) => {
	const back = page.url();
	await nav(page).getByRole('link', { name: 'Sign in' }).click();
	const screen = page.getByRole('region', { name: 'Sign in with your atmosphere account' });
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
	await expect(nav(page).getByRole('button', { name: 'Sign out' })).toBeVisible();
};

/// A browser of its own signed in as `name` (`signIn`), once their first
/// sign-in has seeded their Grain profile, from Bluesky where they have one.
export const signedInAs = async (browser, name) => {
	const page = await browse(browser);
	await go(page, '/');
	await signIn(page, name);
	await eventually(
		() => record(name, 'social.grain.actor.profile', 'self'),
		(r) => expect(r?.value).toMatchObject(BLUESKY_PROFILES[name] ?? {})
	);
	return page;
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
