/** Sign out of the account in use: its session revoked at HUD, the browser's next account in use after, if any (@hud/shell's `Hud.signOut`). Only from this origin. */
export const POST = ({ request, url, locals }) => locals.hud.signOut(request, url);
