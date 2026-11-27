// Grain's sessions at HUD, as @hud/shell's `Sessions` keeps them: signed
// in as an MCP client of HUD (a backend for frontend), each browser's
// accounts sealed in its `__Host-grain-session` cookie, and each request's
// way to HUD (`Hud`) as the account in use, which the hooks make
// (`event.locals.hud`) and the endpoints under /auth and /api answer
// through. All of it is the shell's; this is Grain's part: where HUD is,
// the app's origin and name, and the secret its cookies are sealed with
// (the salt the one they have always been sealed with, so no one is
// signed out by the move).

import { HUD_INTERNAL_URL, PUBLIC_ORIGIN, SESSION_SECRET } from '$app/env/private';
import { Sessions } from '@hud/shell/server';

export const SESSIONS = new Sessions({
	hud: HUD_INTERNAL_URL,
	origin: PUBLIC_ORIGIN,
	name: 'Grain',
	callback: '/auth/callback',
	logo: '/icon-512.png',
	secret: SESSION_SECRET,
	salt: 'grain-next',
	prefix: 'grain'
});
