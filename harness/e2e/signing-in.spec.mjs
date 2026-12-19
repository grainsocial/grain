// First, in a world with no galleries yet: alice and bob sign in through
// the PDS, side by side, and the first sign-in of each seeds their Grain
// profile; what each browser then holds is kept for the flows after
// (flows.spec.mjs), which run once these have passed. The accounts only
// one flow writes as sign in there, at its start (pages.mjs's `signedInAs`).

import { expect } from '@playwright/test';
import { BLUESKY_PROFILES } from './setup.mjs';
import {
	anew,
	browse,
	eventually,
	go,
	keep,
	nav,
	profileName,
	record,
	signIn,
	test
} from './pages.mjs';

test.describe('alice', () => {
	test.describe.configure({ mode: 'serial' });

	let alice;
	test.beforeAll(async ({ browser }) => {
		alice = await browse(browser);
	});
	test.afterAll(async () => {
		await alice.context().close();
	});

	test('signing in through the PDS seeds a profile from Bluesky', async () => {
		await go(alice, '/');
		await signIn(alice, 'alice');
		// In the background, on the first screen after signing in (the app
		// file's setup): from her Bluesky profile.
		await eventually(
			() => record('alice', 'social.grain.actor.profile', 'self'),
			(r) => expect(r?.value).toMatchObject(BLUESKY_PROFILES.alice)
		);
		await keep(alice, 'alice');
		await nav(alice).getByRole('link', { name: 'Profile' }).click();
		await alice.waitForURL((u) => u.pathname === '/profile/alice.test');
		await anew(alice, (expect) =>
			expect(profileName(alice, 'alice', BLUESKY_PROFILES.alice.displayName)).toBeVisible()
		);
	});

	// Before anyone has posted: the flows after run once this has.
	test('the home feed and the story tray load', async () => {
		await go(alice, '/');
		const main = alice.getByRole('main');
		await expect(main.getByText('Your story')).toBeVisible();
		await expect(main.getByText('No galleries')).toBeVisible();
		// No feeds pinned: the tabs are For You, open, and Following.
		await expect(main.getByRole('link', { name: 'Following' })).toBeVisible();
		await expect(main.getByRole('link', { name: 'Recent' })).toHaveCount(0);
	});
});

test('signing in with no Bluesky profile seeds a bare one', async ({ browser }) => {
	const bob = await browse(browser);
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
	await keep(bob, 'bob');
	await bob.context().close();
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
