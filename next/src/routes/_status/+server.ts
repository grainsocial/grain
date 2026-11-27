import { json } from '@sveltejs/kit';
import { GRAIN_COMMIT, HUD_INTERNAL_URL } from '$app/env/private';
import pkg from '../../../package.json' with { type: 'json' };

/** When this server started, for `uptimeSeconds`. */
const STARTED = Date.now();

/** How long HUD has to answer its `/_health`. */
const WAIT = 2000;

/** Whether HUD, which draws every page, answers; or why not. */
async function hud(): Promise<{ ok: boolean; error: string | null }> {
	try {
		const res = await fetch(`${HUD_INTERNAL_URL}/_health`, { signal: AbortSignal.timeout(WAIT) });
		return res.ok ? { ok: true, error: null } : { ok: false, error: `HUD answered ${res.status}` };
	} catch (e) {
		return { ok: false, error: `HUD: ${e instanceof Error ? e.message : String(e)}` };
	}
}

/**
 * The server's health, in grain-serve's `/_status` shape (`ok`, `problems`,
 * `version`, `commit`, `uptimeSeconds`), what grain.social's monitor and
 * hetzner-infra's cutover script read: 200 while HUD answers, else 503,
 * never cached. Its part is `hud`, as grain-serve's are its feeds, index
 * and disk, which grain-serve's own `/_status` still tells of.
 */
export const GET = async () => {
	const at = await hud();
	const problems = at.ok ? [] : [at.error];
	return json(
		{
			ok: at.ok,
			problems,
			version: pkg.version,
			commit: GRAIN_COMMIT,
			uptimeSeconds: Math.floor((Date.now() - STARTED) / 1000),
			hud: at
		},
		{ status: at.ok ? 200 : 503, headers: { 'cache-control': 'no-store' } }
	);
};
