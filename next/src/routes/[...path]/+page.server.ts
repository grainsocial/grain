import { screenAt } from '@hud/shell/server';
import { APP } from '#lib/app.ts';

/** The screen the URL names, answered by HUD for the page to draw (@hud/shell's `screenAt`). */
export const load = async ({ url, locals }) => {
	const { screen, under, status } = await screenAt(APP, url, locals.hud, locals.hud.session !== null);
	if (status !== 200) locals.status = status;
	return { screen, under };
};
