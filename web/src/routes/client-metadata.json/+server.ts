import { json } from '@sveltejs/kit';
import { SESSIONS } from '#lib/server/hud.ts';

/** The app as an OAuth client of HUD: its client ID metadata document, which HUD fetches for the client ID that is its URL. */
export const GET = () =>
	json(SESSIONS.clientMetadata(), { headers: { 'cache-control': 'public, max-age=3600' } });
