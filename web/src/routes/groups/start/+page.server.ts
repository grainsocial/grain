import { fail, redirect } from '@sveltejs/kit';
import { TURNSTILE_SITE_KEY } from '$app/env/private';
import type { Hud } from '@hud/shell/server';
import type { ToolResult } from '@hud/shared/result';

/**
 * Start a group: where the Groups page's Start a group goes. Grain vouches
 * for the account in use to its group host, which then lets them start
 * groups there, once they meet grain-serve's conditions
 * (`social.grain.group.getFounderEligibility`, shown as the page's checks)
 * and pass Cloudflare Turnstile, whose token grain-serve verifies before it
 * signs the admission (`social.grain.group.getFounderAdmission`); then on to
 * the host's page for starting a group, the admission in its address
 * (docs/groups.md, "Starting a group"). Both are asked of grain-serve
 * through HUD, as the account (its `query` tool), as the views ask it.
 */

/** grain-serve, as the views name it. */
const APPVIEW = 'did:web:grain.social#grain_appview';
const ELIGIBILITY = 'social.grain.group.getFounderEligibility';
const ADMISSION = 'social.grain.group.getFounderAdmission';
/** Signing in, coming back here. */
const SIGN_IN = '/auth/signin?back=/groups/start';

/** Where the account stands, as getFounderEligibility answers: `accountAge` `noHistory` for a DID with no PLC history (a did:web), `unknown` where the PLC directory did not say just now. */
export type Eligibility = {
	eligible: boolean;
	oldEnough?: boolean;
	minimumAgeDays?: number;
	accountAge?: string;
	accountCreatedAt?: string;
	labeledSpam?: boolean;
	host?: string;
};

/** What grain-serve answered `method` with, as the account in use, or the words HUD said it failed with (the error's name, as `NotEligible`). */
async function ask(
	hud: Hud,
	method: string,
	params: Record<string, string>
): Promise<{ answer: Record<string, unknown> } | { failed: string }> {
	const result: ToolResult = await hud
		.call('query', { method, service: APPVIEW, params })
		.catch((e: unknown) => ({ isError: true, content: [{ type: 'text', text: String(e) }] }));
	const content = result.structuredContent;
	if (!result.isError && typeof content === 'object' && content !== null && 'response' in content)
		return { answer: content.response as Record<string, unknown> };
	const text = (result.content ?? [])
		.map((c) => (typeof c === 'object' && c !== null && 'text' in c ? String(c.text) : ''))
		.join(' ');
	return { failed: text };
}

export const load = async ({ locals }) => {
	if (!locals.hud.session) redirect(303, SIGN_IN);
	const asked = await ask(locals.hud, ELIGIBILITY, {});
	if ('failed' in asked) return { eligibility: null, siteKey: null };
	return { eligibility: asked.answer as Eligibility, siteKey: TURNSTILE_SITE_KEY };
};

export const actions = {
	/** The page's form: its Turnstile token to grain-serve, which answers where the admission goes, else why not, said on the page again. */
	default: async ({ request, locals }) => {
		if (!locals.hud.session) redirect(303, SIGN_IN);
		const token = (await request.formData()).get('cf-turnstile-response');
		if (typeof token !== 'string' || token === '' || token.length > 2048)
			return fail(400, { error: "Grain couldn't check that you're a person. Try again." });
		const asked = await ask(locals.hud, ADMISSION, { turnstile: token });
		if ('failed' in asked) {
			if (asked.failed.includes('TurnstileRefused'))
				return fail(403, { error: "Grain couldn't check that you're a person. Try again." });
			if (asked.failed.includes('NotEligible'))
				return fail(403, { error: "Grain can't vouch for this account yet." });
			if (asked.failed.includes('AccountAgeUnknown'))
				return fail(503, {
					error: "Grain couldn't check how old your account is just now. Try again in a moment."
				});
			return fail(502, { error: "Grain couldn't send you on just now. Try again in a moment." });
		}
		const url = asked.answer.url;
		if (typeof url !== 'string' || !URL.canParse(url))
			return fail(502, { error: "Grain couldn't send you on just now. Try again in a moment." });
		redirect(303, url, { external: true });
	}
};
