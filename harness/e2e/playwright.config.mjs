// grain.social used as people use it: signed in through the PDS's own
// approval page, writing from its screens, and reading back what they
// wrote, on the screen and in the PDS, through the web's build, HUD and
// grain-serve together, as production runs them.
//
//   just e2e <HUD checkout>    the flows, over the stock PDS
//
// Each run seeds a world of its own (setup.mjs) on free ports, its front on
// 443. Three projects, in turn: `signing in` (signing-in.spec.mjs), alice
// and bob signing in in a world with no galleries yet; then `flows`
// (flows.spec.mjs, and push.spec.mjs's push through the native shell's
// bridge), whose groups run side by side, each in order inside,
// as accounts the others do not write as; then `answered`
// (answered.spec.mjs), whether every call the screens made was answered,
// once all of them have run, passed or not.
//
// Four workers, as groups-e2e's: with two, the private account's flow, the
// longest, began only once the shorter ones ahead of it were through.

import { defineConfig } from '@playwright/test';
import { join } from 'node:path';
import { HOST, root } from './setup.mjs';

export default defineConfig({
	testDir: '.',
	globalSetup: './setup.mjs',
	outputDir: join(root, 'target/e2e/results'),
	projects: [
		{ name: 'signing in', testMatch: 'signing-in.spec.mjs', teardown: 'answered' },
		{ name: 'flows', testMatch: ['flows.spec.mjs', 'push.spec.mjs'], dependencies: ['signing in'] },
		{ name: 'answered', testMatch: 'answered.spec.mjs' }
	],
	fullyParallel: true,
	workers: 4,
	timeout: 90_000,
	expect: { timeout: 15_000 },
	reporter: [['list']],
	use: {
		browserName: 'chromium',
		viewport: { width: 1280, height: 800 },
		locale: 'en-US',
		// The web is reached as the PDS reaches HUD: over https, at the
		// world's name, with a certificate of the run's own authority (or
		// portless's).
		ignoreHTTPSErrors: true,
		launchOptions: { args: [`--host-resolver-rules=MAP ${HOST} 127.0.0.1`] },
		trace: 'retain-on-failure',
		screenshot: 'only-on-failure'
	}
});
