// The sitemaps, as grain.social's (main's web/src/routes/sitemap*) are laid
// out, so the switch changes no URL a search engine knows: /sitemap.xml, an
// index of /sitemap/pages-0.xml and a file for each page of each kind
// grain-serve's social.grain.server.getSitemap lists (every profile and
// gallery, each with its lastmod), read through HUD as no one, as its
// `query` tool answers it. pages-0 is the app's public pages: each tab's
// root a guest may see, the app's own pages (its terms, its policies) and
// what the newest galleries link to by the app's routes (their places,
// cameras and hashtags). Each is made at most once an hour.

import { PUBLIC_ORIGIN } from '$app/env/private';
import { Names, pathOf, routesOf, tabCall, tabPath } from '@hud/shell';
import type { Hud } from '@hud/shell/server';
import type { Call } from '@hud/shared/result';
import { APP } from '#lib/server/app.ts';

/** The kinds getSitemap pages, each a file per page. */
export const KINDS = ['profiles', 'galleries'] as const;
export type Kind = (typeof KINDS)[number];

/** How long a sitemap is kept, here and at the edge. */
const KEPT = 3600;
/** How many of the newest galleries pages-0 reads for the pages they link to, by the home feed's guest call. */
const NEWEST = 100;
/** Pages a guest reaches that are kept out of search (noindex, and robots.txt's Disallow). */
const UNLISTED = ['/search'];

type Entry = { path: string; lastmod?: string };
type Page = { entries: Entry[]; pageCount: number };

const kept = new Map<string, { at: number; made: Promise<unknown> }>();

/** What `make` makes for `key`, made again an hour after it was; a failure is not kept. */
function once<T>(key: string, make: () => Promise<T>): Promise<T> {
	const had = kept.get(key);
	if (had && Date.now() - had.at < KEPT * 1000) return had.made as Promise<T>;
	const made = make();
	kept.set(key, { at: Date.now(), made });
	made.catch(() => kept.delete(key));
	return made;
}

/** A page of a kind, as grain-serve's getSitemap answers it through HUD (`hud`, as no one). */
export function kindPage(hud: Hud, kind: Kind, page: number): Promise<Page> {
	return once(`${kind}-${page}`, async () => {
		const result = await hud.call('query', {
			method: 'social.grain.server.getSitemap',
			service: 'did:web:grain.social#grain_appview',
			params: { kind, page }
		});
		const content = result.structuredContent;
		const answer =
			!result.isError && typeof content === 'object' && content !== null && 'response' in content
				? (content.response as Page)
				: null;
		if (!answer || !Array.isArray(answer.entries))
			throw new Error(`getSitemap ${kind}-${page}: ${JSON.stringify(result.content)}`);
		return answer;
	});
}

/** Every call a resolved tree opens, wherever in it (`open.call`). */
function opens(node: unknown, into: Call[] = [], depth = 0): Call[] {
	if (depth > 64 || typeof node !== 'object' || node === null) return into;
	const open = (node as { open?: { call?: Call } }).open;
	if (open?.call && typeof open.call.name === 'string' && typeof open.call.args === 'object')
		into.push(open.call);
	for (const child of Object.values(node)) opens(child, into, depth + 1);
	return into;
}

/** The app's public pages but profiles and galleries, which their kinds list, as HUD (`hud`, as no one) answers their screens. */
export function pages(hud: Hud): Promise<Entry[]> {
	return once('pages-0', async () => {
		const names = new Names();
		const paths = new Set<string>([
			'/',
			'/explore',
			'/groups',
			'/cameras',
			'/locations',
			...(APP.pages ?? []).map((page) => page.path)
		]);
		const roots = APP.tabs.flatMap((tab) => {
			const call = tabCall(tab, false);
			if (!call) return [];
			paths.add(tabPath(APP, tab, names));
			const params = (call.args.params ?? {}) as Record<string, unknown>;
			return [
				call.args.method === 'social.grain.feed.getFeed'
					? { ...call, args: { ...call.args, params: { ...params, limit: NEWEST } } }
					: call
			];
		});
		const results = await Promise.all(
			roots.map((call) => hud.call(call.name, call.args).catch(() => null))
		);
		for (const result of results) {
			if (!result || result.isError) continue;
			names.learn(result.structuredContent);
			for (const call of opens(result._meta?.ui)) {
				const path = pathOf(call, routesOf(APP), names);
				if (path) paths.add(path);
			}
		}
		return [...paths]
			.filter(
				(path) =>
					!path.startsWith('/profile/') &&
					!UNLISTED.some((unlisted) => path === unlisted || path.startsWith(`${unlisted}?`))
			)
			.map((path) => ({ path }));
	});
}

const escape = (text: string) =>
	text
		.replaceAll('&', '&amp;')
		.replaceAll('<', '&lt;')
		.replaceAll('>', '&gt;')
		.replaceAll('"', '&quot;')
		.replaceAll("'", '&apos;');

/** A sitemap file's answer, kept at the edge as long as here. */
function xml(body: string): Response {
	return new Response(`<?xml version="1.0" encoding="UTF-8"?>\n${body}\n`, {
		headers: {
			'content-type': 'application/xml; charset=utf-8',
			'cache-control': `public, max-age=0, s-maxage=${KEPT}`
		}
	});
}

/** The index: pages-0, then a file for each page of each kind, as HUD (`hud`, as no one) counts them. */
export async function index(hud: Hud): Promise<Response> {
	const counts = await Promise.all(KINDS.map((kind) => kindPage(hud, kind, 0)));
	const files = [
		'pages-0',
		...KINDS.flatMap((kind, i) =>
			Array.from({ length: counts[i].pageCount }, (_, page) => `${kind}-${page}`)
		)
	];
	return xml(
		`<sitemapindex xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">\n${files.map((file) => `  <sitemap><loc>${PUBLIC_ORIGIN}/sitemap/${file}.xml</loc></sitemap>`).join('\n')}\n</sitemapindex>`
	);
}

/** A file of the index: its URLs, each path encoded as a URL's, with its lastmod where it has one. */
export function urlset(entries: Entry[]): Response {
	const urls = entries.map(
		(e) =>
			`  <url><loc>${escape(PUBLIC_ORIGIN + e.path)}</loc>${e.lastmod ? `<lastmod>${escape(e.lastmod)}</lastmod>` : ''}</url>`
	);
	return xml(
		`<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">\n${urls.join('\n')}\n</urlset>`
	);
}
