import { redirect } from '@sveltejs/kit';

/** Asked for whatever a page names as its icon (by crawlers, old browsers, HUD's own pages): the app's. */
export const GET = () => redirect(308, '/favicon.png');
