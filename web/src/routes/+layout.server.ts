import { PUBLIC_ORIGIN } from '$app/env/private';
import { frameData } from '@hud/shell/server';

/**
 * What every page knows: its language and Grain's app file read in it
 * (server/app.ts), so the browser hydrates the app the server drew, HUD's own words in the same language,
 * whether it is drawn for an account, the server's
 * now (its times are drawn from it, so the browser draws them the same as
 * it hydrates), the app's public origin, and, signed in, each tab's badge
 * count, streamed after the page, the account's picture, read for the page
 * so the frame draws it from the first paint, and the browser's accounts,
 * for Settings' list of them (@hud/shell's `frameData`). The account's
 * own scheme is read once and kept in its cookie, so every page after is
 * drawn in it from the first paint.
 */
export const load = async ({ locals }) => {
	const { hud, app, lang } = locals;
	const signedIn = hud.session !== null;
	const read = await frameData(app, hud, signedIn, !hud.schemeKept);
	if (read.scheme !== undefined) {
		locals.scheme = read.scheme;
		hud.keepScheme(read.scheme);
	}
	return {
		app,
		lang,
		signedIn,
		now: Date.now(),
		origin: PUBLIC_ORIGIN,
		counts: read.counts,
		picture: read.picture,
		accounts: read.accounts
	};
};
