// `npm run unit` in web/ (the web check runs it). Grain's app file read
// as server/app.ts reads it for a request: in the language lang.ts's
// `drawn` picks among Grain's words, by @hud/shell's `appIn`, taken from
// its own file, as the package's entry draws with Svelte, which node
// does not load.
import { strict as assert } from 'node:assert';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { appIn, type Words } from '../../../node_modules/@hud/shell/dist/words.js';
import { drawn } from './lang.ts';

const json = (path: string) => JSON.parse(readFileSync(new URL(path, import.meta.url), 'utf8'));

const FILE = json('../../../grain.social.json');

/** Grain's words: its own `en`, and a French file, as a translator would start one, with a few of the app file's words and none of the rest. */
const WORDS: Record<string, Words> = {
	en: json('../../../words/grain.social/en.json'),
	fr: {
		'shell.tabs.home.label': 'Accueil',
		'shell.tabs.explore.label': { text: 'Explorer', note: 'Un onglet.' },
		'shell.signIn.title': 'Connectez-vous avec votre compte atmosphère'
	}
};

/** The app as the server reads it for a request asking for `accept`. */
const appFor = (accept: string | null) => appIn(FILE, drawn(accept, Object.keys(WORDS)), WORDS);

test('the app reads in the language asked for, each word it lacks in en', () => {
	const app = appFor('fr-CA,fr;q=0.9,en;q=0.8');
	assert.deepEqual(
		app.tabs.map((tab) => tab.label),
		['Accueil', 'Explorer', 'Notifications', 'Messages', 'Profile']
	);
	assert.equal(app.signIn?.title, 'Connectez-vous avec votre compte atmosphère');
	assert.equal(app.signIn?.create?.label, 'Create one');
	// A route names its tab by the same word, so it is under that tab in any language.
	assert.equal(app.routes?.find((route) => route.path === '/feeds/street')?.tab, 'Explorer');
});

test('the app reads in en where no language of its words is asked for', () => {
	for (const accept of [null, 'de-DE,de;q=0.9']) {
		const app = appFor(accept);
		assert.deepEqual(
			app.tabs.map((tab) => tab.label),
			['Home', 'Explore', 'Notifications', 'Messages', 'Profile']
		);
		assert.equal(app.signIn?.title, 'Sign in with your atmosphere account');
		assert.equal(app.frame?.account?.picture?.tab, 'Profile');
		assert.ok(!JSON.stringify(app).includes('"$w"'), 'a word left unread');
	}
});
