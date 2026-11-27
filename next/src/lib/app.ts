// Grain as @hud/shell draws it: its app file (next/grain.social.json, the
// same HUD checks as it loads it through HUD_APPS: its tabs, routes, look,
// head, frame and sign-in screen), and where this server takes the pages'
// calls and sessions (`HOST`): /api/mcp and /api/upload carry them to HUD
// as the account in use, /auth/signin is Grain's own sign-in screen (signed
// in, adding another account), /auth/signout ends the account in use's
// session, and /auth/use switches to another of the browser's accounts.

import type { App, Host } from '@hud/shell';
import file from '../../grain.social.json';

/** The app this server draws. */
export const APP = file as unknown as App;

/** Where the shell reaches this server. */
export const HOST: Host = {
	endpoints: { mcp: '/api/mcp', upload: '/api/upload' },
	signIn: '/auth/signin',
	signOut: '/auth/signout',
	use: '/auth/use'
};
