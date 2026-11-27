import { Hud } from '@hud/shell/server';
import { SESSIONS } from '#lib/server/hud.ts';
import { index } from '#lib/server/sitemap.ts';

/** The sitemap index robots.txt names, as grain.social's: its files are /sitemap/<kind>-<page>.xml (#lib/server/sitemap.ts). */
export const GET = ({ cookies }) => index(new Hud(SESSIONS, cookies, null, false));
