// Each state a group stands in, from grain.social's screens: who sees it
// (anyone, or its members alone), how it is joined, and where its
// galleries go (public beside a submission, its members-only pool, or
// nowhere until it has one), with the move of a public gallery into a
// pool, and Home asking an admin for a group's picture. Each flow makes
// its own group (world.mjs) and titles its galleries as no other flow
// does, so they run on any world harness/groups.mjs brought up, side by
// side.

import { expect, test } from '@playwright/test';
import {
	as,
	card,
	galleries,
	gone,
	group,
	leave,
	more,
	open,
	pictured,
	pooled,
	post,
	postTo,
	posted,
	profile,
	until,
	world,
	xrpc
} from './world.mjs';

/// The path of the gallery titled `title` among those `page` shows.
async function pathOf(page, title) {
	const href = await card(page, title).first().getAttribute('href');
	return new URL(href, 'https://x').pathname;
}

/// The at-uri of `who`'s gallery whose page is `path`.
const uriOf = (who, path) =>
	`at://${world.accounts[who].did}/social.grain.gallery/${path.split('/').pop()}`;

/// The gallery `uri` as anyone reads it, once the index has it.
async function read(uri) {
	let got;
	await expect
		.poll(
			async () => (got = await xrpc('social.grain.gallery.getGallery', { gallery: uri })).status,
			{
				timeout: 60_000
			}
		)
		.toBe(200);
	return got.body.gallery;
}

/// `who` moves the gallery at `path` into `g` from its ⋯: the page leaves,
/// and the public gallery is gone.
async function move(page, who, path, g, title) {
	await until(page, path, (p) => p.getByRole('button', { name: 'More', exact: true }));
	await more(page);
	await page.getByText(`Move into ${g.displayName}`).filter({ visible: true }).first().click();
	const dialog = page.getByRole('dialog');
	await expect(dialog.getByText(`Only members of ${g.displayName} will see it`)).toBeVisible();
	await expect(dialog.getByRole('textbox').first()).toHaveValue(title);
	await dialog.getByRole('button', { name: 'Move', exact: true }).click();
	await expect(dialog).toBeHidden({ timeout: 30_000 });
	await expect.poll(() => new URL(page.url()).pathname).not.toBe(path);
	await expect
		.poll(
			async () =>
				(await xrpc('social.grain.gallery.getGallery', { gallery: uriOf(who, path) })).status,
			{
				timeout: 60_000
			}
		)
		.toBe(400);
}

/// The first picture of the card titled `title` drawn: its blob read back.
async function drawn(page, title) {
	const img = card(page, title).first().locator('img').first();
	await expect
		.poll(() => img.evaluate((i) => i.complete && i.naturalWidth > 0), { timeout: 30_000 })
		.toBe(true);
}

test("an open group, public: a member's gallery is public, on its page, and its card names it", async ({
	browser
}) => {
	const g = await group({
		name: 'open',
		displayName: 'Open Washes',
		joinPolicy: 'open',
		admin: 'bob',
		members: { alice: ['member'] }
	});
	const alice = await as(browser, 'alice');
	await post(alice, 'Washes at noon', g.displayName);

	const out = await as(browser, 'out');
	await until(out, profile(g), (p) => card(p, 'Washes at noon'));
	const path = await pathOf(out, 'Washes at noon');
	const gallery = await read(uriOf('alice', path));
	expect(gallery.inGroup?.did).toBe(g.did);
	expect(gallery.space).toBeUndefined();
});

test("an invite-only group with its pool: a member's gallery goes into the pool, which no one else sees", async ({
	browser
}) => {
	const g = await group({
		name: 'night',
		displayName: 'Night Shift',
		joinPolicy: 'invite',
		pool: true,
		admin: 'carol',
		members: { bob: ['member'] }
	});
	const bob = await as(browser, 'bob');
	await post(bob, 'Lights on', g.displayName);
	await until(bob, profile(g), (p) => card(p, 'Lights on', 'Members'));
	await drawn(bob, 'Lights on');

	for (const who of ['out', 'dave']) {
		const page = await as(browser, who);
		await open(page, profile(g));
		await expect(page.getByText('Members only').filter({ visible: true }).first()).toBeVisible();
		await expect(galleries(page)).toHaveCount(0);
	}
});

test('a group not connected: its profile alone, and Post to offers it to no one', async ({
	browser
}) => {
	const g = await group({
		name: 'unread',
		displayName: 'Unread Grinders',
		joinPolicy: 'approval',
		pool: true,
		admin: 'alice',
		members: { bob: ['member'] },
		connect: false
	});
	const out = await as(browser, 'out');
	// grain-serve reads a group nobody connected as its declaration arrives.
	await until(out, profile(g), (p) => p.getByText(g.displayName), 30_000);
	await expect(galleries(out)).toHaveCount(0);

	const bob = await as(browser, 'bob');
	expect((await postTo(bob)).some((n) => n.includes(g.displayName))).toBe(false);
});

test('a pooled group made public and members-only again, and a public gallery moved into its pool', async ({
	browser
}) => {
	const g = await group({
		name: 'lakes',
		displayName: 'Lake Loopers',
		joinPolicy: 'approval',
		pool: true,
		admin: 'alice',
		members: { carol: ['member'] }
	});
	const [alice, carol, out] = [
		await as(browser, 'alice'),
		await as(browser, 'carol'),
		await as(browser, 'out')
	];

	// Made public: a gallery posted to it is public, on its page to anyone.
	await until(alice, profile(g), (p) => p.getByRole('button', { name: 'More', exact: true }));
	await more(alice);
	await alice.getByText('Make galleries public').filter({ visible: true }).first().click();
	await alice.getByRole('button', { name: 'Make public' }).click();
	// Once carol's screens say so, Post to sends hers public.
	await until(carol, profile(g), (p) => p.getByText('Public galleries'));
	await post(carol, 'Lakeside', g.displayName);
	await until(out, profile(g), (p) => card(p, 'Lakeside'));

	// Members-only again: its page shows anyone else none, the gallery
	// staying on carol's page.
	await open(alice, profile(g));
	await more(alice);
	await alice.getByText('Make galleries members-only').filter({ visible: true }).first().click();
	await alice.getByRole('button', { name: 'Make members-only' }).click();
	await until(out, profile(g), (p) => p.getByText('Members only'));
	await expect(card(out, 'Lakeside')).toHaveCount(0);
	await until(out, '/profile/carol.test', (p) => card(p, 'Lakeside'));

	// Carol moves it into the pool: there to members, its pictures held,
	// and gone from her public page.
	const path = await pathOf(out, 'Lakeside');
	await move(carol, 'carol', path, g, 'Lakeside');
	await until(carol, profile(g), (p) => card(p, 'Lakeside', 'Members'));
	await drawn(carol, 'Lakeside');
	await gone(out, '/profile/carol.test', (p) => card(p, 'Lakeside'));
});

test("a secret group with no pool: its face and its galleries' group to members alone, and nothing posted to it", async ({
	browser
}) => {
	const g = await group({
		name: 'quiet',
		displayName: 'Quiet Friends',
		joinPolicy: 'approval',
		secret: true,
		admin: 'alice',
		members: { bob: ['member'] }
	});
	// A public gallery bob submitted to it before (as Post to sent one).
	const old = await posted('bob', 'Trip to LA', g.did);

	const out = await as(browser, 'out');
	await until(out, profile(g), (p) => p.getByText('Members only'));
	await expect(out.getByText(g.displayName)).toHaveCount(0);
	const gallery = await read(old.uri);
	expect(gallery.inGroup).toBeUndefined();

	const bob = await as(browser, 'bob');
	await until(bob, profile(g), (p) => p.getByText(g.displayName));
	await expect(bob.getByText('Add a gallery')).toHaveCount(0);
	expect((await postTo(bob)).some((n) => n.includes(g.displayName))).toBe(false);
	// No pool to move it into yet.
	await open(bob, old.path);
	await more(bob);
	await expect(bob.getByText(`Move into ${g.displayName}`)).toHaveCount(0);

	// Its admin is offered the way out.
	const alice = await as(browser, 'alice');
	await open(alice, profile(g));
	await more(alice);
	await expect(
		alice.getByText('Make galleries members-only').filter({ visible: true }).first()
	).toBeVisible();
});

test('a secret group with its pool: posts go into it, it is never made public, and a public gallery moves in', async ({
	browser
}) => {
	const g = await group({
		name: 'hush',
		displayName: 'Hush Riders',
		joinPolicy: 'invite',
		secret: true,
		admin: 'alice',
		members: { bob: ['member'] }
	});
	const old = await posted('bob', 'Before the pool', g.did, {
		location: { value: '8a48db80235ffff', name: 'Abiquiu, New Mexico, United States' },
		address: { country: 'US', region: 'New Mexico', locality: 'Abiquiu' },
		exif: { make: 'Ricoh', model: 'GR III', iSO: 400_000_000, fNumber: 2_800_000 }
	});
	await read(old.uri);
	await pooled(g);

	const bob = await as(browser, 'bob');
	await post(bob, 'Into the pool', g.displayName);
	await until(bob, profile(g), (p) => card(p, 'Into the pool', 'Members'));
	await drawn(bob, 'Into the pool');

	const alice = await as(browser, 'alice');
	await open(alice, profile(g));
	await more(alice);
	await expect(alice.getByText('Make galleries public')).toHaveCount(0);

	// Moved, it keeps its place and its photos' camera, as members see it.
	await move(bob, 'bob', old.path, g, 'Before the pool');
	await until(bob, profile(g), (p) => card(p, 'Before the pool', 'Members'));
	await drawn(bob, 'Before the pool');
	await card(bob, 'Before the pool').first().click();
	await expect(
		bob
			.getByText(/Abiquiu/)
			.filter({ visible: true })
			.first()
	).toBeVisible({ timeout: 15_000 });
	await expect(
		bob
			.getByText(/GR III/)
			.filter({ visible: true })
			.first()
	).toBeVisible();
	await expect(
		bob
			.getByText(/ISO 400/)
			.filter({ visible: true })
			.first()
	).toBeVisible();
	const out = await as(browser, 'out');
	await open(out, profile(g));
	await expect(galleries(out)).toHaveCount(0);
});

test("a member's galleries in a pool are on their own profile for them alone, and stay there when they leave", async ({
	browser
}) => {
	const g = await group({
		name: 'owls',
		displayName: 'Night Owls',
		joinPolicy: 'approval',
		pool: true,
		admin: 'carol',
		members: { dave: ['member'] }
	});
	const dave = await as(browser, 'dave');
	await post(dave, 'Owl at dusk', g.displayName);
	const mine = '/profile/dave.test';
	await until(dave, mine, (p) => card(p, 'Owl at dusk', g.displayName));
	await drawn(dave, 'Owl at dusk');
	const out = await as(browser, 'out');
	await open(out, mine);
	await expect(card(out, 'Owl at dusk')).toHaveCount(0);

	// Dave asks to leave, told his galleries stay his, and leaves: gone
	// from the group's page, still on his profile, its page saying whose
	// eyes alone see it.
	await open(dave, profile(g));
	await more(dave);
	await dave.getByText('Leave group').filter({ visible: true }).first().click();
	const dialog = dave.getByRole('dialog');
	await expect(
		dialog.getByText('Those only its members can see will be seen only by you.')
	).toBeVisible();
	await dave.keyboard.press('Escape');
	await leave('dave', g);
	const carol = await as(browser, 'carol');
	await gone(carol, profile(g), (p) => card(p, 'Owl at dusk'));
	await until(dave, mine, (p) => card(p, 'Owl at dusk', `You left ${g.displayName}`));
	await drawn(dave, 'Owl at dusk');
	await card(dave, 'Owl at dusk').first().click();
	await expect(
		dave
			.getByText(`You left ${g.displayName}. Only you can see this gallery.`)
			.filter({ visible: true })
	).toBeVisible();

	// He deletes it from its page: gone from his profile.
	await more(dave);
	await dave.getByText('Delete gallery').filter({ visible: true }).first().click();
	await dave.getByRole('dialog').getByRole('button', { name: 'Delete gallery' }).click();
	await gone(dave, mine, (p) => card(p, 'Owl at dusk'));
});

test("a member deletes all their galleries in a group's pool from its menu, and others' stay", async ({
	browser
}) => {
	const g = await group({
		name: 'larks',
		displayName: 'Larks',
		joinPolicy: 'approval',
		pool: true,
		admin: 'carol',
		members: { dave: ['member'] }
	});
	const [dave, carol] = [await as(browser, 'dave'), await as(browser, 'carol')];
	await post(dave, 'Larks at dawn', g.displayName);
	await post(dave, 'Larks at noon', g.displayName);
	await post(carol, "Carol's lark", g.displayName);
	await until(dave, profile(g), (p) => card(p, 'Larks at noon'));
	await until(dave, profile(g), (p) => card(p, "Carol's lark"));

	// Asked once, both go, from the group and from his profile; Carol's
	// stays, and the row is gone with them.
	await open(dave, profile(g));
	await more(dave);
	await dave.getByText('Delete my galleries here').filter({ visible: true }).first().click();
	const dialog = dave.getByRole('dialog');
	await expect(dialog.getByText(`Delete your galleries in ${g.displayName}?`)).toBeVisible();
	await dialog.getByRole('button', { name: 'Delete my galleries here' }).click();
	for (const title of ['Larks at dawn', 'Larks at noon']) {
		await gone(dave, profile(g), (p) => card(p, title));
		await gone(dave, '/profile/dave.test', (p) => card(p, title));
	}
	await until(carol, profile(g), (p) => card(p, "Carol's lark"));
	await open(dave, profile(g));
	await more(dave);
	await expect(dave.getByText('Delete my galleries here').filter({ visible: true })).toHaveCount(0);
});

test("Home asks an admin for each group's picture until they dismiss it or give one, and not a moderator", async ({
	browser
}) => {
	// Dave runs two groups with no picture, the first by name moderated by Alice.
	const first = await group({
		name: 'anchors',
		displayName: 'Anchors',
		joinPolicy: 'open',
		admin: 'dave',
		members: { alice: ['member', 'moderator'] }
	});
	const second = await group({
		name: 'bridges',
		displayName: 'Bridges',
		joinPolicy: 'open',
		admin: 'dave'
	});
	const asks = (g) => (p) => p.getByText(`Give ${g.displayName} a profile photo`);
	const dave = await as(browser, 'dave');

	// One card at a time, the first group's, its link the group's page at
	// its host, where its console sets the picture.
	await until(dave, '/', asks(first));
	await expect(asks(second)(dave)).toHaveCount(0);
	const handle = first.handle.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
	await expect(
		dave.getByRole('link', { name: 'Add a profile photo ›' }).filter({ visible: true }).first()
	).toHaveAttribute('href', new RegExp(`^https://${handle}/?$`));

	// Alice, who moderates it but cannot give it a picture, is not asked:
	// her Home drawn, its story tray from the same view as the card.
	const alice = await as(browser, 'alice');
	await until(alice, '/', (p) => p.getByText('Your story'));
	await expect(asks(first)(alice)).toHaveCount(0);

	// Dismissed, it stays gone, and the next group's card takes its place.
	await dave
		.getByRole('listitem')
		.filter({ hasText: `Give ${first.displayName} a profile photo` })
		.last()
		.getByRole('button', { name: 'Dismiss' })
		.click();
	await gone(dave, '/', asks(first));
	await until(dave, '/', asks(second));

	// Given a picture at its host, it is asked for no more.
	await pictured(second);
	await gone(dave, '/', asks(second));
	await expect(asks(first)(dave)).toHaveCount(0);
});
