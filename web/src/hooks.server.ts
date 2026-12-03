import type { Handle, ServerInit } from '@sveltejs/kit/hooks';
import { dev } from '$app/env';
import { SESSION_SECRET } from '$app/env/private';
import { lookHead } from '@hud/shell/server';
import { APP } from '#lib/app.ts';
import { SESSIONS } from '#lib/server/hud.ts';

/** The app's look, in the page's head after SvelteKit's (app.html's `%grain.look%`), as @hud/shell's `lookHead` writes it. */
const LOOK = lookHead(APP);

/** The server refuses to start without the secret its cookies are sealed with (server/hud.ts), but under `vite dev`. */
export const init: ServerInit = () => {
	if (!SESSION_SECRET && !dev)
		throw new Error('SESSION_SECRET must be set: it seals the session cookies.');
};

/** What a public page is kept for at the edge: briefly, and served stale while it is drawn again. */
const PUBLIC = 'public, max-age=0, s-maxage=30, stale-while-revalidate=300';

export const handle: Handle = async ({ event, resolve }) => {
	// The browser's accounts, the one in use refreshed where it lapses soon (@hud/shell's `Sessions.request`).
	const hud = await SESSIONS.request(event.cookies);
	event.locals.hud = hud;
	// The account's own scheme: read only beside a session, so it alone never changes a page anyone else is sent.
	event.locals.scheme = hud.scheme;

	const res = await resolve(event, {
		transformPageChunk: ({ html }) => {
			const scheme = event.locals.scheme;
			return html
				.replace('%grain.look%', LOOK)
				.replace(
					'<html lang="en">',
					scheme ? `<html lang="en" style="color-scheme: ${scheme}">` : '<html lang="en">'
				);
		}
	});

	// A page is the same for everyone signed out, and kept at the edge a
	// moment (its data, `__data.json`, too); one drawn for an account, or
	// asked with a session cookie, is theirs alone and never kept. The
	// edge (Cloudflare) passes a request with the session cookie by, as
	// it does not read Vary.
	// A page's own status (its data, `__data.json`, is always the data's).
	const status = (!event.isDataRequest && event.locals.status) || res.status;
	const page = event.route.id === '/[...path]';
	const headers = new Headers(res.headers);
	if (hud.asked || hud.session) headers.set('cache-control', 'private, no-store');
	else if (page && event.request.method === 'GET')
		headers.set('cache-control', status === 200 || status === 404 ? PUBLIC : 'no-store');
	if (page) headers.append('vary', 'Cookie');
	headers.set('x-content-type-options', 'nosniff');
	headers.set('referrer-policy', 'strict-origin-when-cross-origin');
	return new Response(res.body, {
		status,
		statusText: status === res.status ? res.statusText : undefined,
		headers
	});
};
