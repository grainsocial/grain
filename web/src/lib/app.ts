// Where @hud/shell reaches this server for Grain (`HOST`): /api/mcp and
// /api/upload carry the pages' calls to HUD as the account in use,
// /auth/signin is Grain's own sign-in screen (signed in, adding another
// account), /auth/signout ends the account in use's session, and /auth/use
// switches to another of the browser's accounts. The app itself, read in
// the page's language, comes with the layout's data (server/app.ts).

import type { Host } from '@hud/shell';

/** Where the shell reaches this server. */
export const HOST: Host = {
	endpoints: { mcp: '/api/mcp', upload: '/api/upload' },
	signIn: '/auth/signin',
	signOut: '/auth/signout',
	use: '/auth/use'
};
