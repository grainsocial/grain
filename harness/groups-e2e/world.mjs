// What the groups flows stand on: the world harness/groups.mjs wrote, a
// page per person signed in as a browser signs in, groups of the run's
// own made and connected as the seed makes them, and the reads that wait
// for the host, Jetstream and grain-serve to catch up.

import { expect } from '@playwright/test';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import {
	connectGrain,
	host,
	makeGroup,
	makePool,
	postGallery,
	scene,
	setPicture
} from '../groups-seed.mjs';

const root = join(new URL('.', import.meta.url).pathname, '../..');
export const world = JSON.parse(
	readFileSync(process.env.GROUPS_WORLD ?? join(root, 'target/groups/world.json'), 'utf8')
);
const SHELL = world.shell;

/// How long a write takes to show: the host telling grain-serve, or the
/// Jetstream bringing a record.
export const SYNC = 60_000;

/// This worker's mark, so its groups are its own on a world run before.
const run = Date.now().toString(36);

/// A picture to post, as a person picks one, no two alike: one person's
/// flows run side by side, and their server keeps two uploads of the same
/// bytes as one blob, let go with the first gallery deleted that holds it.
const picture = () => ({
	name: 'lake.png',
	mimeType: 'image/png',
	buffer: scene('lake', Math.random())
});

/// A group made as `g` says (`makeGroup`), its handle and name the run's
/// own, so a world run on before holds none by them, and connected to
/// Grain by its admin unless `connect` is false.
export async function group(g) {
	const made = await makeGroup(world, {
		description: 'Made by the groups flows.',
		...g,
		name: `${g.name}-${run}`,
		displayName: `${g.displayName} ${run}`
	});
	if (g.connect !== false) await connectGrain(world, world.accounts[g.admin], made.did);
	return made;
}

/// `g`'s pool made by its admin, and Grain told by connecting it again,
/// as Make galleries members-only does.
export async function pooled(g) {
	await makePool(world, world.accounts[g.admin], g.did);
	await connectGrain(world, world.accounts[g.admin], g.did);
}

/// `g` given a picture by its admin at its host, as its console's Picture
/// card does.
export async function pictured(g) {
	await setPicture(world, world.accounts[g.admin], g.did, g.spaces.meta, ['#fde7d2', '#c0392b']);
}

/// The subjects reported to `g`'s admins, as its admin reads them at its
/// host: each `{subject, reportCount, …}`.
export async function reported(g) {
	const params = { group: g.did, sort: 'newest' };
	const { subjects } = await host(world, world.accounts[g.admin], 'org.atgrp.mod.querySubjects', {
		params
	});
	return subjects;
}

/// `who`'s request to join `g` waiting at its host, if any.
export async function joinRequest(who, g) {
	const params = { group: g.did };
	const { request } = await host(world, world.accounts[who], 'org.atgrp.internal.getJoinRequest', {
		params
	});
	return request;
}

/// A public gallery of `who`'s, posted before now, with a submission to
/// `group` where given, and `more` of its record (a place, its photos'
/// EXIF: `postGallery`): its URI and its page's path.
export async function posted(who, title, group, more = {}) {
	const gallery = { title, scenes: ['lake', 'firs'], ...more };
	const uri = await postGallery(world, world.accounts[who], gallery, { group });
	return { uri, path: `/profile/${who}.test/gallery/${uri.split('/').pop()}` };
}

export const profile = (g) => `/profile/${g.handle}`;

/// grain-serve's answer to `method` with `params`, asked by no one.
export async function xrpc(method, params) {
	const res = await fetch(`${world.grainServe}/xrpc/${method}?${new URLSearchParams(params)}`);
	return { status: res.status, body: await res.json() };
}

const pages = new Map();

/// A page as `who`, signed in once in this worker at the PDS's own page;
/// `out` is no one.
export async function as(browser, who) {
	if (pages.has(who)) return pages.get(who);
	const context = await browser.newContext({ ignoreHTTPSErrors: true });
	const page = await context.newPage();
	if (who !== 'out') {
		await page.goto(`${SHELL}/auth/signin?back=%2F`);
		await page.locator('input[name="handle"]').fill(`${who}.test`);
		await page.locator('form').getByRole('button', { name: 'Sign in' }).click();
		// HUD's own page, then the PDS's.
		await page.locator('input[name="handle"]').fill(`${who}.test`);
		await page.getByRole('button', { name: 'Continue' }).click();
		await page.locator('input[type="password"]').fill('password');
		await page.getByRole('button', { name: 'Sign in' }).click();
		await page.getByRole('button', { name: 'Authorize' }).click();
		await page.waitForURL(`${SHELL}/`);
	}
	pages.set(who, page);
	return page;
}

/// `path` opened afresh, the network quiet. Waited for to its document
/// alone, not its `load`, which one slow picture holds back: five flows
/// once waited out their four minutes on Home's `load` after navigating to
/// it. What a flow looks for next it waits for itself.
export async function open(page, path) {
	await page.goto('about:blank');
	await page.goto(SHELL + path, { waitUntil: 'domcontentloaded' });
	await page.waitForLoadState('networkidle', { timeout: 15_000 }).catch(() => {});
}

/// `path` opened again until `seen(page)` shows, as the servers catch up.
export async function until(page, path, seen, timeout = SYNC) {
	const end = Date.now() + timeout;
	for (;;) {
		await open(page, path);
		const shows = await seen(page)
			.filter({ visible: true })
			.first()
			.isVisible()
			.catch(() => false);
		if (shows) return;
		if (Date.now() > end) throw new Error(`never showed on ${path}`);
		await page.waitForTimeout(3_000);
	}
}

/// `path` opened again until `seen(page)` no longer shows, as an answer
/// HUD kept a few seconds runs out.
export async function gone(page, path, seen, timeout = SYNC) {
	const end = Date.now() + timeout;
	for (;;) {
		await open(page, path);
		// Drawn first, so an empty page is not taken for one without it.
		await page
			.locator('main')
			.first()
			.waitFor({ timeout: 15_000 })
			.catch(() => {});
		if ((await seen(page).count()) === 0) return;
		if (Date.now() > end) throw new Error(`still showed on ${path}`);
		await page.waitForTimeout(3_000);
	}
}

/// `button` pressed, and the call of `method` it makes answered: a page
/// opened again before that drops the call, which may not have been sent.
export async function press(page, button, method) {
	const answered = page.waitForResponse((r) => r.request().postData()?.includes(method));
	await button.click();
	await (await answered).finished();
}

/// A picture of `page` as it is, for a pull to show:
/// `target/groups-e2e/shots/<name>.png`, which the check keeps among its
/// outputs whether the flows pass or not.
export const shot = (page, name) =>
	page.screenshot({ path: join(root, 'target/groups-e2e/shots', `${name}.png`) });

/// The gallery cards a page shows.
export const galleries = (page) => page.locator('a[href*="/gallery/"]').filter({ visible: true });

/// The card of the gallery titled `title`: a link named so, as a grid of
/// pictures alone names each, its badge after (", Members" for a pool's),
/// which `badge` asks for.
export const card = (page, title, badge) => {
	const quoted = title.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
	const name = badge ? new RegExp(`^${quoted}, ${badge}$`) : new RegExp(`^${quoted}(, .*)?$`);
	return galleries(page).and(page.getByRole('link', { name }));
};

/// The ⋯ menu, opened.
export async function more(page) {
	await page
		.getByRole('button', { name: 'More', exact: true })
		.filter({ visible: true })
		.first()
		.click();
}

/// New gallery, from Create, open with a picture and `title`.
async function compose(page, title) {
	await open(page, '/');
	const dialog = page.getByRole('dialog');
	const opener = page
		.getByRole('button', { name: /^(Create|New gallery)$/ })
		.filter({ visible: true })
		.first();
	for (let i = 0; i < 3 && !(await dialog.isVisible().catch(() => false)); i++) {
		await opener.click();
		await dialog.waitFor({ timeout: 5_000 }).catch(() => {});
	}
	await dialog.locator('input[type="file"]').setInputFiles(picture());
	await dialog.getByPlaceholder('Add a title').fill(title);
	return dialog;
}

/// What New gallery's Post to offers `page`'s person, each a group's name
/// and, under it, who sees what is posted there; pictured while open, as
/// `name` (`shot`) where given.
export async function postTo(page, name) {
	const dialog = await compose(page, 'Not posted');
	await dialog.getByRole('combobox', { name: 'Post to' }).click();
	const names = await page.getByRole('option').allInnerTexts();
	if (name) await shot(page, name);
	await page.keyboard.press('Escape');
	await dialog.getByRole('button', { name: 'Cancel' }).click();
	return names.map((n) => n.trim());
}

/// A gallery titled `title` posted through New gallery to `to`, a
/// group's name, as Post to sends it.
export async function post(page, title, to) {
	const dialog = await compose(page, title);
	await dialog.getByRole('combobox', { name: 'Post to' }).click();
	await page.getByRole('option', { name: to }).click();
	await dialog.getByRole('button', { name: 'Post', exact: true }).click();
	await expect(dialog).toBeHidden({ timeout: 30_000 });
}
