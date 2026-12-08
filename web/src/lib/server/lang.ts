// The language HUD draws a page's words in, as Grain's server tells it
// first: HUD takes the request's `Accept-Language` (sent on by
// `Sessions.request`), picks its highest-weighted tag, and draws the
// app's words in that language, else its primary language's (`pt` of
// `pt-BR`), else `en` (HUD's `docs/views.md`, "Which language a tree is
// drawn in"). `langs` are the languages of Grain's words,
// `web/words/grain.social/<lang>.json`.

/** A tag HUD takes: a primary language of 2 or 3 lowercase letters, then subtags of 1 to 8 letters or digits. */
const TAG = /^[a-z]{2,3}(-[a-zA-Z0-9]{1,8})*$/;

/** The language a page asked with `header` is drawn in, as HUD picks it: the first tag of the highest weight, read in Grain's words or `en`. */
export function drawn(header: string | null, langs: readonly string[]): string {
	let best: { tag: string; weight: number } | undefined;
	for (const item of (header ?? '').split(',')) {
		const [tag = '', ...params] = item.split(';').map((p) => p.trim());
		const q = params.find((p) => p.startsWith('q='));
		const weight = q === undefined ? 1 : Number(q.slice(2));
		if (TAG.test(tag) && weight > 0 && (!best || weight > best.weight)) best = { tag, weight };
	}
	if (!best) return 'en';
	const { tag } = best;
	return langs.find((l) => l === tag) ?? langs.find((l) => l === tag.split('-')[0]) ?? 'en';
}

/**
 * Whether a page asked with `header` is surely drawn in `en`, so it may be
 * kept at the edge for everyone: no tag in it names a language Grain has
 * words in but `en`. Wider than `drawn` on purpose: a page another
 * language could be drawn in is never kept, however HUD reads the header.
 */
export function english(header: string | null, langs: readonly string[]): boolean {
	const others = langs.filter((l) => l !== 'en');
	return (header ?? '').split(',').every((item) => {
		const tag = item.split(';')[0].trim().toLowerCase();
		return !others.some((l) => {
			const lang = l.toLowerCase();
			return lang === tag || lang === tag.split('-')[0];
		});
	});
}
