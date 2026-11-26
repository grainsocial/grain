// Walks every group screen of the groups' world (`just groups`, freshly
// seeded) in Chromium, as alice (admin), bob (moderator), carol (member),
// dave (asked to join one group, invited to another) and signed out, each
// at a phone's width (390) and a desktop's (1440), and acts as each would.
// Admins run their groups at the group host's console, so the walk
// follows alice's Manage on group host there, and her Connect Grain
// through the console's approval, after which Gravel Grinders' galleries
// show. Carol posts a members-only gallery through New gallery's Post to,
// bob submits a public one, dave dismisses his invite and joins all the
// same, carol leaves a group and mutes another. Each screen is shot to
// <out>/<screen>-<persona>-<phone|desktop>.png, what each step did to
// <out>/walk.json, and an overview of them all to <out>/index.html.
//
//   node harness/groups-walk.mjs [--out <dir>]   (default ~/Desktop/grain-groups/real)
//
// Chromium, as the PDS's sign-in page sets its cookies on http://localhost,
// which WebKit refuses. It acts on the world: run it once on a fresh one.

import { chromium } from "@playwright/test";
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";
import { scene, session } from "./groups-seed.mjs";

const here = new URL(".", import.meta.url).pathname;
const root = join(here, "..");
const world = JSON.parse(readFileSync(join(root, "target/groups/world.json"), "utf8"));
const args = process.argv.slice(2);
const at = args.indexOf("--out");
const out = at === -1 ? join(homedir(), "Desktop/grain-groups/real") : args[at + 1];
mkdirSync(out, { recursive: true });

const SHELL = world.shell;
const VIEWPORTS = { desktop: { width: 1440, height: 900 }, phone: { width: 390, height: 844 } };
const group = (name) => world.groups.find((g) => g.handle.startsWith(name));
const RAIN = group("rainshadow-riders");
const DESERT = group("desert-bike-gang");
const NIGHT = group("night-riders");
const GRAVEL = group("gravel-grinders");
const profile = (g) => `/profile/${g.handle}`;
// How long grain-serve takes, at most, to read a group again (15 s), and
// the Jetstream to bring a record.
const SYNC = 45_000;

// A photo carrying camera settings, as a phone's would.
const photo = join(tmpdir(), "groups-walk-ride.jpg");
copyFileSync(join(root, "marketing/login-bg.jpg"), photo);
execFileSync("exiftool", [
  "-overwrite_original",
  "-Make=Fujifilm",
  "-Model=X100V",
  "-DateTimeOriginal=2026:11:20 08:15:00",
  "-FNumber=5.6",
  "-ExposureTime=1/500",
  "-ISO=200",
  "-FocalLengthIn35mmFormat=35",
  photo,
]);

const browser = await chromium.launch();
const steps = [];
const shots = [];

/// Runs `fn` as the step `name`, keeping whether it did and why not.
const step = async (name, fn) => {
  const started = Date.now();
  try {
    await fn();
    steps.push({ name, ok: true, ms: Date.now() - started });
    console.log(`ok    ${name}`);
  } catch (e) {
    const why = String(e?.message ?? e)
      .split("\n")
      .slice(0, 6)
      .join("\n");
    steps.push({ name, ok: false, why, ms: Date.now() - started });
    console.log(`FAIL  ${name}\n      ${why.replaceAll("\n", "\n      ")}`);
  }
};

/// The page settled: the network quiet and HUD drawn.
const settle = async (page) => {
  await page.waitForLoadState("networkidle", { timeout: 15_000 }).catch(() => {});
  await page.waitForTimeout(800);
};

const contexts = new Map();

/// `path` opened on `page` as a new entry of its history. Opened again over
/// itself, the browser reloads it, keeping the entry's state, and the
/// shell draws again the sheet or menu that state left open, whose
/// backdrop then takes every click.
const open = async (page, path) => {
  await page.goto("about:blank");
  await page.goto(SHELL + path);
};

/// `locator` clicked once it shows.
const press = async (locator) => {
  await locator.waitFor({ state: "visible", timeout: 20_000 });
  await locator.click();
};

/// A page as `who`, signed in once at the PDS's own page; `out` is no one.
const as = async (who) => {
  if (contexts.has(who)) return contexts.get(who);
  const context = await browser.newContext({
    viewport: VIEWPORTS.desktop,
    ignoreHTTPSErrors: true,
  });
  const page = await context.newPage();
  if (who !== "out") {
    await page.goto(`${SHELL}/auth/signin?back=%2F`);
    await page.locator('input[name="handle"]').fill(`${who}.test`);
    await page.locator("form").getByRole("button", { name: "Sign in" }).click();
    // HUD's own page, then the PDS's.
    await page.locator('input[name="handle"]').fill(`${who}.test`);
    await page.getByRole("button", { name: "Continue" }).click();
    await page.locator('input[type="password"]').fill("password");
    await page.getByRole("button", { name: "Sign in" }).click();
    await page.getByRole("button", { name: "Authorize" }).click();
    await page.waitForURL(`${SHELL}/`);
  }
  contexts.set(who, page);
  return page;
};

/// Shoots `screen` as `who` at both widths: `path` opened afresh at each
/// (or the page as it is, without one), then `prepare` done to it, as
/// opening a menu.
const shoot = async (screen, who, { path, prepare, full = true } = {}) => {
  const page = await as(who);
  for (const [kind, size] of Object.entries(VIEWPORTS)) {
    await page.setViewportSize(size);
    if (path) await open(page, path);
    await settle(page);
    if (prepare) await prepare(page);
    const file = `${screen}-${who}-${kind}.png`;
    await page.screenshot({ path: join(out, file), fullPage: full });
    shots.push({ screen, who, kind, file });
  }
  await page.setViewportSize(VIEWPORTS.desktop);
};

/// Opens `path` as `who` again until `seen` shows (text, or a function of
/// the page giving a locator), as a group's host and grain-serve catch up.
const until = async (who, path, seen, timeout = SYNC) => {
  const page = await as(who);
  const end = Date.now() + timeout;
  const find = typeof seen === "function" ? seen : (p) => p.getByText(seen);
  for (;;) {
    await open(page, path);
    await settle(page);
    if (
      await find(page)
        .filter({ visible: true })
        .first()
        .isVisible()
        .catch(() => false)
    )
      return page;
    if (Date.now() > end) throw new Error(`${String(seen)} never showed on ${path} as ${who}`);
    await page.waitForTimeout(3_000);
  }
};

/// A gallery in a profile's grid, which shows its picture alone.
const gallery = (page) => page.locator('a[href*="/gallery/"]');

/// The profile's ⋯ menu, opened.
const more = async (page) => {
  await page.getByRole("button", { name: "More", exact: true }).first().click();
  await page.waitForTimeout(500);
};

/// New gallery, from Create, filled with the photo and `title`, posting to
/// `to` (a group's name) where given; `ready` before posting.
const compose = async (page, title, to) => {
  const dialog = page.getByRole("dialog");
  // The sidebar's Create on a desktop, the home bar's New gallery on a
  // phone.
  const opener = page
    .getByRole("button", { name: /^(Create|New gallery)$/ })
    .filter({ visible: true })
    .first();
  for (let i = 0; i < 3 && !(await dialog.isVisible().catch(() => false)); i++) {
    await opener.click();
    await dialog.waitFor({ timeout: 5_000 }).catch(() => {});
  }
  await dialog.locator('input[type="file"]').setInputFiles(photo);
  await dialog.getByPlaceholder("Add a title…").fill(title);
  if (to) {
    await dialog.getByRole("combobox", { name: "Post to" }).click();
    await page.getByRole("option", { name: new RegExp(to) }).click();
  }
  return dialog;
};

// 1. The group's profile, as each stands with it.
const states = [
  ["profile-admin", "alice", RAIN],
  ["profile-moderator", "bob", RAIN],
  ["profile-member", "carol", RAIN],
  ["profile-requested", "dave", RAIN],
  ["profile-invited", "dave", DESERT],
  ["profile-outsider", "dave", GRAVEL],
  ["profile-signedout", "out", RAIN],
  ["profile-inviteonly", "alice", NIGHT],
  ["profile-inviteonly", "out", NIGHT],
  ["profile-connect", "alice", GRAVEL],
  ["profile-connect", "carol", GRAVEL],
  ["profile-connect", "out", GRAVEL],
  ["profile-public", "out", DESERT],
];
for (const [screen, who, g] of states) {
  await step(`${screen} as ${who} (${g.displayName})`, () =>
    shoot(screen, who, { path: profile(g) }),
  );
}

// 2. Its ⋯ menu.
for (const [screen, who, g] of [
  ["menu-admin", "alice", RAIN],
  ["menu-moderator", "bob", RAIN],
  ["menu-member", "carol", RAIN],
  ["menu-outsider", "dave", GRAVEL],
  ["menu-signedout", "out", RAIN],
]) {
  await step(`${screen} as ${who}`, () =>
    shoot(screen, who, { path: profile(g), prepare: more, full: false }),
  );
}

// 3. Its rules, from the meta line's "3 rules ›": members-only, so a
// member reads them, and an outsider or anyone signed out sees no rules.
await step("rules as carol", () =>
  shoot("rules", "carol", {
    path: profile(RAIN),
    prepare: async (page) => {
      await press(
        page
          .getByRole("link", { name: /rules ›/ })
          .filter({ visible: true })
          .first(),
      );
      await settle(page);
    },
  }),
);
for (const who of ["dave", "out"]) {
  await step(
    `no rules for ${who === "out" ? "the signed out" : `${who}, an outsider`}`,
    async () => {
      const page = await as(who);
      await open(page, profile(RAIN));
      await settle(page);
      if (
        await page
          .getByRole("link", { name: /rules ›/ })
          .filter({ visible: true })
          .count()
      )
        throw new Error(`${who} is shown Rainshadow Riders' rules`);
    },
  );
}

// 3b. Its website, from its about record: the ⋯ menu's Website.
await step("website from the group's about record", () =>
  shoot("menu-website", "out", {
    path: profile(RAIN),
    full: false,
    prepare: async (page) => {
      await more(page);
      await page
        .locator(`a[href^="${RAIN.website}"]`)
        .filter({ visible: true })
        .first()
        .waitFor({ timeout: 10_000 });
    },
  }),
);

// 4. Members, to read: who's in, by role, and to its admin, who asked.
const members = `${profile(RAIN)}/members`;
await step("members as alice, dave asking", () =>
  shoot("members-requests", "alice", { path: members }),
);
await step("members as bob", () => shoot("members", "bob", { path: members }));
await step("members as carol", () => shoot("members", "carol", { path: members }));
await step("members: Leave, and an only admin's reason why not", () =>
  shoot("members-own-row", "carol", {
    path: `${profile(NIGHT)}/members`,
    full: false,
    prepare: async (page) => {
      await page.getByRole("button", { name: "Your membership" }).first().click();
      await page.waitForTimeout(500);
    },
  }),
);

// 4b. Manage on group host: an admin's ⋯ and Members open the group's
// page at its host, which is its console.
/// `link` followed, in the page or the tab it opens: that page, at the console.
const toConsole = async (page, link) => {
  const [tab] = await Promise.all([
    page
      .context()
      .waitForEvent("page", { timeout: 5_000 })
      .catch(() => null),
    link.click(),
  ]);
  const at = tab ?? page;
  await at.waitForURL(/^https:\/\/console\./, { timeout: 20_000 });
  await settle(at);
  return at;
};
await step("manage: alice's Manage on group host opens the console", async () => {
  const page = await as("alice");
  await open(page, profile(RAIN));
  await settle(page);
  await more(page);
  const link = page
    .getByRole("link", { name: "Manage on group host" })
    .filter({ visible: true })
    .first();
  const console_ = await toConsole(page, link);
  const url = console_.url();
  if (!url.includes(`/g/${RAIN.handle}`))
    throw new Error(`Manage opened ${url}, not ${RAIN.handle}'s page at the console`);
  await console_.screenshot({ path: join(out, "manage-console-alice-desktop.png") });
  shots.push({
    screen: "manage-console",
    who: "alice",
    kind: "desktop",
    file: "manage-console-alice-desktop.png",
  });
  if (console_ !== page) await console_.close();
});
await step("manage: on Members too", async () => {
  const page = await as("alice");
  await open(page, members);
  await settle(page);
  await more(page);
  const file = "members-menu-alice-desktop.png";
  await page.screenshot({ path: join(out, file) });
  shots.push({ screen: "members-menu", who: "alice", kind: "desktop", file });
  const link = page
    .getByRole("link", { name: "Manage on group host" })
    .filter({ visible: true })
    .first();
  const console_ = await toConsole(page, link);
  if (!console_.url().includes(`/g/${RAIN.handle}`))
    throw new Error(`Members' Manage opened ${console_.url()}`);
  if (console_ !== page) await console_.close();
});

// 4c. Connect Grain: Gravel Grinders, which no admin connected, holds a
// gallery of alice's in its pool that Grain can't read. Anyone signed in
// is offered Connect Grain there: carol, holding no role in it, is turned
// away by the host; bob, a member, may approve there, but Grain keeps only
// a session an admin approved, so he comes back refused too. Each lands
// on a toast saying so. Alice connects Grain from its profile, approving
// it at the host's console, and its galleries show.
await step("connect: alice's gallery waiting in Gravel Grinders' pool", async () => {
  const alice = world.accounts.alice;
  const bearer = { authorization: `Bearer ${await session(world.pds, alice)}` };
  const post = async (nsid, body, type = "application/json") => {
    const res = await fetch(`${world.pds}/xrpc/${nsid}`, {
      method: "POST",
      headers: { ...bearer, "content-type": type },
      body,
    });
    if (!res.ok) throw new Error(`${nsid}: ${res.status} ${await res.text()}`);
    return res.json();
  };
  const write = (collection, record) =>
    post(
      "com.atproto.space.createRecord",
      JSON.stringify({
        repo: alice.did,
        space: GRAVEL.spaces.pool,
        collection,
        record: { $type: collection, ...record },
      }),
    );
  const now = new Date().toISOString();
  const gallery = await write("social.grain.gallery", {
    title: "Forest roads",
    description: "East of the Cascades.",
    createdAt: now,
  });
  for (const [i, s] of ["firs", "dawn"].entries()) {
    const { blob } = await post("com.atproto.repo.uploadBlob", scene(s, i * 0.2), "image/png");
    const photo = await write("social.grain.photo", {
      photo: blob,
      alt: `Forest roads, ${i + 1}`,
      aspectRatio: { width: 900, height: 600 },
      createdAt: now,
    });
    await write("social.grain.gallery.item", {
      gallery: gallery.uri,
      item: photo.uri,
      position: i,
      createdAt: now,
    });
  }
});
/// The console's approval page, as `who`: signed out of the console, they
/// sign in there through their PDS first.
const consoleSignIn = async (consent, who) => {
  const signIn = consent.getByRole("button", { name: "Sign in" }).filter({ visible: true });
  if (
    !(await signIn
      .first()
      .isVisible()
      .catch(() => false))
  )
    return;
  const file = `connect-signin-${who}-desktop.png`;
  await consent.screenshot({ path: join(out, file) });
  shots.push({ screen: "connect-signin", who, kind: "desktop", file });
  await signIn.last().click();
  const dialog = consent.getByRole("dialog");
  await dialog.getByLabel("Handle").fill(`${who}.test`);
  await dialog.getByRole("button", { name: "Sign in" }).click();
  const password = consent.locator('input[type="password"]');
  await password
    .or(consent.getByRole("button", { name: "Authorize" }))
    .first()
    .waitFor({ timeout: 20_000 });
  if (await password.isVisible().catch(() => false)) {
    await password.fill("password");
    await consent.getByRole("button", { name: "Sign in" }).click();
  }
  await consent.getByRole("button", { name: "Authorize" }).click();
  await consent.waitForURL(/^https:\/\/console\..*\/authorize/, { timeout: 20_000 });
  await settle(consent);
};
/// Back on `g`'s page in the shell from the console, its toast saying `told`.
const backFromConsole = async (page, g, told) => {
  await page.waitForURL(
    (url) =>
      url.href.startsWith(SHELL + profile(g)) || url.href.startsWith(`${SHELL}/profile/${g.did}`),
    { timeout: 30_000 },
  );
  await page.getByText(told).waitFor({ timeout: 15_000 });
};
await step(
  "connect: carol is offered Connect Grain on Gravel Grinders, not being in it",
  async () => {
    await until("carol", profile(GRAVEL), (p) => p.getByRole("link", { name: "Connect Grain" }));
  },
);
await step("connect: carol tries, and the host turns her away", async () => {
  const page = await as("carol");
  await open(page, profile(GRAVEL));
  await settle(page);
  const consent = await toConsole(
    page,
    page.getByRole("link", { name: "Connect Grain" }).filter({ visible: true }).first(),
  );
  await consoleSignIn(consent, "carol");
  await consent.getByText("You don't have a role in this group").waitFor({ timeout: 15_000 });
  if (await consent.getByRole("button", { name: /^Sign it in as/ }).count())
    throw new Error("the console offered carol to approve");
  await consent.screenshot({ path: join(out, "connect-norole-carol-desktop.png"), fullPage: true });
  shots.push({
    screen: "connect-norole",
    who: "carol",
    kind: "desktop",
    file: "connect-norole-carol-desktop.png",
  });
  await press(consent.getByRole("button", { name: "Decline" }));
  await backFromConsole(consent, GRAVEL, "Only a group admin can connect Grain.");
  await consent.screenshot({ path: join(out, "connect-refused-carol-desktop.png") });
  shots.push({
    screen: "connect-refused",
    who: "carol",
    kind: "desktop",
    file: "connect-refused-carol-desktop.png",
  });
  if (new URL(consent.url()).searchParams.has("connect"))
    throw new Error(`the toast's word stayed in the address: ${consent.url()}`);
  if (consent !== page) await consent.close();
});
await step("connect: bob, a member, approves, and Grain refuses him", async () => {
  const page = await as("bob");
  await open(page, profile(GRAVEL));
  await settle(page);
  const consent = await toConsole(
    page,
    page.getByRole("link", { name: "Connect Grain" }).filter({ visible: true }).first(),
  );
  await consoleSignIn(consent, "bob");
  const approve = consent.getByRole("button", { name: `Sign it in as ${GRAVEL.displayName}` });
  await approve.waitFor({ timeout: 15_000 });
  await consent.screenshot({ path: join(out, "connect-consent-bob-desktop.png"), fullPage: true });
  shots.push({
    screen: "connect-consent",
    who: "bob",
    kind: "desktop",
    file: "connect-consent-bob-desktop.png",
  });
  await approve.click();
  await backFromConsole(consent, GRAVEL, "Only a group admin can connect Grain.");
  await consent.screenshot({ path: join(out, "connect-refused-bob-desktop.png") });
  shots.push({
    screen: "connect-refused",
    who: "bob",
    kind: "desktop",
    file: "connect-refused-bob-desktop.png",
  });
  if (consent !== page) await consent.close();
  // Nothing kept: Gravel Grinders still offers Connect Grain.
  await until("bob", profile(GRAVEL), (p) => p.getByRole("link", { name: "Connect Grain" }));
});
await step("connect: alice connects Grain to Gravel Grinders at the console", async () => {
  const page = await as("alice");
  await open(page, profile(GRAVEL));
  await settle(page);
  const connect = page
    .getByRole("link", { name: "Connect Grain" })
    .filter({ visible: true })
    .first();
  const consent = await toConsole(page, connect);
  await consoleSignIn(consent, "alice");
  const approve = consent.getByRole("button", { name: `Sign it in as ${GRAVEL.displayName}` });
  await approve.waitFor({ timeout: 15_000 });
  await consent.screenshot({
    path: join(out, "connect-consent-alice-desktop.png"),
    fullPage: true,
  });
  shots.push({
    screen: "connect-consent",
    who: "alice",
    kind: "desktop",
    file: "connect-consent-alice-desktop.png",
  });
  await approve.click();
  await backFromConsole(consent, GRAVEL, "Grain is connected");
  await consent.screenshot({ path: join(out, "connect-done-alice-desktop.png") });
  shots.push({
    screen: "connect-done",
    who: "alice",
    kind: "desktop",
    file: "connect-done-alice-desktop.png",
  });
  if (consent !== page) await consent.close();
});
await step("connect: Gravel Grinders' galleries show", async () => {
  await until("alice", profile(GRAVEL), gallery, 60_000);
  await shoot("connected", "alice", { path: profile(GRAVEL) });
  await shoot("menu-connected", "alice", { path: profile(GRAVEL), prepare: more, full: false });
});

// 5. New gallery's Post to: carol posts a members-only gallery, its photo
// keeping its camera data, and it shows in the pool and the Groups feed
// with the group beside her.
await step("post to: carol keeps camera data", async () => {
  const page = await as("carol");
  await open(page, "/settings/privacy");
  await settle(page);
  // Include camera data, the second of the defaults for new uploads.
  const exif = page.locator('input[type="checkbox"]').nth(1);
  if (!(await exif.isChecked())) await exif.check({ force: true });
  await page.waitForTimeout(1_000);
});
await step("post to: carol's New gallery into Rainshadow Riders", async () => {
  const page = await as("carol");
  for (const [kind, size] of Object.entries(VIEWPORTS)) {
    await page.setViewportSize(size);
    await open(page, "/");
    await settle(page);
    await compose(page, "Ferry to Bainbridge", RAIN.displayName);
    await page.waitForTimeout(800);
    const file = `postto-carol-${kind}.png`;
    await page.screenshot({ path: join(out, file) });
    shots.push({ screen: "postto", who: "carol", kind, file });
    if (kind === "phone") break;
    await page.getByRole("dialog").getByRole("button", { name: "Cancel" }).click();
  }
  await page.getByRole("dialog").getByRole("button", { name: "Post" }).click();
  await page.getByRole("dialog").waitFor({ state: "hidden", timeout: 30_000 });
  await page.setViewportSize(VIEWPORTS.desktop);
});
await step("post to: the gallery in the pool", async () => {
  await until("carol", profile(RAIN), gallery, 60_000);
  await shoot("pool", "carol", { path: profile(RAIN) });
  await shoot("pool", "alice", { path: profile(RAIN) });
  await shoot("pool-outsider", "dave", { path: profile(GRAVEL) });
});
await step("post to: the Groups feed card, with the group beside carol", async () => {
  await until("carol", "/feeds/groups", "Ferry to Bainbridge");
  await shoot("groups-feed", "carol", { path: "/feeds/groups" });
});
await step("post to: the gallery's page", async () => {
  const page = await until("carol", "/feeds/groups", "Ferry to Bainbridge");
  // A card opens from anywhere but its own controls (its pictures swipe):
  // the row's link lies behind its content, which lets clicks through to
  // it. Pressed where the title shows, once both have settled.
  const title = page.getByText("Ferry to Bainbridge").filter({ visible: true }).first();
  const card = page.locator("li", { has: title }).locator(":scope > a[data-row-open]").first();
  await card.waitFor({ state: "visible" });
  const [t, c] = [await title.boundingBox(), await card.boundingBox()];
  await card.click({ position: { x: t.x - c.x + t.width / 2, y: t.y - c.y + t.height / 2 } });
  await page.waitForFunction(() => location.pathname.includes("/gallery/"), null, {
    timeout: 15_000,
  });
  await settle(page);
  const path = new URL(page.url()).pathname;
  await shoot("pool-gallery", "carol", { path });
});

// 6. A public group's submission: bob's Add a gallery in Desert Bike Gang.
await step("submission: bob adds a gallery to Desert Bike Gang", async () => {
  const page = await as("bob");
  await open(page, profile(DESERT));
  await settle(page);
  await page
    .getByRole("link", { name: "Add a gallery" })
    .or(page.getByRole("button", { name: "Add a gallery" }))
    .first()
    .click();
  await settle(page);
  const dialog = page.getByRole("dialog");
  await dialog.waitFor({ timeout: 10_000 });
  await dialog.locator('input[type="file"]').setInputFiles(photo);
  await dialog.getByPlaceholder("Add a title…").fill("Washes at noon");
  await page.waitForTimeout(800);
  await page.screenshot({ path: join(out, "submission-compose-bob-desktop.png") });
  shots.push({
    screen: "submission-compose",
    who: "bob",
    kind: "desktop",
    file: "submission-compose-bob-desktop.png",
  });
  await dialog.getByRole("button", { name: "Post" }).click();
  await dialog.waitFor({ state: "hidden", timeout: 30_000 });
});
await step("submission: in the group, and its card", async () => {
  await until("out", profile(DESERT), gallery);
  await shoot("submission", "out", { path: profile(DESERT) });
  await until("alice", "/feeds/recent", "Washes at noon");
  await shoot("submission-card", "alice", { path: "/feeds/recent" });
});

// 7. Invites, as the group host keeps them for dave: his invite to Desert
// Bike Gang in his notifications and on the group. He dismisses it, in
// Grain alone, and it shows in neither; the group being open, he joins it
// all the same.
await step("notifications: dave's invite", async () => {
  await until("dave", "/notifications", "invited you to join");
  await shoot("notifications-invite", "dave", { path: "/notifications" });
});
await step("dismiss: dave dismisses his invite to Desert Bike Gang", async () => {
  const page = await as("dave");
  await open(page, profile(DESERT));
  await settle(page);
  await page.getByRole("button", { name: "Dismiss" }).filter({ visible: true }).first().click();
  await until("dave", profile(DESERT), (p) => p.getByRole("button", { name: "Join", exact: true }));
  await shoot("dismissed", "dave", { path: profile(DESERT) });
  await open(page, "/notifications");
  await settle(page);
  if (await page.getByText("invited you to join").count())
    throw new Error("the invite still shows in his notifications");
  await shoot("notifications-dismissed", "dave", { path: "/notifications" });
});
await step("dismiss: dave joins Desert Bike Gang all the same", async () => {
  const page = await as("dave");
  await open(page, profile(DESERT));
  await settle(page);
  await page
    .getByRole("button", { name: "Join", exact: true })
    .filter({ visible: true })
    .first()
    .click();
  await page.waitForTimeout(800);
  // No rules to agree to first: an outsider can't read them.
  if (
    await page
      .getByRole("dialog")
      .isVisible()
      .catch(() => false)
  )
    throw new Error("Join asked something first");
  await until("dave", profile(DESERT), "Add a gallery");
  await shoot("profile-joined", "dave", { path: profile(DESERT) });
});

// 8. Explore's groups.
for (const who of ["out", "carol"]) {
  await step(`explore as ${who}`, () => shoot("explore", who, { path: "/explore" }));
}

// 9. A person's group pills: carol's own, those she shares with alice, and
// none to one sharing none.
for (const who of ["carol", "alice", "out"]) {
  await step(`pills on carol as ${who}`, () =>
    shoot("pills", who, { path: "/profile/carol.test" }),
  );
}

// 10. The gallery card's ⋯ in a group: the author's, a member's.
await step("card menu: carol's gallery as alice", () =>
  shoot("card-menu", "alice", {
    path: "/feeds/groups",
    full: false,
    prepare: async (page) => {
      await page.getByRole("button", { name: "More" }).first().click();
      await page.waitForTimeout(500);
    },
  }),
);

// 11. Leave: alice leaves Desert Bike Gang, naming it to confirm.
await step("leave: alice leaves Desert Bike Gang", async () => {
  const page = await as("alice");
  await open(page, profile(DESERT));
  await settle(page);
  await more(page);
  await page.getByRole("button", { name: "Leave group" }).click();
  await page.waitForTimeout(800);
  await page.screenshot({ path: join(out, "leave-confirm-alice-desktop.png") });
  shots.push({
    screen: "leave-confirm",
    who: "alice",
    kind: "desktop",
    file: "leave-confirm-alice-desktop.png",
  });
  await page.getByRole("dialog").getByRole("button", { name: /leave/i }).click();
  await until("alice", profile(DESERT), "Join");
  await shoot("left", "alice", { path: profile(DESERT) });
});

// 12. Mute: carol mutes Rainshadow Riders from a card in the Groups feed,
// and its galleries leave the feed but not the group's page.
await step("mute: carol mutes Rainshadow Riders' galleries", async () => {
  const page = await as("carol");
  await open(page, "/feeds/groups");
  await settle(page);
  await page.getByRole("button", { name: "More" }).first().click();
  await page.waitForTimeout(500);
  await page.screenshot({ path: join(out, "mute-menu-carol-desktop.png") });
  shots.push({
    screen: "mute-menu",
    who: "carol",
    kind: "desktop",
    file: "mute-menu-carol-desktop.png",
  });
  await page.getByRole("button", { name: /Mute galleries from/ }).click();
  await page.waitForTimeout(1_500);
  await shoot("muted-feed", "carol", { path: "/feeds/groups" });
  await shoot("muted-group-page", "carol", { path: profile(RAIN) });
});

// 13. Leave: carol leaves Rainshadow Riders from its ⋯, and is asked to
// join it again.
await step("leave: carol leaves Rainshadow Riders", async () => {
  const page = await as("carol");
  await open(page, profile(RAIN));
  await settle(page);
  await more(page);
  await page.getByRole("button", { name: "Leave group" }).click();
  await page.waitForTimeout(800);
  await page.screenshot({ path: join(out, "leave-confirm-carol-desktop.png") });
  shots.push({
    screen: "leave-confirm",
    who: "carol",
    kind: "desktop",
    file: "leave-confirm-carol-desktop.png",
  });
  await page.getByRole("dialog").getByRole("button", { name: /leave/i }).click();
  await until("carol", profile(RAIN), "Request to join");
  await shoot("left", "carol", { path: profile(RAIN) });
});

await browser.close();

writeFileSync(
  join(out, "walk.json"),
  JSON.stringify({ at: new Date().toISOString(), steps, shots }, null, 2),
);
writeFileSync(join(out, "index.html"), overview());
const failed = steps.filter((s) => !s.ok);
console.log(
  `\n${steps.length - failed.length} of ${steps.length} steps did; ${shots.length} shots in ${out}`,
);
process.exit(failed.length ? 1 : 0);

/// The overview page: the shots grouped by screen, each persona's phone and
/// desktop side by side, and the steps that failed, with why.
function overview() {
  const esc = (s) =>
    String(s).replace(
      /[&<>"]/g,
      (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c],
    );
  const screens = [...new Set(shots.map((s) => s.screen))];
  const sections = screens.map((screen) => {
    const mine = shots.filter((s) => s.screen === screen);
    const people = [...new Set(mine.map((s) => s.who))];
    const rows = people.map((who) => {
      const figs = mine
        .filter((s) => s.who === who)
        .sort((a, b) => (a.kind === "phone" ? -1 : 1) - (b.kind === "phone" ? -1 : 1))
        .map(
          (s) =>
            `<figure class="${s.kind}"><a href="${esc(s.file)}"><img loading="lazy" src="${esc(s.file)}" alt="${esc(`${screen} as ${who}, ${s.kind}`)}"></a><figcaption>${esc(s.kind)}</figcaption></figure>`,
        )
        .join("");
      return `<div class="who"><h3>${esc(who === "out" ? "signed out" : who)}</h3><div class="pair">${figs}</div></div>`;
    });
    return `<section id="${esc(screen)}"><h2>${esc(screen)}</h2>${rows.join("")}</section>`;
  });
  const failures = steps.filter((s) => !s.ok);
  const failed = failures.length
    ? `<section class="failed"><h2>Steps that failed</h2><ul>${failures.map((s) => `<li><b>${esc(s.name)}</b><pre>${esc(s.why)}</pre></li>`).join("")}</ul></section>`
    : "";
  const toc = screens.map((s) => `<a href="#${esc(s)}">${esc(s)}</a>`).join(" · ");
  return `<!doctype html>
<html lang="en"><head><meta charset="utf-8"><title>Grain groups, walked in the world</title>
<meta name="viewport" content="width=device-width, initial-scale=1">
<style>
body { font: 15px/1.4 -apple-system, system-ui, sans-serif; margin: 2rem; color: #1b1b1f; background: #f6f6f8; }
h1 { margin: 0 0 .25rem; } .sub { color: #666; margin: 0 0 1rem; }
nav { margin-bottom: 2rem; line-height: 1.9; } nav a { color: #4552e0; text-decoration: none; }
section { background: #fff; border-radius: 12px; padding: 1rem 1.25rem; margin-bottom: 1.5rem; box-shadow: 0 1px 3px #0001; }
h2 { margin: 0 0 .75rem; font-size: 1.15rem; } h3 { margin: .5rem 0; font-size: .95rem; color: #555; }
.pair { display: flex; gap: 1rem; align-items: flex-start; overflow-x: auto; }
figure { margin: 0; } figcaption { font-size: .8rem; color: #888; text-align: center; }
figure.phone img { width: 195px; } figure.desktop img { width: 720px; }
img { border: 1px solid #ddd; border-radius: 6px; display: block; max-height: 1100px; object-fit: cover; object-position: top; }
.failed { border: 2px solid #e04545; } pre { white-space: pre-wrap; font-size: .8rem; background: #fafafa; padding: .5rem; }
</style></head><body>
<h1>Grain groups, walked in the world</h1>
<p class="sub">${esc(new Date().toISOString())} · ${steps.length - failures.length} of ${steps.length} steps did · ${shots.length} shots · <code>harness/groups-walk.mjs</code></p>
<nav>${toc}</nav>
${failed}
${sections.join("\n")}
</body></html>
`;
}
