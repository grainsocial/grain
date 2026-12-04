// Groups as people use them, end to end: each state a group can stand in
// (who sees it, how it is joined, where its galleries go), made on the
// group host, connected to Grain, and used from grain.social's screens in
// Chromium, over the reference PDS. It runs against the world
// `just groups <HUD checkout>` brings up (harness/groups.mjs, its
// `target/groups/world.json`), making groups of its own beside the seeded
// ones, so it runs again on the same world:
//
//   cd harness && npx playwright test -c groups-e2e/playwright.config.mjs
//
// The flows run side by side, four workers at once, each worker signing in
// once per person its flows need: each flow makes its own group and titles
// its own galleries, so none reads what another writes. With four, the
// longest flow alone bounds the run, and the runner's container (12 cores,
// 10 GB) holds their browsers beside the world's servers, about 5.5 GB.

import { defineConfig } from '@playwright/test';
import { join } from 'node:path';

const root = join(new URL('.', import.meta.url).pathname, '../..');

export default defineConfig({
	testDir: '.',
	testMatch: 'flows.spec.mjs',
	outputDir: join(root, 'target/groups-e2e/results'),
	fullyParallel: true,
	workers: 4,
	timeout: 240_000,
	expect: { timeout: 20_000 },
	reporter: [['list']],
	use: {
		browserName: 'chromium',
		viewport: { width: 1440, height: 900 },
		locale: 'en-US',
		ignoreHTTPSErrors: true,
		trace: 'retain-on-failure',
		screenshot: 'only-on-failure'
	}
});
