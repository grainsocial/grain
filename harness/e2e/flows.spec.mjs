// What people do on grain.social once signed in, as alice and bob were
// (signing-in.spec.mjs) and carol, dave and erin are at the start of their
// flows: each write shown at once, kept in the writer's repo on their PDS,
// and shown again once the screen is read anew, through HUD from
// grain-serve's index, to the writer and to another account. Each describe
// or test runs beside the others, a describe's flows in order as each
// writes what the next reads, as accounts whose writes no other reads:
// alice's gallery, which bob favorites and comments on; bob following
// alice; erin's profile; carol's year; alice starting a group; dave
// signing out.

import { expect } from '@playwright/test';
import { BLUESKY_PROFILES } from './setup.mjs';
import {
	anew,
	browse,
	drawn,
	eventually,
	go,
	nav,
	photo,
	profileName,
	record,
	records,
	signedInAs,
	test,
	who,
	world
} from './pages.mjs';

/// A gallery's screen's own title.
const heading = (page, title) =>
	page.getByRole('main').getByRole('heading', { level: 1, name: title, exact: true });

test.describe("a gallery's life", () => {
	test.describe.configure({ mode: 'serial' });

	/// alice's browser and bob's.
	let alice;
	let bob;
	test.beforeAll(async ({ browser }) => {
		alice = await browse(browser, 'alice');
		bob = await browse(browser, 'bob');
	});
	test.afterAll(async () => {
		await alice.context().close();
		await bob.context().close();
	});

	const TITLE = 'Low tide at Ocean Beach';
	const RETITLED = 'Low tide at Ocean Beach, late October';
	const ALT = 'Rock pools under an orange sky';
	/// The gallery alice makes, by its record key.
	let rkey;
	const galleryPage = () => `/profile/alice.test/gallery/${rkey}`;
	const galleryLink = (page) =>
		page.getByRole('main').locator(`a[href$="/gallery/${rkey}"]`).first();

	test('creating a gallery with a photo', async () => {
		await go(alice, '/');
		await nav(alice).getByRole('button', { name: 'Create' }).click();
		const compose = alice.getByRole('dialog', { name: 'New gallery' });
		await compose.locator('input[type="file"]').setInputFiles(await photo(alice, 'tide.jpg'));
		await compose.getByRole('textbox', { name: 'Alt text for photo 1' }).fill(ALT);
		await compose.getByRole('textbox', { name: 'Title' }).fill(TITLE);
		await compose
			.getByRole('textbox', { name: 'Description' })
			.fill('The pools the sea leaves behind.');
		await compose.getByRole('button', { name: 'Post', exact: true }).click();
		// It opens on its page.
		await alice.waitForURL((u) => /^\/profile\/alice\.test\/gallery\/[^/]+$/.test(u.pathname));
		await expect(heading(alice, TITLE)).toBeVisible();
		// In her repo: the gallery, its photo with its blob, and the item joining them.
		const [gallery] = (await records('alice', 'social.grain.gallery')).filter(
			(r) => r.value.title === TITLE
		);
		expect(gallery?.value.description).toBe('The pools the sea leaves behind.');
		rkey = gallery.uri.split('/').pop();
		expect(new URL(alice.url()).pathname).toBe(galleryPage());
		const items = (await records('alice', 'social.grain.gallery.item')).filter(
			(r) => r.value.gallery === gallery.uri
		);
		expect(items).toHaveLength(1);
		const [shot] = (await records('alice', 'social.grain.photo')).filter(
			(r) => r.uri === items[0].value.item
		);
		expect(shot?.value.alt).toBe(ALT);
		expect(shot?.value.photo?.ref?.$link).toBeTruthy();
		// The photo itself, from the image CDN.
		const picture = alice.getByRole('main').getByRole('img', { name: ALT });
		await expect.poll(() => drawn(picture)).toBe(true);
		// On her profile, and in the feed.
		await go(alice, '/profile/alice.test');
		await anew(alice, (expect) => expect(galleryLink(alice)).toBeVisible());
		await go(alice, '/');
		await anew(alice, (expect) => expect(galleryLink(alice)).toBeVisible());
	});

	test("a gallery's page opens with its handle written with an @", async () => {
		await go(bob, `/profile/@alice.test/gallery/${rkey}`);
		await expect(heading(bob, TITLE)).toBeVisible();
	});

	test('favoriting a gallery', async () => {
		await go(bob, galleryPage());
		await bob.getByRole('main').getByRole('button', { name: 'Favorite, 0' }).click();
		const favorited = bob.getByRole('main').getByRole('button', { name: 'Favorite, 1' });
		await expect(favorited).toHaveAttribute('aria-pressed', 'true');
		const uri = `at://${who.alice.did}/social.grain.gallery/${rkey}`;
		await eventually(
			() => records('bob', 'social.grain.favorite'),
			(favs) => expect(favs.map((r) => r.value.subject)).toContain(uri)
		);
		await anew(bob, (expect) => expect(favorited).toHaveAttribute('aria-pressed', 'true'));
	});

	const SAID = 'The light on the left pool is something else.';

	test('commenting on a gallery', async () => {
		await go(bob, galleryPage());
		await bob.getByRole('main').getByRole('button', { name: 'Add a comment…' }).click();
		const box = bob.getByRole('dialog', { name: 'Comment' });
		await box.getByRole('textbox', { name: 'Add a comment…' }).fill(SAID);
		await box.getByRole('button', { name: 'Post', exact: true }).click();
		const comments = bob.getByRole('main').getByRole('list').filter({ hasText: SAID });
		await expect(comments).toBeVisible();
		await expect(bob.getByRole('main').getByRole('button', { name: 'Comment, 1' })).toBeVisible();
		const kept = await records('bob', 'social.grain.comment');
		expect(kept.map((r) => r.value.text)).toContain(SAID);
		await anew(bob, (expect) => expect(bob.getByRole('main').getByText(SAID)).toBeVisible());
		// And to alice.
		await go(alice, galleryPage());
		await anew(alice, (expect) => expect(alice.getByRole('main').getByText(SAID)).toBeVisible());
	});

	test("a gallery card's author opens their profile", async () => {
		await go(bob, '/');
		await anew(bob, (expect) => expect(galleryLink(bob)).toBeVisible());
		const card = bob
			.getByRole('main')
			.getByRole('listitem')
			.filter({ has: bob.locator(`a[href$="/gallery/${rkey}"]`) });
		await card.getByRole('link', { name: BLUESKY_PROFILES.alice.displayName }).click();
		await bob.waitForURL((u) => u.pathname === '/profile/alice.test');
		await expect(profileName(bob, 'alice', BLUESKY_PROFILES.alice.displayName)).toBeVisible();
	});

	// That bob followed her too: following, below.
	test('notifications show alice what bob did to her gallery', async () => {
		await go(alice, '/notifications');
		const from = (what) => alice.getByRole('main').getByRole('listitem').filter({ hasText: what });
		await anew(alice, async (expect) => {
			await expect(from('bob.test favorited your gallery')).toContainText(TITLE);
			await expect(from('bob.test commented on your gallery')).toContainText(SAID);
		});
	});

	test('editing a gallery', async () => {
		await go(alice, galleryPage());
		await alice.getByRole('main').getByRole('button', { name: 'More' }).first().click();
		await alice.getByRole('button', { name: 'Edit gallery' }).click();
		const editor = alice.getByRole('dialog', { name: 'Edit gallery' });
		const title = editor.getByRole('textbox', { name: 'Title' });
		await expect(title).toHaveValue(TITLE);
		await title.fill(RETITLED);
		await editor.getByRole('button', { name: 'Save', exact: true }).click();
		await expect(heading(alice, RETITLED)).toBeVisible();
		// In her repo, then on her page and bob's, read anew from the index.
		await eventually(
			() => record('alice', 'social.grain.gallery', rkey),
			(kept) => expect(kept?.value.title).toBe(RETITLED)
		);
		await anew(alice, (expect) => expect(heading(alice, RETITLED)).toBeVisible());
		await go(bob, galleryPage());
		await anew(bob, (expect) => expect(heading(bob, RETITLED)).toBeVisible());
	});

	test('deleting a gallery', async () => {
		await go(alice, galleryPage());
		await alice.getByRole('main').getByRole('button', { name: 'More' }).first().click();
		await alice.getByRole('button', { name: 'Delete gallery' }).click();
		const confirm = alice.getByRole('dialog', {
			name: 'Delete this gallery? This cannot be undone.'
		});
		await confirm.getByRole('button', { name: 'Delete gallery' }).click();
		await alice.waitForURL((u) => u.pathname === '/');
		// Gone from her repo with its item and its photo, which no other gallery holds.
		await eventually(
			() => record('alice', 'social.grain.gallery', rkey),
			(kept) => expect(kept).toBeNull()
		);
		const items = await records('alice', 'social.grain.gallery.item');
		expect(items.filter((r) => r.value.gallery.endsWith(`/${rkey}`))).toEqual([]);
		expect(await records('alice', 'social.grain.photo')).toEqual([]);
		await go(alice, '/profile/alice.test');
		await anew(alice, (expect) => expect(galleryLink(alice)).toHaveCount(0));
		await go(bob, '/');
		await anew(bob, (expect) => expect(galleryLink(bob)).toHaveCount(0));
	});
});

test.describe('following', () => {
	test.describe.configure({ mode: 'serial' });

	let alice;
	let bob;
	test.beforeAll(async ({ browser }) => {
		alice = await browse(browser, 'alice');
		bob = await browse(browser, 'bob');
	});
	test.afterAll(async () => {
		await alice.context().close();
		await bob.context().close();
	});

	test('following', async () => {
		await go(bob, '/profile/alice.test');
		await bob.getByRole('main').getByRole('button', { name: 'Follow', exact: true }).click();
		const following = bob.getByRole('main').getByRole('button', { name: 'Following', exact: true });
		await expect(following).toHaveAttribute('aria-pressed', 'true');
		await eventually(
			() => records('bob', 'social.grain.graph.follow'),
			(follows) => expect(follows.map((r) => r.value.subject)).toContain(who.alice.did)
		);
		await anew(bob, (expect) => expect(following).toBeVisible());
	});

	test('notifications show alice that bob followed her', async () => {
		await go(alice, '/notifications');
		const from = (what) => alice.getByRole('main').getByRole('listitem').filter({ hasText: what });
		await anew(alice, (expect) => expect(from('bob.test followed you')).toBeVisible());
	});
});

test('editing a profile', async ({ browser }) => {
	const erin = await signedInAs(browser, 'erin');
	const bob = await browse(browser, 'bob');
	await go(erin, '/profile/erin.test');
	await erin.getByRole('main').getByRole('button', { name: 'Edit profile' }).click();
	const editor = erin.getByRole('dialog', { name: 'Edit profile' });
	const name = editor.getByRole('textbox', { name: 'Display name' });
	await expect(name).toHaveValue(BLUESKY_PROFILES.erin.displayName);
	await name.fill('Erin of the Salt Flats');
	await editor.getByRole('textbox', { name: 'Bio' }).fill('Low tides and long exposures.');
	await editor.getByRole('button', { name: 'Save', exact: true }).click();
	await expect(profileName(erin, 'erin', 'Erin of the Salt Flats')).toBeVisible();
	await eventually(
		() => record('erin', 'social.grain.actor.profile', 'self'),
		(kept) =>
			expect(kept?.value).toMatchObject({
				displayName: 'Erin of the Salt Flats',
				description: 'Low tides and long exposures.'
			})
	);
	await go(bob, '/profile/erin.test');
	await anew(bob, (expect) =>
		expect(profileName(bob, 'erin', 'Erin of the Salt Flats')).toBeVisible()
	);
	await erin.context().close();
	await bob.context().close();
});

// Her year, once it has its five photos, opens as slides anyone may see,
// each with Share (the send icon). Its ⋯ offers her Post to Bluesky and
// Add to your story, each one tap that HUD uploads the slides for; bob,
// seeing it, has Share and no ⋯. Posting is HUD's to test (its own e2e
// uploads such a picture): here the slides are grain.social's own, which
// this world does not serve, so it draws them as unavailable and nothing
// is posted. carol has posted nothing else, so her year is these five.
test("a year's slides are anyone's, posted and added to a story by her alone", async ({
	browser
}) => {
	const carol = await signedInAs(browser, 'carol');
	const bob = await browse(browser, 'bob');
	const year = new Date().getUTCFullYear();
	await go(carol, '/');
	await nav(carol).getByRole('button', { name: 'Create' }).click();
	const compose = carol.getByRole('dialog', { name: 'New gallery' });
	const shots = [];
	for (const n of [1, 2, 3, 4, 5]) shots.push(await photo(carol, `year-${n}.jpg`));
	await compose.locator('input[type="file"]').setInputFiles(shots);
	for (const n of [1, 2, 3, 4, 5])
		await compose.getByRole('textbox', { name: `Alt text for photo ${n}` }).fill(`Shore ${n}`);
	await compose.getByRole('textbox', { name: 'Title' }).fill('A year of tides');
	await compose.getByRole('button', { name: 'Post', exact: true }).click();
	await carol.waitForURL((u) => /^\/profile\/carol\.test\/gallery\/[^/]+$/.test(u.pathname));

	// The slides, in their pager over the profile, its cover first: one
	// pager. Two drawn at once, as her own year opened by its URL sometimes
	// is, fail it here as more than one cover: HUD's
	// at://did:plc:bcgltzqazw5tb6k2g3ttenbj/dev.knotless.issue/3n3tictrkmyuc.
	const cover = `year on Grain, ${year} so far: 5 photos in 1 gallery.`;
	const open = async (page) => {
		await go(page, `/profile/carol.test/wrapped/${year}`);
		const pager = page.getByRole('dialog', { name: 'Stories' });
		await anew(page, (expect) =>
			expect(pager.getByRole('img', { name: new RegExp(cover) })).toBeVisible()
		);
		await expect(pager.getByRole('button', { name: 'Share' })).toBeVisible();
		return pager;
	};
	const hers = await open(carol);
	await hers.getByRole('button', { name: 'More' }).click();
	for (const row of ['Post to Bluesky', 'Add slide to story'])
		await expect(carol.getByRole('button', { name: row })).toBeVisible();
	await carol.keyboard.press('Escape');
	const his = await open(bob);
	await expect(his.getByRole('button', { name: 'More' })).toHaveCount(0);
	expect(await records('carol', 'app.bsky.feed.post')).toEqual([]);
	expect(await records('carol', 'social.grain.story')).toEqual([]);
	await carol.context().close();
	await bob.context().close();
});

// Starting a group: the Groups page asks grain-serve whether it vouches for
// alice, and for her admission as it is drawn, and its Start a group links
// to the group host's page for starting one with it, a service token from
// grain.social for the host's redeemAdmission. The host's page opens in a
// tab of its own, as the web opens every page off the app.
test('starting a group sends alice to the group host, vouched for', async ({ browser }) => {
	const alice = await browse(browser, 'alice');
	await go(alice, '/groups');
	const main = alice.getByRole('main');
	const start = main.getByRole('link', { name: 'Start a group', exact: true }).first();
	await expect(start).toBeVisible();
	const [opened] = await Promise.all([alice.context().waitForEvent('page'), start.click()]);
	const host = new URL(world.groupHost).origin;
	await opened.waitForURL((u) => u.origin === host && u.pathname === '/new', { timeout: 15_000 });
	const admit = new URL(opened.url()).searchParams.get('admit');
	const [, payload] = admit.split('.');
	expect(JSON.parse(Buffer.from(payload, 'base64url').toString())).toMatchObject({
		iss: 'did:web:grain.social',
		aud: 'did:web:groups.grain.social',
		sub: who.alice.did,
		lxm: 'org.atgrp.internal.redeemAdmission'
	});
	await expect(opened.getByRole('heading', { name: 'Start a group' })).toBeVisible();
	await opened.close();
	await alice.context().close();
});

// Signing out revokes the session at HUD: the cookie the browser held,
// were it kept, signs in no one. dave's alone, as it ends the session
// every browser of his shares.
test('signing out', async ({ browser }) => {
	const dave = await signedInAs(browser, 'dave');
	await go(dave, '/');
	const [held] = (await dave.context().cookies()).filter((c) => c.name === '__Host-grain-session');
	expect(held).toBeTruthy();
	await nav(dave).getByRole('button', { name: 'Log out' }).click();
	await expect(nav(dave).getByRole('link', { name: 'Sign in' })).toBeVisible();
	const cookies = await dave.context().cookies();
	expect(cookies.filter((c) => c.name === '__Host-grain-session')).toEqual([]);
	await dave.context().addCookies([held]);
	await go(dave, '/notifications');
	await expect(dave.getByRole('main').getByText('Sign in to see this.')).toBeVisible();
	await dave.context().close();
});
