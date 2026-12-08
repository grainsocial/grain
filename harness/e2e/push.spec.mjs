// Push as the iOS and Android apps have it: grain.social in HUD's native
// shell, which defines `window.hudNative` on the page and hands it the
// device's token and the notifications tapped (HUD's docs/sdk.md, "The
// bridge"). Here a stand-in for the shell does that in Chromium, so what
// is checked is what no other check holds together: the page registering
// the token with grain-serve through web/grain.social.json's `push`, a
// tapped notification opening the path its `push.open` maps it to among
// the routes, and the token unregistered as the account signs out. frank
// is this flow's alone, as he signs out at its end.

import { expect } from '@playwright/test';
import { DatabaseSync } from 'node:sqlite';
import { session } from './setup.mjs';
import {
	browse,
	eventually,
	go,
	nav,
	pushTokens,
	ready,
	signIn,
	test,
	who,
	world
} from './pages.mjs';

const TOKEN = 'e2e-push-token-frank';

/// A gallery of frank's, written to his PDS, for a notification about it to
/// open: its URI and record key. Written before he signs in, as signing in
/// backfills his repository: a record written while that runs can be missed
/// by both the backfill (read at an older revision) and the live stream.
const gallery = async (title) => {
	const jwt = await session(world.pds, who.frank);
	const res = await fetch(`${world.pds}/xrpc/com.atproto.repo.createRecord`, {
		method: 'POST',
		headers: { 'content-type': 'application/json', authorization: `Bearer ${jwt}` },
		body: JSON.stringify({
			repo: who.frank.did,
			collection: 'social.grain.gallery',
			record: { $type: 'social.grain.gallery', title, createdAt: new Date().toISOString() }
		})
	});
	const { uri } = await res.json();
	return { uri, rkey: uri.split('/').pop() };
};

/// Until grain-serve has indexed the record at `uri`.
const indexed = (uri) =>
	eventually(
		() => {
			const db = new DatabaseSync(world.index, { readOnly: true });
			try {
				return db.prepare('SELECT uri FROM gallery WHERE uri = ?').get(uri);
			} finally {
				db.close();
			}
		},
		(row) => expect(row?.uri).toBe(uri)
	);

test('push: registered, a tap opened, unregistered on signing out', async ({ browser }) => {
	const { uri, rkey } = await gallery('Ridge at noon');
	const frank = await browse(browser);
	// The shell's side: on the app's own origin, what the page posts kept.
	await frank.context().addInitScript(() => {
		window.__posted = [];
		window.hudNative = {
			platform: 'ios',
			appId: 'social.grain.grain',
			version: 1,
			post: (m) => window.__posted.push(m)
		};
	});
	const heard = (detail) =>
		frank.evaluate(
			(d) => window.dispatchEvent(new CustomEvent('hudnative', { detail: d })),
			detail
		);
	const posted = () => frank.evaluate(() => window.__posted);

	await go(frank, '/');
	await signIn(frank, 'frank');
	await eventually(posted, (p) =>
		expect(p).toContainEqual({ type: 'account', did: who.frank.did })
	);

	// The device's token, registered with grain-serve as frank.
	await heard({ type: 'token', token: TOKEN });
	await eventually(
		() => pushTokens(who.frank.did),
		(rows) => expect(rows).toEqual([{ token: TOKEN, platform: 'ios' }])
	);

	// A tapped notification of a follow opens the follower's profile, as
	// grain-serve sends one: `type` and `did` beside the alert.
	await heard({ type: 'open', fields: { type: 'follow', did: who.bob.did } });
	await frank.waitForURL((u) =>
		[`/profile/${who.bob.did}`, '/profile/bob.test'].includes(u.pathname)
	);
	await ready(frank);
	await expect(
		frank.getByRole('main').getByText('@bob.test').filter({ visible: true }).first()
	).toBeVisible();

	// A favorite of a gallery opens the gallery, by its at:// URI: the one
	// written before he signed in, indexed by now.
	await indexed(uri);
	await heard({ type: 'open', fields: { type: 'gallery-favorite', uri } });
	await frank.waitForURL((u) =>
		[
			`/profile/${who.frank.did}/gallery/${rkey}`,
			`/profile/${who.frank.handle}/gallery/${rkey}`
		].includes(u.pathname)
	);
	await ready(frank);
	await expect(
		frank.getByRole('main').getByText('Ridge at noon').filter({ visible: true }).first()
	).toBeVisible();

	// Signing out unregisters the token as frank, so the device stops
	// getting his pushes, and tells the shell no one is signed in.
	await go(frank, '/');
	await nav(frank).getByRole('button', { name: 'Sign out' }).click();
	await expect(nav(frank).getByRole('link', { name: 'Sign in' })).toBeVisible();
	await eventually(
		() => pushTokens(who.frank.did),
		(rows) => expect(rows).toEqual([])
	);
	await eventually(posted, (p) => expect(p).toContainEqual({ type: 'account', did: null }));
	await frank.context().close();
});
