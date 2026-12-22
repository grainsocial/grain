// Each state a group stands in, from grain.social's screens: who sees it
// (anyone, or its members alone), how it is joined, and where its
// galleries go (public beside a submission, its pool, members-only or open
// to anyone, or nowhere until it has one), with the move of a public
// gallery into a pool, and Home asking an admin for a group's picture. Each
// flow makes its own group (world.mjs) and titles its galleries as no
// other flow does, so they run on any world harness/groups.mjs brought up,
// side by side.

import { expect, test } from '@playwright/test';
import {
	as,
	card,
	galleries,
	gone,
	group,
	joinRequest,
	more,
	open,
	pictured,
	pooled,
	post,
	postTo,
	press,
	posted,
	profile,
	reported,
	shot,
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
	await expect(dialog.getByText(`It will be one of ${g.displayName}'s galleries`)).toBeVisible();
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

// A person's profile, for a pull to show: carol's, who is in groups, as
// herself and as another, at a desktop's width and a phone's, its ⋯ open
// there; and a group's at a phone's.
test("a person's profile: on a phone, their counts are beside their picture", async ({
	browser
}) => {
	for (const who of ['carol', 'alice']) {
		const page = await as(browser, who);
		const counts = (p) => p.getByRole('main').getByText(/^followers?$/i);
		await until(page, '/profile/carol.test', counts);
		await shot(page, `profile-${who}-desktop-light`);
		await page.setViewportSize({ width: 390, height: 844 });
		await page.emulateMedia({ colorScheme: 'dark' });
		await until(page, '/profile/carol.test', counts);
		await shot(page, `profile-${who}-phone-dark`);
		const face = page.getByRole('main').getByRole('img', { name: 'carol.test' });
		const picture = await face.filter({ visible: true }).first().boundingBox();
		const count = await counts(page).filter({ visible: true }).first().boundingBox();
		await more(page);
		await expect(
			page.getByText('Copy handle', { exact: true }).filter({ visible: true }).first()
		).toBeVisible();
		await shot(page, `profile-${who}-menu-phone-dark`);
		if (who === 'alice') {
			const riders = world.groups.find((g) => g.handle.startsWith('rainshadow-riders'));
			await until(page, profile(riders), (p) => p.getByRole('main').getByText(/^members$/i));
			await shot(page, 'profile-group-phone-dark');
		}
		// The page is the worker's, for its other flows too.
		await page.setViewportSize({ width: 1440, height: 900 });
		await page.emulateMedia({ colorScheme: null });
		expect(count.x).toBeGreaterThan(picture.x + picture.width);
		expect(count.y).toBeLessThan(picture.y + picture.height + 16);
	}
});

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
		await expect(
			page.getByText('Private', { exact: true }).filter({ visible: true }).first()
		).toBeVisible();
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

test('a pooled group made public shows anyone its whole pool, members-only again hides it, and a public gallery moves into its pool', async ({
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

	// Members-only: carol's gallery goes into the pool, which no one else
	// sees.
	await post(carol, 'Lakeside', g.displayName);
	await until(carol, profile(g), (p) => card(p, 'Lakeside', 'Members'));
	await until(out, profile(g), (p) => p.getByText('Private', { exact: true }));
	await expect(card(out, 'Lakeside')).toHaveCount(0);
	const offered = async (picture) =>
		(await postTo(carol, picture)).find((n) => n.includes(g.displayName));
	expect(await offered()).toMatch(/Private$/);

	// Made public: the whole pool, the gallery posted while it was
	// members-only with it, on its page to anyone, with no badge.
	await until(alice, profile(g), (p) => p.getByRole('button', { name: 'More', exact: true }));
	await more(alice);
	await alice.getByText('Make galleries public').filter({ visible: true }).first().click();
	await alice.getByRole('button', { name: 'Make public' }).click();
	await until(out, profile(g), (p) => card(p, 'Lakeside'));
	await expect(card(out, 'Lakeside', 'Members')).toHaveCount(0);
	expect(await offered('post-to-desktop-light')).toMatch(/Public$/);
	await carol.setViewportSize({ width: 390, height: 844 });
	await carol.emulateMedia({ colorScheme: 'dark' });
	expect(await offered('post-to-phone-dark')).toMatch(/Public$/);
	await carol.setViewportSize({ width: 1440, height: 900 });
	await carol.emulateMedia({ colorScheme: null });

	// Members-only again: its page shows anyone else none.
	await open(alice, profile(g));
	await more(alice);
	await alice.getByText('Make galleries private').filter({ visible: true }).first().click();
	await alice.getByRole('button', { name: 'Make private' }).click();
	await until(out, profile(g), (p) => p.getByText('Private', { exact: true }));
	await expect(card(out, 'Lakeside')).toHaveCount(0);

	// A public gallery carol submitted to it: she moves it into the pool,
	// there to members, its pictures held, and gone from her public page.
	const old = await posted('carol', 'Shoreline', g.did);
	await read(old.uri);
	await until(out, '/profile/carol.test', (p) => card(p, 'Shoreline'));
	await move(carol, 'carol', old.path, g, 'Shoreline');
	await until(carol, profile(g), (p) => card(p, 'Shoreline', 'Members'));
	await drawn(carol, 'Shoreline');
	await gone(out, '/profile/carol.test', (p) => card(p, 'Shoreline'));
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
	await until(out, profile(g), (p) => p.getByText('Private', { exact: true }));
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
		alice.getByText('Make galleries private').filter({ visible: true }).first()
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
	// Answered, it goes to the group's own host, not grain.social's.
	await dialog.getByRole('button', { name: 'Leave group', exact: true }).click();
	await expect(dialog).toBeHidden({ timeout: 30_000 });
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
	const deletes = dave.getByRole('dialog').getByRole('button', { name: 'Delete gallery' });
	await press(dave, deletes, 'social.grain.gallery.getDeletionPlan');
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
	const deletes = dialog.getByRole('button', { name: 'Delete my galleries here' });
	await press(dave, deletes, 'social.grain.group.getPoolDeletionPlan');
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
	const dismiss = dave
		.getByRole('listitem')
		.filter({ hasText: `Give ${first.displayName} a profile photo` })
		.last()
		.getByRole('button', { name: 'Dismiss' });
	await press(dave, dismiss, 'social.grain.actor.setPreference');
	await gone(dave, '/', asks(first));
	await until(dave, '/', asks(second));

	// Given a picture at its host, it is asked for no more.
	await pictured(second);
	await gone(dave, '/', asks(second));
	await expect(asks(first)(dave)).toHaveCount(0);
});

/// `label` among the ⋯ items of `path`, opened again until it is there (as
/// the servers catch up), then chosen.
async function choose(page, path, label) {
	const item = () => page.getByText(label, { exact: true }).filter({ visible: true }).first();
	const end = Date.now() + 60_000;
	await until(page, path, (p) => p.getByRole('button', { name: 'More', exact: true }));
	for (;;) {
		await more(page);
		const shown = await item()
			.waitFor({ timeout: 5_000 })
			.then(() => true)
			.catch(() => false);
		if (shown) return item().click();
		if (Date.now() > end) throw new Error(`no ${label} on ${path}`);
		await page.waitForTimeout(3_000);
		await open(page, path);
	}
}

/// Whether `page`'s ⋯ on the group's page offers Leave group, as to a member.
async function member(page, g) {
	await open(page, profile(g));
	await more(page);
	await expect(page.getByText('Leave group').filter({ visible: true }).first()).toBeVisible();
	await page.keyboard.press('Escape');
}

// The world's group host is did:web:opensocial.fyi, not grain.social's
// (did:web:groups.grain.social): each call below reaches it only as the
// views send it to the host grain-serve names beside the group.

test("a group's own host takes a join from its page, and a report to its admins from a gallery's", async ({
	browser
}) => {
	const g = await group({
		name: 'ridge',
		displayName: 'Ridge Runners',
		joinPolicy: 'open',
		admin: 'bob',
		members: { alice: ['member'] }
	});
	const shot = await posted('alice', 'Ridge at dawn', g.did);
	await expect
		.poll(async () => (await read(shot.uri)).inGroup?.host, { timeout: 60_000 })
		.toBe(`${world.hostDid}#atgrp`);

	// Dave joins from the group's page.
	const dave = await as(browser, 'dave');
	const join = (p) => p.getByRole('button', { name: 'Join', exact: true });
	await until(dave, profile(g), join);
	await press(dave, join(dave).filter({ visible: true }).first(), 'org.atgrp.requestJoin');
	await gone(dave, profile(g), join);
	await member(dave, g);

	// And reports Alice's gallery to its admins, who read it at the host.
	await choose(dave, shot.path, `Report to ${g.displayName}`);
	const dialog = dave.getByRole('dialog');
	await expect(dialog.getByText(`Report to ${g.displayName} admins`)).toBeVisible();
	await dialog.getByText('Spam', { exact: true }).click();
	await dialog.getByRole('button', { name: 'Report', exact: true }).click();
	await expect(dialog).toBeHidden({ timeout: 30_000 });
	await expect
		.poll(async () => (await reported(g)).map((s) => s.subject), { timeout: 30_000 })
		.toContain(shot.uri);
});

test("a group's own host lists an invite on its page, and takes its Accept", async ({
	browser
}) => {
	const g = await group({
		name: 'canyon',
		displayName: 'Canyon Callers',
		joinPolicy: 'invite',
		admin: 'carol',
		invites: { dave: 'Come call with us.' }
	});
	const dave = await as(browser, 'dave');
	const accept = (p) => p.getByRole('button', { name: 'Accept', exact: true });
	await until(dave, profile(g), accept);
	await expect(
		dave.getByText("You're invited to join").filter({ visible: true }).first()
	).toBeVisible();
	await press(dave, accept(dave).filter({ visible: true }).first(), 'org.atgrp.requestJoin');
	await gone(dave, profile(g), accept);
	await member(dave, g);
});

test("a group's own host takes a request to join from its page, and its cancelling", async ({
	browser
}) => {
	const g = await group({
		name: 'mesa',
		displayName: 'Mesa Walkers',
		joinPolicy: 'approval',
		admin: 'alice'
	});
	const dave = await as(browser, 'dave');
	const ask = (p) => p.getByRole('button', { name: 'Request to join', exact: true });
	await until(dave, profile(g), ask);
	await ask(dave).filter({ visible: true }).first().click();
	const form = dave.getByRole('dialog');
	await form.getByRole('button', { name: 'Send request', exact: true }).click();
	await expect(form).toBeHidden({ timeout: 30_000 });
	await expect.poll(() => joinRequest('dave', g), { timeout: 30_000 }).toBeTruthy();

	const requested = (p) => p.getByRole('button', { name: 'Requested', exact: true });
	await until(dave, profile(g), requested);
	await requested(dave).filter({ visible: true }).first().click();
	const asked = dave.getByRole('dialog');
	await expect(asked.getByText('Cancel your request to join?')).toBeVisible();
	await asked.getByRole('button', { name: 'Requested', exact: true }).click();
	await expect.poll(() => joinRequest('dave', g), { timeout: 30_000 }).toBeFalsy();
	await until(dave, profile(g), ask);
});
