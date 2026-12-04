// What people do on grain.social, in order, as alice and bob: each write
// shown at once, kept in the writer's repo on their PDS, and shown again
// once the screen is read anew, through HUD from grain-serve's index, to
// the writer and to the other account.

import { expect, test } from '@playwright/test';
import { BLUESKY_PROFILE } from './setup.mjs';
import {
	anew,
	browse,
	drawn,
	eventually,
	failures,
	go,
	nav,
	photo,
	record,
	records,
	said,
	signIn,
	who,
	world
} from './pages.mjs';

test.describe.configure({ mode: 'serial' });

/// alice's browser and bob's.
let alice;
let bob;

test.beforeAll(async ({ browser }) => {
	alice = await browse(browser);
	bob = await browse(browser);
});

test.afterAll(async () => {
	await alice.context().close();
	await bob.context().close();
});

/// What the browsers said, shown for a flow that failed.
test.afterEach(() => {
	const info = test.info();
	if (info.status !== info.expectedStatus && said.length) console.log(said.slice(-40).join('\n'));
	said.length = 0;
});

const TITLE = 'Low tide at Ocean Beach';
const RETITLED = 'Low tide at Ocean Beach, late October';
const ALT = 'Rock pools under an orange sky';
/// The gallery alice makes, by its record key.
let rkey;
const galleryPage = () => `/profile/alice.test/gallery/${rkey}`;
/// The gallery's screen's own title.
const heading = (page, title) =>
	page.getByRole('main').getByRole('heading', { level: 1, name: title, exact: true });
const galleryLink = (page) => page.getByRole('main').locator(`a[href$="/gallery/${rkey}"]`).first();
/// The profile's name, as the profile screen draws it: on the screen
/// shown, as the shell keeps those it came from, hidden, beside it.
const profileName = (page, name) =>
	page.getByRole('main').getByText(`${name} @alice.test`).filter({ visible: true }).first();

test('signing in through the PDS seeds a profile from Bluesky', async () => {
	await go(alice, '/');
	await signIn(alice, 'alice');
	// In the background, on the first screen after signing in (the app
	// file's setup): from her Bluesky profile.
	await eventually(
		() => record('alice', 'social.grain.actor.profile', 'self'),
		(r) => expect(r?.value).toMatchObject(BLUESKY_PROFILE)
	);
	await nav(alice).getByRole('link', { name: 'Profile' }).click();
	await alice.waitForURL((u) => u.pathname === '/profile/alice.test');
	await anew(alice, (expect) =>
		expect(profileName(alice, BLUESKY_PROFILE.displayName)).toBeVisible()
	);
});

test('signing in with no Bluesky profile seeds a bare one', async () => {
	await go(bob, '/');
	await signIn(bob, 'bob');
	await eventually(
		() => record('bob', 'social.grain.actor.profile', 'self'),
		(r) => {
			expect(r?.value?.createdAt).toBeTruthy();
			expect(r?.value?.displayName).toBeUndefined();
		}
	);
	await expect(nav(bob).getByRole('link', { name: 'Profile' })).toHaveAttribute(
		'href',
		'/profile/bob.test'
	);
});

// The two feeds are the signed-in account's: signed out, the screens say
// to sign in, and offer it, coming back to the feed.
test('signed out, the following and for-you feeds ask to sign in', async ({ browser }) => {
	const anyone = await browse(browser);
	for (const feed of ['following', 'for-you']) {
		await go(anyone, `/feeds/${feed}`);
		const main = anyone.getByRole('main');
		await expect(main.getByText('Sign in to see this.')).toBeVisible();
		await expect(main.getByRole('link', { name: 'Sign in' })).toHaveAttribute(
			'href',
			`/auth/signin?back=%2Ffeeds%2F${feed}`
		);
	}
	await anyone.context().close();
});

test('the home feed and the story tray load', async () => {
	await go(alice, '/');
	const main = alice.getByRole('main');
	await expect(main.getByText('Your story')).toBeVisible();
	await expect(main.getByText('No galleries')).toBeVisible();
	await expect(main.getByRole('link', { name: 'Recent' })).toBeVisible();
});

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
	await card.getByRole('link', { name: BLUESKY_PROFILE.displayName }).click();
	await bob.waitForURL((u) => u.pathname === '/profile/alice.test');
	await expect(profileName(bob, BLUESKY_PROFILE.displayName)).toBeVisible();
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

test('notifications show alice what bob did', async () => {
	await go(alice, '/notifications');
	const from = (what) => alice.getByRole('main').getByRole('listitem').filter({ hasText: what });
	await anew(alice, async (expect) => {
		await expect(from('bob.test followed you')).toBeVisible();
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

test('editing a profile', async () => {
	await go(alice, '/profile/alice.test');
	await alice.getByRole('main').getByRole('button', { name: 'Edit profile' }).click();
	const editor = alice.getByRole('dialog', { name: 'Edit profile' });
	const name = editor.getByRole('textbox', { name: 'Display name' });
	await expect(name).toHaveValue(BLUESKY_PROFILE.displayName);
	await name.fill('Alice in Tidepools');
	await editor.getByRole('textbox', { name: 'Bio' }).fill('Low tides and long exposures.');
	await editor.getByRole('button', { name: 'Save', exact: true }).click();
	await expect(profileName(alice, 'Alice in Tidepools')).toBeVisible();
	await eventually(
		() => record('alice', 'social.grain.actor.profile', 'self'),
		(kept) =>
			expect(kept?.value).toMatchObject({
				displayName: 'Alice in Tidepools',
				description: 'Low tides and long exposures.'
			})
	);
	await go(bob, '/profile/alice.test');
	await anew(bob, (expect) => expect(profileName(bob, 'Alice in Tidepools')).toBeVisible());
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

// Her year, once it has its five photos, opens as slides anyone may see,
// each with Share (the send icon). Its ⋯ offers her Post to Bluesky and
// Add to your story, each one tap that HUD uploads the slides for; bob,
// seeing it, has Share and no ⋯. Posting is HUD's to test (its own e2e
// uploads such a picture): here the slides are grain.social's own, which
// this world does not serve, so it draws them as unavailable and nothing
// is posted.
test("a year's slides are anyone's, posted and added to a story by her alone", async () => {
	const year = new Date().getUTCFullYear();
	await go(alice, '/');
	await nav(alice).getByRole('button', { name: 'Create' }).click();
	const compose = alice.getByRole('dialog', { name: 'New gallery' });
	const shots = [];
	for (const n of [1, 2, 3, 4, 5]) shots.push(await photo(alice, `year-${n}.jpg`));
	await compose.locator('input[type="file"]').setInputFiles(shots);
	for (const n of [1, 2, 3, 4, 5])
		await compose.getByRole('textbox', { name: `Alt text for photo ${n}` }).fill(`Shore ${n}`);
	await compose.getByRole('textbox', { name: 'Title' }).fill('A year of tides');
	await compose.getByRole('button', { name: 'Post', exact: true }).click();
	await alice.waitForURL((u) => /^\/profile\/alice\.test\/gallery\/[^/]+$/.test(u.pathname));

	// The slides, in their pager over the profile, its cover first.
	const cover = `year on Grain, ${year} so far: 5 photos in 1 gallery.`;
	const open = async (page) => {
		await go(page, `/profile/alice.test/wrapped/${year}`);
		const pager = page.getByRole('dialog', { name: 'Stories' });
		await anew(page, (expect) =>
			expect(pager.getByRole('img', { name: new RegExp(cover) })).toBeVisible()
		);
		await expect(pager.getByRole('button', { name: 'Share' })).toBeVisible();
		return pager;
	};
	const hers = await open(alice);
	await hers.getByRole('button', { name: 'More' }).click();
	for (const row of ['Post to Bluesky', 'Add slide to story'])
		await expect(alice.getByRole('button', { name: row })).toBeVisible();
	await alice.keyboard.press('Escape');
	const his = await open(bob);
	await expect(his.getByRole('button', { name: 'More' })).toHaveCount(0);
	expect(await records('alice', 'app.bsky.feed.post')).toEqual([]);
	expect(await records('alice', 'social.grain.story')).toEqual([]);
});

// Starting a group: past Turnstile, Continue sends the form, and grain.social
// sends alice on to the group host's page for starting one, with Grain's
// admission for her, a service token from grain.social for the host's
// redeemAdmission. The form stays on the page, its widget's token in it,
// until the browser has taken it: one taken off the page as it is sent is
// never sent.
test('starting a group sends alice to the group host, vouched for', async () => {
	await go(alice, '/groups/start');
	const main = alice.getByRole('main');
	await expect(main.getByRole('heading', { name: 'Start a group', exact: true })).toBeVisible();
	const send = main.getByRole('button', { name: /^Continue to / });
	await expect(send).toBeEnabled();
	await send.click();
	const host = new URL(world.groupHost).origin;
	await alice.waitForURL((u) => u.origin === host && u.pathname === '/new', { timeout: 15_000 });
	const admit = new URL(alice.url()).searchParams.get('admit');
	const [, payload] = admit.split('.');
	expect(JSON.parse(Buffer.from(payload, 'base64url').toString())).toMatchObject({
		iss: 'did:web:grain.social',
		aud: 'did:web:groups.grain.social',
		sub: who.alice.did,
		lxm: 'org.atgrp.internal.redeemAdmission'
	});
	await expect(alice.getByRole('heading', { name: 'Start a group' })).toBeVisible();
});

// Signing out revokes the session at HUD: the cookie the browser held,
// were it kept, signs in no one.
test('signing out', async () => {
	await go(bob, '/');
	const [held] = (await bob.context().cookies()).filter((c) => c.name === '__Host-grain-session');
	expect(held).toBeTruthy();
	await nav(bob).getByRole('button', { name: 'Log out' }).click();
	await expect(nav(bob).getByRole('link', { name: 'Sign in' })).toBeVisible();
	const cookies = await bob.context().cookies();
	expect(cookies.filter((c) => c.name === '__Host-grain-session')).toEqual([]);
	await bob.context().addCookies([held]);
	await go(bob, '/notifications');
	await expect(bob.getByRole('main').getByText('Sign in to see this.')).toBeVisible();
});

// Last: what every screen above asked of grain-serve and HUD was answered,
// rather than failed or refused as a method it does not serve.
test('every call the screens made was answered', async () => {
	expect(failures()).toEqual([]);
});
