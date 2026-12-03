// Carries grain-serve's web sessions into sign-in suggestions after the
// switch, when grain.social became this app on 2026-12-01; remove on
// 2027-03-01, 90 days after, when the last old cookie has lapsed
// (AGENTS.md, "The web and the iOS and Android apps").
//
// Until the switch, grain-serve answered grain.social's pages and kept who
// a browser was logged in as in two cookies of its own, each lasting 90
// days from when it was written (crates/grain-serve/src/login.rs):
// `grain_session`, a token naming the account in use, and `grain_accounts`,
// the browser's other accounts' tokens, `~` between, the one used last
// first. Each token is a JWT grain-serve signed, its payload
// `{kind: "web", did, iat, exp}`, `exp` in seconds.
//
// After the switch nothing writes them again, but a browser still sends
// them: the sign-in screen suggests the accounts they name, by DID
// (`oldAccounts`, @hud/shell's `Hud.suggested`), and once one signs in here
// it is taken out of them, a cookie left naming no one deleted
// (`forgetOld`), so it is not suggested again. The tokens are read, never
// verified: they only say whom to suggest, and signing in still goes
// through the account's own server. No token is past its `exp` by switch
// + 90 days, and this reads none that is.

import type { Cookies } from '@sveltejs/kit';

/** grain-serve's cookie of the account in use. */
export const SESSION = 'grain_session';
/** grain-serve's cookie of the browser's other accounts. */
export const ACCOUNTS = 'grain_accounts';
/** What the sign-in screen says above the accounts it suggests. */
export const WELCOME = 'Welcome back. Sign in to continue.';

/** A token's account and when it lapses (ms), as grain-serve signed it: a web session's JWT whose DID is well formed, not yet past its `exp`; else null. */
function tokenOf(token: string, now: number): { did: string; until: number } | null {
	const payload = token.split('.')[1];
	if (!payload) return null;
	try {
		const claims = JSON.parse(Buffer.from(payload, 'base64url').toString('utf8')) as {
			kind?: unknown;
			did?: unknown;
			exp?: unknown;
		} | null;
		if (
			claims?.kind !== 'web' ||
			typeof claims.did !== 'string' ||
			!/^did:[a-z]+:[A-Za-z0-9._:%-]+$/.test(claims.did)
		)
			return null;
		const until = typeof claims.exp === 'number' ? claims.exp * 1000 : 0;
		return until > now ? { did: claims.did, until } : null;
	} catch {
		return null;
	}
}

/** The accounts grain-serve's cookies name, for the sign-in screen to suggest: the one in use, then the others, the one used last first; each once, those whose tokens have lapsed left out. */
export function oldAccounts(cookies: Pick<Cookies, 'get'>, now = Date.now()): string[] {
	const tokens = [SESSION, ACCOUNTS].flatMap((name) => (cookies.get(name) ?? '').split('~'));
	return [
		...new Set(tokens.map((token) => tokenOf(token, now)?.did).filter((did) => did !== undefined))
	];
}

/**
 * The accounts signed in to here (`dids`, @hud/shell's `Hud.signedIn`)
 * taken out of grain-serve's cookies, and with them any token lapsed or
 * not grain-serve's: each cookie changed written again with what is
 * left, until the last of its tokens lapses, as grain-serve wrote it
 * (HttpOnly, SameSite=Lax, at /); one left naming no one deleted.
 */
export function forgetOld(
	cookies: Pick<Cookies, 'get' | 'set' | 'delete'>,
	dids: string[],
	now = Date.now()
) {
	for (const name of [SESSION, ACCOUNTS]) {
		const value = cookies.get(name);
		if (value === undefined) continue;
		const tokens = value.split('~').filter((token) => token !== '');
		const kept = tokens.flatMap((token) => {
			const found = tokenOf(token, now);
			return found && !dids.includes(found.did) ? [{ token, until: found.until }] : [];
		});
		if (kept.length === 0) cookies.delete(name, { path: '/' });
		else if (kept.length !== tokens.length) {
			const maxAge = Math.ceil((Math.max(...kept.map((k) => k.until)) - now) / 1000);
			cookies.set(name, kept.map((k) => k.token).join('~'), {
				path: '/',
				httpOnly: true,
				sameSite: 'lax',
				maxAge
			});
		}
	}
}
