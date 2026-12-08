// Grain's app file (web/grain.social.json) in each language of Grain's
// words. Each text of it a person reads (a tab's label, the sign-in
// screen's lines, a page's title, a footer link's label…) is a word of
// Grain's, `{"$w": key}`, from `web/words/grain.social/<lang>.json`,
// bundled here, which @hud/shell's `appIn` reads as HUD reads it: that
// language's, else its primary language's, else `en`'s. hooks.server.ts
// picks the app for each request's language (`locals.app`), which the
// server draws the page with and hands the page beside its screen, so the
// browser hydrates the same app.

import { appIn, type App, type Words } from '@hud/shell';
import file from '../../../grain.social.json';

/** Grain's words by language, each file named for its language. */
const WORDS: Record<string, Words> = Object.fromEntries(
	Object.entries(
		import.meta.glob<Words>('../../../words/grain.social/*.json', {
			eager: true,
			import: 'default'
		})
	).map(([path, words]) => [path.slice(path.lastIndexOf('/') + 1, -'.json'.length), words])
);

/** The languages of Grain's words, which HUD draws its views in. */
export const LANGS = Object.keys(WORDS);

/** The app read in each language of its words, once. */
const APPS = new Map(LANGS.map((lang) => [lang, appIn(file, lang, WORDS)]));

/** The app in `en`: for what reads none of its text (its look, the sitemap's paths). */
export const APP = APPS.get('en')!;

/** The app in `lang`, one of `LANGS` (lang.ts's `drawn`), else in `en`. */
export const appFor = (lang: string): App => APPS.get(lang) ?? APP;
