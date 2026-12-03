import { fail, redirect } from '@sveltejs/kit';
import { signInScreen } from '@hud/shell/server';
import { APP } from '#lib/app.ts';
import { oldAccounts, WELCOME } from '#lib/server/old-session.ts';

/** Grain's own sign-in screen (grain.social.json's `signIn`), drawn in the frame; signed in already, it adds another account (@hud/shell's `signInScreen`). It suggests the accounts grain-serve's old cookies name (server/old-session.ts, @hud/shell's `Hud.suggested`). */
export const load = async ({ url, locals, cookies }) => ({
	screen: signInScreen(
		url,
		null,
		await locals.hud.suggested(APP, { dids: oldAccounts(cookies), note: WELCOME })
	)
});

export const actions = {
	/** Its form: on to the account's server, its handle (or a suggested account's DID) the login hint, or a new account at HUD's sign-up PDS; else the screen again, saying why (@hud/shell's `Hud.signIn`). */
	default: async ({ request, url, locals }) => {
		const went = await locals.hud.signIn(request, url);
		if ('to' in went) redirect(303, went.to, { external: true });
		return fail(400, went);
	}
};
