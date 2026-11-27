import { forgetOld } from '#lib/server/old-session.ts';

/** HUD's sign-in come back: the account added to the browser's and put in use, and the browser sent back where it signed in from (@hud/shell's `Hud.callback`); the accounts signed in to here taken out of grain-serve's old cookies, so they are suggested no more (server/old-session.ts). */
export const GET = async ({ url, locals, cookies }) => {
	const res = await locals.hud.callback(url);
	forgetOld(cookies, locals.hud.signedIn);
	return res;
};
