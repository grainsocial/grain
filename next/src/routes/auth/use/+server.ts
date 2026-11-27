/** Switch to another of the browser's accounts, `{did}` (@hud/shell's `Hud.use`). Only from this origin, and only to an account this browser signed in to. */
export const POST = ({ request, url, locals }) => locals.hud.use(request, url);
