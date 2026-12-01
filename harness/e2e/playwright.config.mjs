// grain.social used as people use it: signed in through the PDS's own
// approval page, writing from its screens, and reading back what they
// wrote, on the screen and in the PDS, through the web's build, HUD and
// grain-serve together, as production runs them.
//
//   just e2e <HUD checkout>    the flows, over the stock PDS
//
// Each run seeds a world of its own (setup.mjs) on free ports, its front on
// 443. The flows go in order in one worker, as each writes to the world
// the next reads.

import { defineConfig } from "@playwright/test";
import { join } from "node:path";
import { HOST, root } from "./setup.mjs";

export default defineConfig({
  testDir: ".",
  testMatch: "flows.spec.mjs",
  globalSetup: "./setup.mjs",
  outputDir: join(root, "target/e2e/results"),
  workers: 1,
  timeout: 90_000,
  expect: { timeout: 15_000 },
  reporter: [["list"]],
  use: {
    browserName: "chromium",
    viewport: { width: 1280, height: 800 },
    locale: "en-US",
    // The web is reached as the PDS reaches HUD: over https, at the
    // world's name, with a certificate of the run's own authority (or
    // portless's).
    ignoreHTTPSErrors: true,
    launchOptions: { args: [`--host-resolver-rules=MAP ${HOST} 127.0.0.1`] },
    trace: "retain-on-failure",
    screenshot: "only-on-failure",
  },
});
