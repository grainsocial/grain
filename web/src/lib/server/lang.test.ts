// `npm run unit` in web/ (the web check runs it).
import { strict as assert } from 'node:assert';
import { test } from 'node:test';
import { drawn, english } from './lang.ts';

const LANGS = ['en', 'fr', 'pt', 'pt-BR'];

test('a page is drawn in the highest-weighted language, its primary one, else en', () => {
	assert.equal(drawn('fr-CA,fr;q=0.9,en;q=0.8', LANGS), 'fr');
	assert.equal(drawn('pt-BR', LANGS), 'pt-BR');
	assert.equal(drawn('pt-PT', LANGS), 'pt');
	assert.equal(drawn('en;q=0.5,fr', LANGS), 'fr');
	assert.equal(drawn('de-DE,de;q=0.9,fr;q=0.8', LANGS), 'en');
	assert.equal(drawn('*,fr;q=0', LANGS), 'en');
	assert.equal(drawn(null, LANGS), 'en');
	assert.equal(drawn('fr', []), 'en');
});

test('a page is kept for everyone only where no language Grain has words in could draw it', () => {
	assert.equal(english(null, LANGS), true);
	assert.equal(english('en-US,en;q=0.9,de;q=0.8', LANGS), true);
	assert.equal(english('en-US,en;q=0.9,fr;q=0.1', LANGS), false);
	assert.equal(english('PT-br', LANGS), false);
	assert.equal(english('fr', ['en']), true);
});
