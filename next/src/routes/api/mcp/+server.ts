import { APP } from '#lib/app.ts';

/** The browser's calls of HUD's tools, `{name, args}`, made as the account in use (@hud/shell's `Hud.mcp`): JSON only, and only from this origin. */
export const POST = ({ request, url, locals }) => locals.hud.mcp(request, url, APP);
