import { error } from '@sveltejs/kit';
import { Hud } from '@hud/shell/server';
import { SESSIONS } from '#lib/server/hud.ts';
import { KINDS, kindPage, pages, urlset, type Kind } from '#lib/server/sitemap.ts';

/** A file of the sitemap index, at grain.social's paths: pages-0, the app's public pages; profiles-<n> and galleries-<n>, getSitemap's pages of them. Any other is not found, by page 0's `pageCount` (read and kept for the index anyway) before any other page is read, so a page past the end never reaches HUD nor is kept. */
export const GET = async ({ params, cookies }) => {
	if (!/^(0|[1-9]\d*)$/.test(params.page)) error(404, 'Not found');
	const page = Number(params.page);
	const hud = new Hud(SESSIONS, cookies, null, false);
	if (params.kind === 'pages') {
		if (page !== 0) error(404, 'Not found');
		return urlset(await pages(hud));
	}
	if (!(KINDS as readonly string[]).includes(params.kind)) error(404, 'Not found');
	const kind = params.kind as Kind;
	if (page >= (await kindPage(hud, kind, 0)).pageCount) error(404, 'Not found');
	const answer = await kindPage(hud, kind, page);
	return urlset(answer.entries.map((entry) => ({ ...entry, path: encodeURI(entry.path) })));
};
