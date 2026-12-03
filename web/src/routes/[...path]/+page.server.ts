import { redirect } from '@sveltejs/kit';
import { screenAt } from '@hud/shell/server';
import { APP } from '#lib/app.ts';

/** A profile's path with the `@` people write a handle with (`/profile/@alice.test/…`), as `@` or `%40`. */
const AT = /^\/profile\/(?:@|%40)/i;

/** The screen the URL names, answered by HUD for the page to draw (@hud/shell's `screenAt`). */
export const load = async ({ url, locals }) => {
	// The page without the `@`: a route's `{actor}` goes into AT URIs as the URL has it (`at://{actor}/social.grain.gallery/{rkey}`), where an `@` names no account.
	if (AT.test(url.pathname)) redirect(308, url.pathname.replace(AT, '/profile/') + url.search);
	const { screen, under, status } = await screenAt(
		APP,
		url,
		locals.hud,
		locals.hud.session !== null
	);
	if (status !== 200) locals.status = status;
	return { screen, under };
};
