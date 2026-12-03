// `npm run unit` in web/ (the web check runs it).
import { strict as assert } from 'node:assert';
import { test } from 'node:test';
import { ACCOUNTS, forgetOld, oldAccounts, SESSION } from './old-session.ts';

const NOW = Date.UTC(2027, 0, 1);
const DAY = 86_400;
const ALICE = 'did:plc:aaaaaaaaaaaaaaaaaaaaaaaa';
const BOB = 'did:web:bob.test';
const CAROL = 'did:plc:cccccccccccccccccccccccc';

/** A token as grain-serve signs a browser's session: a JWT of `{kind: "web", did, iat, exp}` (its signature never checked here). */
const token = (did: string, days = 30, kind = 'web') =>
	`eyJ0eXAiOiJKV1QiLCJhbGciOiJFUzI1NiJ9.${Buffer.from(JSON.stringify({ kind, did, iat: NOW * 1000, exp: NOW / 1000 + days * DAY })).toString('base64url')}.c2ln`;

/** A browser's cookies, as SvelteKit's are read, set and deleted, each set or delete kept. */
const jar = (start: Record<string, string>) => {
	const all = new Map(Object.entries(start));
	const wrote: { name: string; value: string | null; opts?: object }[] = [];
	return {
		all,
		wrote,
		get: (name: string) => all.get(name),
		set: (name: string, value: string, opts?: object) => {
			all.set(name, value);
			wrote.push({ name, value, opts });
		},
		delete: (name: string, opts?: object) => {
			all.delete(name);
			wrote.push({ name, value: null, opts });
		}
	};
};

test("the accounts grain-serve's cookies name: the one in use, then the others in order, each once", () => {
	const cookies = jar({
		[SESSION]: token(BOB),
		[ACCOUNTS]: [token(ALICE), token(BOB), token(CAROL)].join('~')
	});
	assert.deepEqual(oldAccounts(cookies, NOW), [BOB, ALICE, CAROL]);
	assert.deepEqual(oldAccounts(jar({ [ACCOUNTS]: token(ALICE) }), NOW), [ALICE]);
	assert.deepEqual(oldAccounts(jar({}), NOW), []);
});

test("a token lapsed, not a web session's, naming no DID, or not a JWT at all names no one", () => {
	const bad = [
		token(ALICE, -1),
		token(BOB, 30, 'app'),
		token('alice.test'),
		'not-a-jwt',
		'a.!!!.c',
		`x.${Buffer.from('[1]').toString('base64url')}.y`,
		`x.${Buffer.from(JSON.stringify({ kind: 'web', did: ALICE })).toString('base64url')}.y`,
		''
	];
	assert.deepEqual(
		oldAccounts(jar({ [SESSION]: bad.join('~'), [ACCOUNTS]: `~~${token(CAROL)}~` }), NOW),
		[CAROL]
	);
});

test('an account signed in to here is taken out of both cookies, the rest kept until the last of them lapses', () => {
	const cookies = jar({
		[SESSION]: token(ALICE),
		[ACCOUNTS]: [token(BOB, 10), token(ALICE), token(CAROL, 60)].join('~')
	});
	forgetOld(cookies, [ALICE], NOW);
	assert.equal(cookies.all.has(SESSION), false);
	assert.equal(cookies.all.get(ACCOUNTS), [token(BOB, 10), token(CAROL, 60)].join('~'));
	assert.deepEqual(cookies.wrote, [
		{ name: SESSION, value: null, opts: { path: '/' } },
		{
			name: ACCOUNTS,
			value: [token(BOB, 10), token(CAROL, 60)].join('~'),
			opts: { path: '/', httpOnly: true, sameSite: 'lax', maxAge: 60 * DAY }
		}
	]);
	// Bob is still suggested.
	assert.deepEqual(oldAccounts(cookies, NOW), [BOB, CAROL]);
});

test('a cookie left naming no one is deleted, one naming none signed in to is left as it is, and no cookie is none written', () => {
	const cookies = jar({
		[SESSION]: token(BOB),
		[ACCOUNTS]: [token(ALICE), token(CAROL, -1), 'junk'].join('~')
	});
	forgetOld(cookies, [ALICE], NOW);
	assert.equal(cookies.all.get(SESSION), token(BOB));
	assert.equal(cookies.all.has(ACCOUNTS), false);
	assert.deepEqual(
		cookies.wrote.map((w) => w.name),
		[ACCOUNTS]
	);
	const untouched = jar({ [SESSION]: token(BOB), [ACCOUNTS]: token(CAROL) });
	forgetOld(untouched, [ALICE], NOW);
	assert.deepEqual(untouched.wrote, []);
	const none = jar({});
	forgetOld(none, [ALICE], NOW);
	assert.deepEqual(none.wrote, []);
});

test('signed in to every account the cookies name, both are deleted and none is suggested', () => {
	const cookies = jar({ [SESSION]: token(ALICE), [ACCOUNTS]: token(BOB) });
	forgetOld(cookies, [BOB, ALICE], NOW);
	assert.equal(cookies.all.size, 0);
	assert.deepEqual(oldAccounts(cookies, NOW), []);
});
