// What people do on grain.social once signed in, as alice and bob were
// (signing-in.spec.mjs) and carol, dave and erin are at the start of their
// flows: each write shown at once, kept in the writer's repo on their PDS,
// and shown again once the screen is read anew, through HUD from
// grain-serve's index, to the writer and to another account. Each describe
// or test runs beside the others, a describe's flows in order as each
// writes what the next reads, as accounts whose writes no other reads:
// alice's gallery, which bob favorites and comments on; bob following
// alice; erin's profile; carol's year; alice starting a group; kim's
// adult gallery, which lee turns adult content on to see; nell's pins,
// edited from two tabs; dave signing out.

import { expect } from '@playwright/test';
import { BLUESKY_PROFILES } from './setup.mjs';
import {
	anew,
	browse,
	contentFilters,
	drawn,
	eventually,
	go,
	nav,
	photo,
	privateSpace,
	profileName,
	record,
	records,
	reports,
	shot,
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
		// On her profile, and on Home: For You opens with what she just posted.
		await go(alice, '/profile/alice.test');
		await anew(alice, (expect) => expect(galleryLink(alice)).toBeVisible());
		await go(alice, '/');
		await anew(alice, (expect) => expect(galleryLink(alice)).toBeVisible());
	});

	// Home and My feeds as alice has them, pinning nothing: desktop in the
	// light, a phone in the dark, for a pull changing either to show.
	test('Home and My feeds, drawn', async ({ browser }) => {
		const phone = await browse(browser, 'alice', {
			viewport: { width: 390, height: 844 },
			colorScheme: 'dark',
			hasTouch: true,
			isMobile: true
		});
		const shown = (locator) => locator.filter({ visible: true }).first();
		const main = (page) => page.getByRole('main');
		for (const [page, look] of [
			[alice, 'desktop-light'],
			[phone, 'phone-dark']
		]) {
			await go(page, '/');
			const gallery = main(page).locator(`a[href$="/gallery/${rkey}"]`);
			await anew(page, (expect) => expect(shown(gallery)).toBeVisible());
			await shot(page, `home-${look}`);
			await go(page, '/feeds');
			await expect(shown(main(page).getByText('Recent', { exact: true }))).toBeVisible();
			await shot(page, `my-feeds-${look}`);
		}
		await phone.context().close();
	});

	// Home's feed tab drawn now, chosen again, takes the feed back to its top,
	// as a feed app's tab does. Beside the navigation, the strip is one row
	// with the bar, stuck to the top, so it is there to choose once scrolled:
	// a window too short for the feed, so Home scrolls.
	test("Home's tab chosen again scrolls back to the top", async ({ browser }) => {
		const short = await browse(browser, 'alice', { viewport: { width: 1440, height: 480 } });
		await go(short, '/');
		const tab = short
			.getByRole('main')
			.locator('[aria-current="page"]')
			.filter({ visible: true })
			.first();
		await expect(tab).toHaveText(/^for you$/i);
		// What scrolls under the tab, as HUD's renderer finds it: its level, or the page.
		const scrolling = (to) =>
			tab.evaluate((el, to) => {
				let at = el.parentElement?.parentElement;
				for (; at; at = at.parentElement) {
					const { overflowY } = getComputedStyle(at);
					if (overflowY === 'auto' || overflowY === 'scroll') break;
				}
				const scroller = at ?? document.scrollingElement;
				if (to !== undefined) scroller.scrollTop = to;
				return scroller.scrollTop;
			}, to);
		await expect.poll(() => scrolling(100_000)).toBeGreaterThan(100);
		await expect(tab).toBeInViewport();
		await tab.click();
		await expect.poll(() => scrolling()).toBe(0);
		await expect(tab).toHaveAttribute('aria-current', 'page');
		await short.context().close();
	});

	test("a gallery's page opens with its handle written with an @", async () => {
		await go(bob, `/profile/@alice.test/gallery/${rkey}`);
		await expect(heading(bob, TITLE)).toBeVisible();
	});

	test("a profile's tile opens the gallery's page, and its galleries at it where gridOpensFeed is on", async () => {
		// bob, the flag off for him: the gallery's page.
		await go(bob, '/profile/alice.test');
		await anew(bob, (expect) => expect(galleryLink(bob)).toBeVisible());
		await galleryLink(bob).click();
		await expect(heading(bob, TITLE)).toBeVisible();
		// alice, the flag on for her: her galleries, this one among them, at
		// the gallery's address, which the tile still links to.
		await go(alice, '/profile/alice.test');
		await anew(alice, (expect) => expect(galleryLink(alice)).toBeVisible());
		await galleryLink(alice).click();
		await alice.waitForURL((u) => u.pathname === galleryPage());
		await expect(
			alice.getByRole('main').getByText(TITLE, { exact: true }).filter({ visible: true }).first()
		).toBeVisible();
		await expect(heading(alice, TITLE)).toHaveCount(0);
		// Back on her profile: the feed's entry holds the gallery's address,
		// and loading that address again over it would draw the feed again.
		await alice.goBack();
		await alice.waitForURL((u) => u.pathname === '/profile/alice.test');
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
		await box.getByRole('textbox', { name: 'Add a comment' }).fill(SAID);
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

	// That bob followed her too: following, below. A favorite is a notice
	// ("bob.test favorited your gallery"); a comment a post, its author's
	// face, name and handle, then "↳ commented on your gallery" over its text.
	test('notifications show alice what bob did to her gallery', async () => {
		await go(alice, '/notifications');
		const from = (what) => alice.getByRole('main').getByRole('listitem').filter({ hasText: what });
		await anew(alice, async (expect) => {
			await expect(from('bob.test favorited your gallery')).toContainText(TITLE);
			const comment = from('commented on your gallery').filter({ hasText: '@bob.test' });
			await expect(comment).toContainText(SAID);
			await expect(comment.getByRole('button', { name: 'Reply' })).toBeVisible();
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
			name: "Delete this gallery? This can't be undone."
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
		// Following is a menu's button now, as a photo app's: it opens Unfollow
		// rather than unfollowing.
		await expect(following).toHaveAttribute('aria-haspopup', 'true');
		await eventually(
			() => records('bob', 'social.grain.graph.follow'),
			(follows) => expect(follows.map((r) => r.value.subject)).toContain(who.alice.did)
		);
		await anew(bob, (expect) => expect(following).toBeVisible());
		await following.click();
		const unfollow = bob.getByRole('main').getByRole('button', { name: 'Unfollow', exact: true });
		await expect(unfollow).toBeVisible();
		await bob.keyboard.press('Escape');
		await expect(unfollow).toHaveCount(0);
		await expect(following).toBeVisible();
	});

	test('notifications show alice that bob followed her', async () => {
		await go(alice, '/notifications');
		const from = (what) => alice.getByRole('main').getByRole('listitem').filter({ hasText: what });
		await anew(alice, (expect) => expect(from('bob.test followed you')).toBeVisible());
	});

	// Messages: in this flow, as bob takes alice's messages once he follows her.
	test('alice starts a conversation with bob from his profile', async () => {
		await go(alice, '/profile/bob.test');
		await alice.getByRole('main').getByText('Message', { exact: true }).click();
		await alice.waitForURL((u) => u.pathname.startsWith('/messages/with/'));
		await expect(alice.getByRole('main').getByText('No messages yet. Say hi.')).toBeVisible();
		// The first send starts the space, names bob and grain-serve its
		// members, writes the message and tells grain-serve: read anew, the
		// screen is the conversation grain-serve holds.
		await send(alice, HELLO);
		await anew(alice, (expect) => expect(saidIn(alice, HELLO)).toBeVisible());
	});

	test('bob sees the badge and the message, and answers', async () => {
		await go(bob, '/');
		await anew(bob, (expect) => expect(messagesTab(bob, 1)).toBeVisible());
		await messagesTab(bob, 1).click();
		await bob.waitForURL((u) => u.pathname === '/messages');
		const row = bob.getByRole('main').getByRole('listitem').filter({ hasText: HELLO });
		await expect(row).toContainText('@alice.test');
		// The row opens it through its own link, laid over the row.
		await row.locator('a[data-row-open]').click();
		await bob.waitForURL((u) => /^\/messages\/[^/]+\/[^/]+$/.test(u.pathname));
		await expect(saidIn(bob, HELLO)).toBeVisible();
		// Its address holds whoever started it by DID, so it opens afresh too.
		await anew(bob, (expect) => expect(saidIn(bob, HELLO)).toBeVisible());
		await send(bob, REPLY);
		// Shown, the conversation is read: the badge, read from another tab (the
		// shell shows none on the tab on show), clears.
		await go(bob, '/');
		await anew(bob, (expect) => expect(messagesTab(bob)).toBeVisible());
	});

	test("bob's answer reaches alice's open conversation without a reload", async () => {
		await expect(saidIn(alice, REPLY)).toBeVisible({ timeout: 20_000 });
	});

	test('Mark read clears the unread count and the badge', async () => {
		await send(alice, AGAIN);
		await go(bob, '/');
		await anew(bob, (expect) => expect(messagesTab(bob, 1)).toBeVisible());
		await go(bob, '/messages');
		const row = bob.getByRole('main').getByRole('listitem').filter({ hasText: AGAIN });
		await expect(row).toBeVisible();
		await row.getByRole('button', { name: 'Mark read', exact: true }).click();
		await expect(row.getByRole('button', { name: 'Mark read', exact: true })).toHaveCount(0);
		await go(bob, '/');
		await expect(messagesTab(bob)).toBeVisible();
	});

	// A message's menu (docs/chat.md, "Moderation"): its ⋯ beside the bubble,
	// shown on hover, Report on another's, Unsend on one's own.
	test("bob reports alice's message, kept with the messages around it", async () => {
		await go(bob, '/messages');
		const row = bob.getByRole('main').getByRole('listitem').filter({ hasText: AGAIN });
		await row.locator('a[data-row-open]').click();
		await bob.waitForURL((u) => /^\/messages\/[^/]+\/[^/]+$/.test(u.pathname));
		const rows = await menuOf(bob, AGAIN);
		await shot(bob, 'message-menu-desktop-light');
		await expect(rows.getByRole('button', { name: 'Copy text', exact: true })).toBeVisible();
		await expect(rows.getByRole('button', { name: 'Unsend', exact: true })).toHaveCount(0);
		await rows.getByRole('button', { name: 'Report', exact: true }).click();
		const dialog = bob.getByRole('dialog', { name: 'Report this message' });
		// Why is a row of chips, Spam chosen until another is.
		await dialog.getByText('Harassment', { exact: true }).click();
		await dialog.getByRole('textbox', { name: 'Anything else' }).fill('Keeps asking.');
		await dialog.getByRole('button', { name: 'Report', exact: true }).click();
		await expect(dialog).toBeHidden();
		// grain-serve keeps the message reported with those around it, which
		// a moderator reads though alice unsends any.
		await eventually(reports, (kept) => {
			const [report] = kept.filter((r) => r.messages);
			expect(report.subject_uri).toMatch(/^at:space\//);
			expect(report.subject_did).toBe(who.alice.did);
			expect(report.reported_by).toBe(who.bob.did);
			expect(report.messages.map((m) => [m.text, m.reported])).toEqual([
				[HELLO, false],
				[REPLY, false],
				[AGAIN, true]
			]);
		});
	});

	test("a message's menu on a phone, dark", async ({ browser }) => {
		const phone = await browse(browser, 'bob', {
			viewport: { width: 390, height: 844 },
			colorScheme: 'dark',
			hasTouch: true,
			isMobile: true
		});
		await go(phone, bob.url());
		const message = phone
			.getByRole('main')
			.getByRole('listitem')
			.filter({ hasText: AGAIN, visible: true })
			.first();
		await expect(message).toBeVisible();
		// The ⋯ is out of sight on a phone, where a long press opens it; the
		// keyboard reaches it all the same.
		await message.getByRole('button', { name: 'More', exact: true }).focus();
		await phone.keyboard.press('Enter');
		const rows = phone.getByRole('group', { name: /^Sent at / });
		await expect(rows.getByRole('button', { name: 'Report', exact: true })).toBeVisible();
		await shot(phone, 'message-menu-phone-dark');
		await phone.context().close();
	});

	// A reaction (docs/chat.md, "Reacting to a message"), on the bubble for
	// both, picked from the row of emoji over the message.
	test("bob reacts to alice's message, changes it, and takes it back", async ({ browser }) => {
		const given = (page, emoji) =>
			page
				.getByRole('main')
				.getByRole('listitem')
				.filter({ hasText: AGAIN, visible: true })
				.first()
				.getByRole('button', { name: `Reactions: ${emoji}`, exact: true });
		const choice = (page, name) =>
			page
				.getByRole('group', { name: 'React', exact: true })
				.getByRole('button', { name, exact: true });
		// Read anew: his report left the message's menu open, which More closes.
		await go(bob, bob.url());
		await menuOf(bob, AGAIN);
		await shot(bob, 'chat-reaction-menu-desktop-light');
		await choice(bob, 'Love').click();
		await expect(given(bob, '❤️')).toBeVisible();
		await shot(bob, 'chat-reacted-desktop-light');
		// alice's open conversation shows it without a reload.
		await expect(given(alice, '❤️')).toBeVisible({ timeout: 20_000 });
		await shot(alice, 'chat-reaction-desktop-light');
		const phone = await browse(browser, 'bob', {
			viewport: { width: 390, height: 844 },
			colorScheme: 'dark',
			hasTouch: true,
			isMobile: true
		});
		await go(phone, bob.url());
		await expect(given(phone, '❤️')).toBeVisible();
		await shot(phone, 'chat-reaction-phone-dark');
		// A tap on it opens the row of emoji, his own marked.
		await given(phone, '❤️').tap();
		await expect(choice(phone, 'Love')).toHaveAttribute('aria-pressed', 'true');
		await shot(phone, 'chat-reaction-strip-phone-dark');
		await phone.context().close();
		// Another takes its place, for both.
		await menuOf(bob, AGAIN);
		await choice(bob, 'Haha').click();
		await expect(given(bob, '😂')).toBeVisible();
		await expect(given(alice, '😂')).toBeVisible({ timeout: 20_000 });
		// Read anew, the one before is gone; picked again, his own is taken back.
		await anew(bob, (expect) => expect(given(bob, '😂')).toBeVisible());
		await menuOf(bob, AGAIN);
		await choice(bob, 'Haha').click();
		await expect(bob.getByRole('button', { name: /^Reactions: / })).toHaveCount(0);
		await expect(given(alice, '😂')).toHaveCount(0, { timeout: 20_000 });
		// Nothing older comes back.
		await anew(bob, (expect) => expect(saidIn(bob, AGAIN)).toBeVisible());
		await expect(bob.getByRole('button', { name: /^Reactions: / })).toHaveCount(0);
	});

	test('alice unsends her message, and it is gone for bob', async () => {
		await send(alice, OOPS);
		await anew(bob, (expect) => expect(saidIn(bob, OOPS)).toBeVisible());
		const rows = await menuOf(alice, OOPS);
		await expect(rows.getByRole('button', { name: 'Report', exact: true })).toHaveCount(0);
		await rows.getByRole('button', { name: 'Unsend', exact: true }).click();
		const confirm = alice.getByRole('dialog', {
			name: "Unsend this message? It's removed for both of you."
		});
		await confirm.getByRole('button', { name: 'Unsend', exact: true }).click();
		await expect(saidIn(alice, OOPS)).toHaveCount(0);
		await anew(bob, (expect) => expect(saidIn(bob, OOPS)).toHaveCount(0));
		await expect(saidIn(bob, AGAIN)).toBeVisible();
	});

	// A message's links and @mentions, found by alice's client as it sends
	// and written as its facets: bob's bubble opens both, the mention by
	// the DID its facet names (one found in text without facets names the
	// handle it says).
	test("alice's link and mention open from bob's bubble", async () => {
		await send(alice, LINKED);
		await anew(bob, (expect) => expect(saidIn(bob, LINKED)).toBeVisible());
		const bubble = bob
			.getByRole('main')
			.getByRole('listitem')
			.filter({ hasText: LINKED, visible: true })
			.first();
		const link = bubble.getByRole('link', { name: 'https://grain.social', exact: true });
		await expect(link).toHaveAttribute('href', /^https:\/\/grain\.social\/?$/);
		const mention = bubble.getByRole('link', { name: '@bob.test', exact: true });
		await expect(mention).toHaveAttribute('title', who.bob.did);
		await shot(bob, 'message-facets-desktop-light');
		await mention.click();
		const profiles = ['/profile/bob.test', `/profile/${who.bob.did}`];
		await bob.waitForURL((u) => profiles.includes(u.pathname));
	});

	// Muting and leaving (docs/chat.md, "Leaving and muting"), each alice's
	// alone, from the ⋯ in the conversation's bar.
	test('alice mutes the conversation, and the badge stays clear while bob writes', async () => {
		await openWith(alice, '@bob.test');
		await convoOptions(alice);
		await expect(option(alice, 'Leave conversation')).toBeVisible();
		await expect(option(alice, 'Block')).toBeVisible();
		await expect(option(alice, 'Report account')).toBeVisible();
		await shot(alice, 'chat-leave-menu-desktop-light');
		await option(alice, 'Mute').click();
		await openWith(bob, '@alice.test');
		await send(bob, QUIET);
		// The row says muted, with what she has not read, but the badge,
		// read from another tab, stays clear.
		await go(alice, '/messages');
		await anew(alice, (expect) => expect(convoWith(alice, '@bob.test')).toContainText(QUIET));
		await expect(convoWith(alice, '@bob.test')).toContainText('Muted');
		await go(alice, '/');
		await expect(messagesTab(alice)).toBeVisible();
	});

	test("the conversation's menu and leaving's question on a phone, dark", async ({ browser }) => {
		const phone = await browse(browser, 'alice', {
			viewport: { width: 390, height: 844 },
			colorScheme: 'dark',
			hasTouch: true,
			isMobile: true
		});
		await openWith(phone, '@bob.test');
		await convoOptions(phone);
		await expect(option(phone, 'Unmute')).toBeVisible();
		await shot(phone, 'chat-leave-menu-phone-dark');
		await option(phone, 'Leave conversation').click();
		await expect(phone.getByRole('dialog', { name: LEAVING })).toBeVisible();
		await shot(phone, 'chat-leave-confirm-phone-dark');
		await phone.context().close();
	});

	test('alice leaves the conversation, and it is gone from her Messages', async () => {
		await openWith(alice, '@bob.test');
		await convoOptions(alice);
		await option(alice, 'Leave conversation').click();
		const question = alice.getByRole('dialog', { name: LEAVING });
		await expect(question).toBeVisible();
		await shot(alice, 'chat-leave-confirm-desktop-light');
		await question.getByRole('button', { name: 'Leave', exact: true }).click();
		// The conversation's screen closes, back to Messages, without it.
		await alice.waitForURL((u) => u.pathname === '/messages');
		await anew(alice, (expect) => expect(convoWith(alice, '@bob.test')).toHaveCount(0));
	});

	test('bob writes again, and it is back for alice with only his new message', async () => {
		await send(bob, BACK);
		await anew(alice, (expect) => expect(convoWith(alice, '@bob.test')).toContainText(BACK));
		await openWith(alice, '@bob.test');
		await expect(saidIn(alice, BACK)).toBeVisible();
		await expect(saidIn(alice, QUIET)).toHaveCount(0);
		await expect(saidIn(alice, HELLO)).toHaveCount(0);
	});

	// Messages' settings: the inbox's gear opens them, as Bluesky's chat
	// list opens Chat settings. bob takes messages from everyone there, read
	// back from grain-serve once the screen is read anew.
	test("the inbox's gear opens Message settings, and bob takes messages from everyone", async () => {
		await go(bob, '/messages');
		const gear = messagesSettings(bob);
		await expect(gear).toBeVisible();
		await shot(bob, 'chat-settings-inbox-desktop-light');
		await gear.click();
		await bob.waitForURL((u) => u.pathname === '/settings/messages');
		const from = whoCanMessage(bob);
		await expect(from.getByRole('radio', { name: 'People I follow' })).toBeChecked();
		// The segment's radio is laid over its word, and takes the tap; the
		// write lands before the screen is read anew, which would cut it off.
		const set = bob.waitForResponse((r) =>
			r.request().postData()?.includes('social.grain.actor.setPreference')
		);
		await from.getByRole('radio', { name: 'Everyone' }).check();
		expect((await set).ok()).toBe(true);
		await anew(bob, (expect) =>
			expect(whoCanMessage(bob).getByRole('radio', { name: 'Everyone' })).toBeChecked()
		);
		await shot(bob, 'chat-settings-desktop-light');
	});

	test("the inbox's gear and Message settings on a phone, dark", async ({ browser }) => {
		const phone = await browse(browser, 'bob', {
			viewport: { width: 390, height: 844 },
			colorScheme: 'dark',
			hasTouch: true,
			isMobile: true
		});
		await go(phone, '/messages');
		const gear = messagesSettings(phone);
		await expect(gear).toBeVisible();
		await shot(phone, 'chat-settings-inbox-phone-dark');
		await gear.click();
		await phone.waitForURL((u) => u.pathname === '/settings/messages');
		await expect(whoCanMessage(phone).getByRole('radio', { name: 'Everyone' })).toBeChecked();
		await shot(phone, 'chat-settings-phone-dark');
		await phone.context().close();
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
	// Two links, the second moved before the first; one by a URL shortener holds the form.
	const add = editor.getByRole('button', { name: 'Add link' });
	await add.click();
	await editor
		.getByRole('textbox', { name: 'Link 1', exact: true })
		.fill('erin.example.com/prints');
	await editor.getByRole('textbox', { name: 'Title of link 1' }).fill('Prints');
	await add.click();
	const second = editor.getByRole('textbox', { name: 'Link 2', exact: true });
	await second.fill('bit.ly/erin');
	await expect(editor.getByRole('alert')).toHaveText(/Short links can’t be added/);
	await expect(editor.getByRole('button', { name: 'Save', exact: true })).toBeDisabled();
	await second.fill('https://www.ko-fi.com/erin');
	await editor.getByRole('button', { name: 'Link 2 actions' }).click();
	await editor.getByRole('menuitem', { name: 'Move earlier' }).click();
	await editor.getByRole('button', { name: 'Save', exact: true }).click();
	await expect(profileName(erin, 'erin', 'Erin of the Salt Flats')).toBeVisible();
	await eventually(
		() => record('erin', 'social.grain.actor.profile', 'self'),
		(kept) =>
			expect(kept?.value).toMatchObject({
				displayName: 'Erin of the Salt Flats',
				description: 'Low tides and long exposures.',
				links: [
					{ url: 'https://www.ko-fi.com/erin' },
					{ url: 'https://erin.example.com/prints', title: 'Prints' }
				]
			})
	);
	await go(bob, '/profile/erin.test');
	await anew(bob, (expect) =>
		expect(profileName(bob, 'erin', 'Erin of the Salt Flats')).toBeVisible()
	);
	// Each opens what it names: its title, or its domain where it has none.
	const main = bob.getByRole('main');
	await expect(main.getByRole('link', { name: 'ko-fi.com' })).toHaveAttribute(
		'href',
		'https://www.ko-fi.com/erin'
	);
	await expect(main.getByRole('link', { name: 'Prints' })).toHaveAttribute(
		'href',
		'https://erin.example.com/prints'
	);
	// All taken out, none are left.
	await erin.getByRole('main').getByRole('button', { name: 'Edit profile' }).click();
	for (const n of [2, 1]) {
		await editor.getByRole('button', { name: `Link ${n} actions` }).click();
		await editor.getByRole('menuitem', { name: 'Remove' }).click();
	}
	await editor.getByRole('button', { name: 'Save', exact: true }).click();
	await eventually(
		() => record('erin', 'social.grain.actor.profile', 'self'),
		(kept) => expect(kept?.value.links).toEqual([])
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

// Messages (docs/chat.md), in the following flow above: a conversation is a
// space on its starter's PDS, each message a record in its writer's repo
// there, read by grain-serve as a member of it. bob follows alice there
// first, so he takes her messages.
const HELLO = 'Your low tide gallery: what a light.';
const REPLY = 'Thanks! It was freezing out there.';
const AGAIN = 'Same place next week?';
const OOPS = 'Oops, that was meant for someone else.';
const LINKED = 'Tide tables at https://grain.social, ask @bob.test';
const QUIET = 'Are you around this weekend?';
const BACK = 'Sorry, I left by mistake. Sunday at the pier?';
/// What Leave conversation asks first, naming the other account.
const LEAVING = /^Leave this conversation\? It goes away until .+ writes again\.$/;
/// The Messages tab in the sidebar, its badge read aloud with it.
const messagesTab = (page, unread) =>
	nav(page).getByRole('link', {
		name: unread ? `Messages, ${unread} new` : 'Messages',
		exact: true
	});
/// A message's bubble, on the screen shown: the shell keeps the screens it
/// came from, hidden, beside it, and a conversation may say it twice there.
const saidIn = (page, text) =>
	page.getByRole('main').getByText(text, { exact: true }).filter({ visible: true }).first();
const send = async (page, text) => {
	const main = page.getByRole('main');
	await main.getByRole('textbox', { name: 'Message' }).filter({ visible: true }).fill(text);
	await main.getByRole('button', { name: 'Send', exact: true }).filter({ visible: true }).click();
	await expect(saidIn(page, text)).toBeVisible();
};
/// The inbox's gear, in the screen's bar, opening Messages settings.
const messagesSettings = (page) =>
	page
		.getByRole('link', { name: 'Message settings', exact: true })
		.filter({ visible: true })
		.first();
/// Messages settings' Who can message you, its options radios.
const whoCanMessage = (page) =>
	page.getByRole('main').getByRole('radiogroup', { name: 'From' }).filter({ visible: true });
/// The rows of the menu of the message saying `text`, opened from its ⋯
/// as a person does: hovering it, then pressing More.
const menuOf = async (page, text) => {
	const message = page
		.getByRole('main')
		.getByRole('listitem')
		.filter({ hasText: text, visible: true })
		.first();
	await message.hover();
	await message.getByRole('button', { name: 'More', exact: true }).click();
	const rows = page.getByRole('group', { name: /^Sent at / });
	await expect(rows).toBeVisible();
	return rows;
};
/// The row of the conversation with `handle` in Messages, on the screen
/// shown.
const convoWith = (page, handle) =>
	page.getByRole('main').getByRole('listitem').filter({ hasText: handle, visible: true }).first();
/// The conversation with `handle`, opened from Messages through its row's
/// link.
const openWith = async (page, handle) => {
	await go(page, '/messages');
	await convoWith(page, handle).locator('a[data-row-open]').click();
	await page.waitForURL((u) => /^\/messages\/[^/]+\/[^/]+$/.test(u.pathname));
};
/// The ⋯ in the conversation's bar, opened.
const convoOptions = (page) =>
	page
		.getByRole('button', { name: 'Conversation options', exact: true })
		.filter({ visible: true })
		.first()
		.click();
/// A row of the menu open, by its label.
const option = (page, label) =>
	page.getByRole('button', { name: label, exact: true }).filter({ visible: true }).first();

/// `page` shot as a pull shows a screen, anything open on it left open:
/// desktop (1440 wide) in the light theme beside phone (390 wide) in the
/// dark, as one picture, `<name>`: a run keeps 32 outputs, and the other
/// flows' pictures take some.
const shots = async (page, name) => {
	await page.setViewportSize({ width: 1440, height: 900 });
	await page.waitForTimeout(500);
	const desktop = await page.screenshot();
	await page.setViewportSize({ width: 390, height: 844 });
	await page.emulateMedia({ colorScheme: 'dark' });
	await page.waitForTimeout(800);
	const phone = await page.screenshot();
	await page.emulateMedia({ colorScheme: 'light' });
	await page.setViewportSize({ width: 1440, height: 900 });
	const sheet = await page.context().newPage();
	await sheet.setViewportSize({ width: 1440 + 390 + 48, height: 900 + 32 });
	const img = (png) => `<img src="data:image/png;base64,${png.toString('base64')}">`;
	await sheet.setContent(
		`<body style="margin:0;padding:16px;display:flex;gap:16px;align-items:flex-start;background:#8a8f98">${img(desktop)}${img(phone)}</body>`
	);
	await sheet.waitForFunction(() => [...document.images].every((i) => i.complete));
	await shot(sheet, name);
	await sheet.close();
};

// A private account (docs/private.md), gina's, the one account HUD has
// privateAccounts on for (setup.mjs): hank follows her while she is
// public, and she is made private in one press and one confirm, Grain's
// goPrivate job keeping him as a follower, with no request; a gallery
// posted to her followers alone, whose ⋯ offers her Edit gallery, which
// hank sees, favorites and comments on (her lock by her name on her
// profile alone), while ivy, following only now, sees "This account is
// private" and not the gallery, and asks, a request; then hank removed,
// and it gone for him; and last, made public again. Each screen shot for
// the pull.
test('a private account, shown to the followers it keeps and approves alone', async ({
	browser
}) => {
	test.setTimeout(360_000);
	const TITLE = 'Salt marsh at first light';
	const gina = await signedInAs(browser, 'gina');

	// hank follows her while she is public.
	const hank = await signedInAs(browser, 'hank');
	await go(hank, '/profile/gina.test');
	const follow = hank.getByRole('main').getByRole('button', { name: 'Follow', exact: true });
	await anew(hank, (expect) => expect(follow.first()).toBeVisible());
	await follow.first().click();
	await anew(hank, (expect) =>
		expect(hank.getByRole('button', { name: 'Following' }).first()).toBeVisible()
	);

	await go(gina, '/settings/privacy');
	await anew(gina, (expect) => expect(gina.getByText('Private account').first()).toBeVisible());

	// Make account private: one press, one confirm, which starts Grain's
	// goPrivate job: her space made, Grain and its moderation account
	// named, her followers kept, her profile's visibility set.
	await go(gina, '/settings/private');
	const makePrivate = gina.getByRole('button', { name: 'Make account private' });
	await anew(gina, (expect) => expect(makePrivate.first()).toBeVisible());
	await shots(gina, 'private-02-setting-public');
	await makePrivate.first().click();
	const question = gina.getByRole('dialog', { name: /^Make your account private\?/ });
	await expect(question).toBeVisible();
	await expect(question.getByText(/Your followers stay/)).toBeVisible();
	await shots(gina, 'private-03-make-private');
	await question.getByRole('button', { name: 'Make private', exact: true }).click();
	await expect(question).toBeHidden({ timeout: 30_000 });
	// The job's progress, while it runs, if it is still running here.
	const keeping = gina.getByText(/^Keeping your followers… \d+$/);
	const caught = await keeping
		.first()
		.waitFor({ timeout: 5_000 })
		.then(() => true)
		.catch(() => false);
	if (caught) await shots(gina, 'private-03-keeping-followers');
	else console.log('goPrivate finished before its progress was drawn');
	await eventually(
		() => record('gina', 'social.grain.actor.profile', 'self'),
		(kept) => expect(kept?.value.visibility).toBe('followers'),
		60_000
	);
	// Read anew: private, the job's words gone, her space there (its
	// Follow requests row is drawn only once getSpaceSupport finds it),
	// and Make account public.
	await anew(gina, async (expect) => {
		await expect(gina.getByText('Your account is private', { exact: true })).toBeVisible();
		await expect(gina.getByText('Follow requests', { exact: true }).first()).toBeVisible();
		await expect(gina.getByRole('button', { name: 'Make account public' })).toBeVisible();
	});
	await expect(keeping).toHaveCount(0);
	await expect(gina.getByText(/^Couldn't finish making your account private/)).toHaveCount(0);
	await expect(makePrivate).toHaveCount(0);
	await shots(gina, 'private-04-setting-private');

	// hank was kept: her space's published member list names him reading
	// and writing, and Grain's moderation account writing (Grain itself
	// reads it, or it would not be read).
	await eventually(
		() => privateSpace(who.gina.did),
		(space) => {
			expect(space).toMatchObject({ published: true, moderated: true });
			expect(space.members).toContainEqual({ did: who.hank.did, read: true, write: true });
			expect(space.members.map((m) => m.did)).not.toContain(who.ivy.did);
		},
		30_000
	);
	await go(hank, '/profile/gina.test');
	await anew(hank, (expect) =>
		expect(hank.getByRole('button', { name: 'Following' }).first()).toBeVisible()
	);
	await expect(hank.getByRole('button', { name: 'Requested' })).toHaveCount(0);

	// She posts to her followers: into her space, not her repository.
	await go(gina, '/');
	await nav(gina).getByRole('button', { name: 'Create' }).click();
	const compose = gina.getByRole('dialog', { name: 'New gallery' });
	await compose.locator('input[type="file"]').setInputFiles(await photo(gina, 'marsh.jpg'));
	await compose.getByRole('textbox', { name: 'Title' }).fill(TITLE);
	await compose.getByRole('combobox', { name: 'Post to' }).click();
	await gina.getByRole('option', { name: 'Your followers' }).click();
	await shots(gina, 'private-08-new-gallery');
	await compose.getByRole('button', { name: 'Post', exact: true }).click();
	await expect(compose).toBeHidden({ timeout: 30_000 });
	const galleries = await records('gina', 'social.grain.gallery');
	expect(galleries.filter((r) => r.value.title === TITLE)).toEqual([]);

	// hank sees it, and favorites and comments on it. As on Instagram, the
	// lock is by her name in her profile's header alone; the grid wears no
	// badge, and the gallery's byline no lock.
	const card = (page) =>
		page
			.getByRole('main')
			.getByRole('link', { name: new RegExp(`^${TITLE}`) })
			.first();
	const lock = (page) =>
		page
			.getByRole('main')
			.getByLabel('Private account', { exact: true })
			.filter({ visible: true })
			.first();
	await go(hank, '/profile/gina.test');
	await anew(hank, (expect) => expect(card(hank)).toBeVisible(), 60_000);
	await expect(card(hank)).not.toHaveAccessibleName(/Followers/);
	await expect(lock(hank)).toBeVisible();
	await shots(hank, 'private-09-profile-follower');
	await card(hank).click();
	await hank.waitForURL((u) => u.pathname.includes('/private/gallery/'));
	const gallery = new URL(hank.url()).pathname;
	await expect(heading(hank, TITLE)).toBeVisible();
	await expect(
		hank.getByRole('main').getByLabel('Private account', { exact: true }).filter({ visible: true })
	).toHaveCount(0);
	// Her own gallery's ⋯, in her space, offers Edit gallery.
	await go(gina, gallery);
	await expect(heading(gina, TITLE)).toBeVisible();
	await gina.getByRole('main').getByRole('button', { name: 'More' }).first().click();
	await expect(gina.getByRole('button', { name: 'Edit gallery' })).toBeVisible();
	await shots(gina, 'private-09-gallery-menu-owner');
	await gina.keyboard.press('Escape');
	// Its picture, from grain-serve's signed URL, drawn.
	const picture = hank.getByRole('main').getByRole('listitem').locator('img').first();
	await expect.poll(() => drawn(picture)).toBe(true);
	// No Share: its page is for followers alone.
	await expect(hank.getByRole('main').getByRole('button', { name: 'Share' })).toHaveCount(0);
	await hank
		.getByRole('main')
		.getByRole('button', { name: /^Favorite/ })
		.first()
		.click();
	await hank.getByRole('main').getByRole('button', { name: 'Add a comment…' }).click();
	const box = hank.getByRole('dialog', { name: 'Comment' });
	await box.getByRole('textbox', { name: 'Add a comment' }).fill('The light on the water');
	await shots(hank, 'private-10-comment');
	await box.getByRole('button', { name: 'Post', exact: true }).click();
	await expect(box).toBeHidden({ timeout: 30_000 });
	await go(hank, gallery);
	// Read again, his favorite is drawn as his: done, its undo at hand.
	const favorite = hank
		.getByRole('main')
		.getByRole('button', { name: /^Favorite, / })
		.first();
	await anew(hank, async (expect) => {
		await expect(hank.getByRole('main').getByText('The light on the water')).toBeVisible();
		await expect(favorite).toHaveAttribute('aria-pressed', 'true');
	});
	await expect(favorite).toHaveAccessibleName('Favorite, 1');
	await shots(hank, 'private-11-gallery-follower');
	expect(await records('hank', 'social.grain.comment')).toEqual([]);
	expect(await records('hank', 'social.grain.favorite')).toEqual([]);
	// Pressed again, it is taken back from his repo in her space.
	await favorite.click();
	await expect(favorite).toHaveAttribute('aria-pressed', 'false');
	await anew(hank, async (expect) => {
		await expect(favorite).toHaveAttribute('aria-pressed', 'false');
		await expect(favorite).toHaveAccessibleName('Favorite, 0');
	});

	// ivy, who did not follow her while public, sees it is private, and not
	// the gallery.
	const ivy = await signedInAs(browser, 'ivy');
	await go(ivy, '/profile/gina.test');
	await anew(ivy, (expect) => expect(ivy.getByText('This account is private')).toBeVisible());
	await expect(card(ivy)).toHaveCount(0);
	// The notice stands alone: no empty grid's words under it.
	await expect(ivy.getByText('Nothing here yet.')).toHaveCount(0);
	await shots(ivy, 'private-12-profile-outsider');

	// ivy asks to follow her: a request, where hank never was.
	const request = ivy.getByRole('button', { name: 'Request', exact: true });
	await expect(request.first()).toBeVisible();
	await shots(ivy, 'private-05-profile-request');
	await request.first().click();
	await expect(ivy.getByRole('button', { name: 'Requested' }).first()).toBeVisible();
	// The screen is read again: the notice says she asked, not to follow.
	await expect(ivy.getByText('You asked to follow', { exact: false })).toBeVisible();
	await expect(ivy.getByText('to see the galleries and stories')).toHaveCount(0);
	await expect(card(ivy)).toHaveCount(0);
	await shots(ivy, 'private-06-profile-requested');
	await go(gina, '/settings/follow-requests');
	const requests = gina.getByRole('main');
	await anew(gina, (expect) => expect(requests.getByText(who.ivy.handle).first()).toBeVisible());
	await expect(requests.getByRole('button', { name: 'Approve' })).toHaveCount(1);
	await expect(requests.getByText(who.hank.handle)).toHaveCount(0);
	await shots(gina, 'private-07-follow-requests');
	expect(privateSpace(who.gina.did).members.map((m) => m.did)).not.toContain(who.ivy.did);

	// gina removes hank, and it is gone for him.
	await go(gina, '/profile/gina.test/followers');
	const remove = gina.getByRole('button', { name: 'Remove', exact: true });
	await anew(gina, (expect) => expect(remove.first()).toBeVisible());
	await remove.first().click();
	await shots(gina, 'private-13-remove-follower');
	// The question's answer, drawn over the row's own Remove.
	await remove.filter({ visible: true }).last().click();
	await go(hank, '/profile/gina.test');
	await anew(hank, (expect) => expect(card(hank)).toHaveCount(0), 60_000);
	await shots(hank, 'private-14-profile-removed');

	// Make account public: one press, one confirm, her profile's
	// visibility set back.
	await go(gina, '/settings/private');
	const makePublic = gina.getByRole('button', { name: 'Make account public' });
	await anew(gina, (expect) => expect(makePublic.first()).toBeVisible());
	await makePublic.first().click();
	const back = gina.getByRole('dialog', { name: /^Make your account public\?/ });
	await expect(back).toBeVisible();
	await shots(gina, 'private-15-make-public');
	await back.getByRole('button', { name: 'Make public', exact: true }).click();
	await expect(back).toBeHidden({ timeout: 30_000 });
	await eventually(
		() => record('gina', 'social.grain.actor.profile', 'self'),
		(kept) => expect(kept?.value.visibility).toBe('public')
	);
	await anew(gina, (expect) =>
		expect(gina.getByText('Your account is public', { exact: true })).toBeVisible()
	);
	await expect(gina.getByRole('button', { name: 'Make account private' })).toBeVisible();
	for (const page of [gina, hank, ivy]) await page.context().close();
});

// Content filters (Settings → Moderation): kim posts a gallery she labels
// adult content, which no one signed out is shown, nor lee until he turns
// adult content on and sets it to Warn; kim sees her own throughout. Each
// screen shot for the pull.
test('adult content is shown only to those who turn it on', async ({ browser }) => {
	test.setTimeout(240_000);
	const kim = await signedInAs(browser, 'kim');
	/// A gallery kim posts titled `title`, labelled `warning` if given,
	/// shot with its warning chosen as `name`; its link on a page.
	const post = async (title, warning, name) => {
		await go(kim, '/');
		await nav(kim).getByRole('button', { name: 'Create' }).click();
		const compose = kim.getByRole('dialog', { name: 'New gallery' });
		await compose.locator('input[type="file"]').setInputFiles(await photo(kim, `${title}.jpg`));
		await compose.getByRole('textbox', { name: 'Title' }).fill(title);
		if (warning) {
			await compose.getByRole('combobox', { name: 'Content warning' }).click();
			await kim.getByRole('option', { name: warning }).click();
			await shots(kim, name);
			await kim.keyboard.press('Escape');
			await expect(compose).toBeVisible();
		}
		await compose.getByRole('button', { name: 'Post', exact: true }).click();
		await expect(compose).toBeHidden({ timeout: 30_000 });
		const [gallery] = (await records('kim', 'social.grain.gallery')).filter(
			(r) => r.value.title === title
		);
		const rkey = gallery.uri.split('/').pop();
		return {
			gallery,
			link: (page) => page.getByRole('main').locator(`a[href$="/gallery/${rkey}"]`)
		};
	};
	const plain = await post('Harbour at noon');
	const adult = await post(
		'Figure study',
		'Adult (explicit sexual content)',
		'filters-01-new-gallery-warning'
	);
	expect(adult.gallery.value.labels?.values).toEqual([{ val: 'porn' }]);
	expect(plain.gallery.value.labels).toBeUndefined();

	/// That `page`, on kim's profile, shows her plain gallery and `shown`
	/// her adult one: its card, or its card covered (its link drawn only
	/// once shown), named for its label.
	const sees = async (page, shown) => {
		await go(page, '/profile/kim.test');
		await anew(page, (expect) => expect(plain.link(page).first()).toBeVisible());
		const main = page.getByRole('main');
		const card = adult
			.link(page)
			.or(main.getByRole('button', { name: 'Show Adult content' }))
			.or(main.getByRole('group', { name: /^Content warning: Adult content/i }));
		if (shown) await expect(card.first()).toBeVisible();
		else await expect(card).toHaveCount(0);
	};
	// Hers, she sees; signed out, it is left out, and opened by its link,
	// locked: no Show, and how to see it.
	await sees(kim, true);
	const out = await browse(browser);
	await sees(out, false);
	const opened = `/profile/kim.test/gallery/${adult.gallery.uri.split('/').pop()}`;
	await go(out, opened);
	const signIn = out.getByText('Sign in and turn on adult content to see this.');
	await anew(out, (expect) => expect(signIn.first()).toBeVisible());
	await expect(out.getByRole('button', { name: /^Show/ })).toHaveCount(0);
	await shots(out, 'filters-04-locked-signed-out');

	// lee, with adult content off as everyone starts, sees it not either.
	const lee = await signedInAs(browser, 'lee');
	await sees(lee, false);
	await go(lee, opened);
	await anew(lee, (expect) =>
		expect(lee.getByText('Turn on adult content in Settings to see this.').first()).toBeVisible()
	);
	await expect(lee.getByRole('button', { name: /^Show/ })).toHaveCount(0);
	await go(lee, '/settings/moderation');
	const on = lee.getByRole('switch', { name: 'Enable adult content' });
	await anew(lee, (expect) => expect(on).toBeVisible());
	await expect(lee.getByRole('radiogroup', { name: 'Adult content' })).toHaveCount(0);
	await shots(lee, 'filters-02-settings-off');

	// On, once he says he is 18 or older, each label is Hide, Warn or Show;
	// Adult content hides until he sets it to Warn.
	await on.click();
	const question = lee.getByRole('dialog', { name: /^Turn on adult content\?/ });
	await expect(question).toBeVisible();
	await shots(lee, 'filters-05-confirm');
	await question.getByRole('button', { name: "I'm 18 or older", exact: true }).click();
	await expect(question).toBeHidden();
	await eventually(
		() => contentFilters('lee'),
		(kept) => expect(kept).toMatchObject({ adultContent: true })
	);
	await sees(lee, false);
	await go(lee, '/settings/moderation');
	const porn = lee.getByRole('radiogroup', { name: 'Adult content' });
	await anew(lee, (expect) => expect(porn).toBeVisible());
	await porn.getByRole('radio', { name: 'Warn' }).click();
	await eventually(
		() => contentFilters('lee'),
		(kept) => expect(kept).toMatchObject({ adultContent: true, porn: 'warn' })
	);
	await anew(lee, (expect) => expect(porn.getByRole('radio', { name: 'Warn' })).toBeChecked());
	await shots(lee, 'filters-03-settings-on');
	await sees(lee, true);
	await sees(out, false);
	for (const page of [kim, out, lee]) await page.context().close();
});

// My feeds edits one pin at a time against what is saved, not the list the
// tab drew: nell pins Recent in one tab, then unpins Following in another
// drawn before it, and Recent stays pinned.
test('a tab drawn before a pin keeps it when it unpins another', async ({ browser }) => {
	const nell = await signedInAs(browser, 'nell');
	const stale = await nell.context().newPage();
	const main = (page) => page.getByRole('main');
	const buttons = (page, name) => main(page).getByRole('button', { name, exact: true });
	const edited = (page) =>
		page.waitForResponse((r) =>
			r.request().postData()?.includes('social.grain.actor.editPinnedFeeds')
		);
	for (const page of [nell, stale]) {
		await go(page, '/feeds');
		// Nothing pinned: For You and Following, the first with no Move up,
		// the last with no Move down, and Recent to pin.
		await expect(buttons(page, 'Unpin')).toHaveCount(2);
		await expect(buttons(page, 'Move up')).toHaveCount(1);
		await expect(buttons(page, 'Move down')).toHaveCount(1);
		await expect(buttons(page, 'Pin')).toHaveCount(1);
	}
	let done = edited(nell);
	await buttons(nell, 'Pin').click();
	expect((await done).ok()).toBe(true);
	// For You, Following and Recent pinned; Grain's six others to pin.
	await anew(nell, async (expect) => {
		await expect(buttons(nell, 'Unpin')).toHaveCount(3);
		await expect(buttons(nell, 'Pin')).toHaveCount(6);
	});
	// The other tab still draws For You and Following alone: its Unpin of
	// Following leaves Recent, which it never drew.
	done = edited(stale);
	await buttons(stale, 'Unpin').nth(1).click();
	expect((await done).ok()).toBe(true);
	await anew(stale, async (expect) => {
		await expect(buttons(stale, 'Unpin')).toHaveCount(2);
		await expect(buttons(stale, 'Pin')).toHaveCount(7);
		await expect(main(stale).getByText('Recent', { exact: true }).first()).toBeVisible();
	});
	await nell.context().close();
});

// Signing out revokes the session at HUD: the cookie the browser held,
// were it kept, signs in no one. dave's alone, as it ends the session
// every browser of his shares.
test('signing out', async ({ browser }) => {
	const dave = await signedInAs(browser, 'dave');
	await go(dave, '/');
	const [held] = (await dave.context().cookies()).filter((c) => c.name === '__Host-grain-session');
	expect(held).toBeTruthy();
	await nav(dave).getByRole('button', { name: 'Sign out' }).click();
	await expect(nav(dave).getByRole('link', { name: 'Sign in' })).toBeVisible();
	const cookies = await dave.context().cookies();
	expect(cookies.filter((c) => c.name === '__Host-grain-session')).toEqual([]);
	await dave.context().addCookies([held]);
	await go(dave, '/notifications');
	await expect(dave.getByRole('main').getByText('Sign in to see this.')).toBeVisible();
	await dave.context().close();
});
