import type { App as HudApp, Here } from '@hud/shell';
import type { Hud } from '@hud/shell/server';

declare global {
	namespace App {
		interface Locals {
			/** The request's way to HUD, as its session cookie's account where it names one. */
			hud: Hud;
			/** Grain's app file read in the language the page is drawn in (server/app.ts). */
			app: HudApp;
			/** The language the page is drawn in (lang.ts's `drawn`): the app file's, HUD's views' and HUD's own words'. */
			lang: string;
			/** The account's own scheme, as its cookie or the layout's load read it: drawn from the first paint. */
			scheme: 'light' | 'dark' | null;
			/** The page's status, where it is not 200: a URL no route has, HUD unreachable. */
			status?: number;
		}
		interface PageState {
			/** Where the app is, as a history entry: its tab and that tab's stack. */
			here?: Here;
		}
	}
}

export {};
