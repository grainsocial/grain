# grain

grain is a photo sharing app on the AT Protocol. grain.social is the
SvelteKit app in `web/`, which draws Grain's views as HUD resolves them,
behind HUD; grain-serve, the Rust server in `crates/grain-serve`, is its
appview, push and backfill. The schemas are in `lexicons/`.

## Landing a change

grain is kept on knotless, at `knotless://grain.social/grain`. GitHub and
Tangled are mirrors that `mirror.yml` fast-forwards from main; nothing is
opened or pushed there.

- Build and test on the runner, not on this machine: several agents
  building here at once have brought it down. Open the pull early, push to
  its branch as you go, and read what its checks say (or use the `checks`
  tool over MCP):

  ```sh
  knotless checks knotless://grain.social/grain --pull <uri> --wait <secs> --log
  ```

  Run something here only for a loop the runner is too slow for, such as
  one test being fixed, in one checkout at a time.

- A pull's title and body follow `.knotless/pull.md`, which
  `knotless template knotless://grain.social/grain pull` prints.
- review.knotless.dev reviews every open pull by the owner or a
  collaborator, at each head pushed. Read its review with `knotless show`
  and answer it by pushing, or in a comment saying why not.
- A pull that changes what a screen draws (a view, a part, the app file's
  frame, `web/src`, or the apps' own code under `ios/` or `android/`) shows
  it: pictures of each screen and state it changes, a menu or dialog open
  or a box being written in among them, desktop (1440 wide) in the light
  theme and phone (390 wide) in the dark, each given to `knotless pull
  create` (or `knotless pull edit`) as an `--image`. Only what the change
  touches, and how it looked before where it changes a screen there
  already. Take them from `just groups`'s world, which draws `web/` from
  what HUD, grain-serve and group-host answer (`harness/README.md`;
  `harness/groups-walk.mjs` shoots screens so), or, for the apps alone,
  from the simulator or emulator. A screen that cannot be drawn yet, as
  one needing a HUD not yet released, says so in the pull and gets its
  pictures once it can.
- Nothing lands on main until the owner says so for that pull: main
  deploys to production once its checks pass, `web/` with it
  (below). Open the pull and stop.
- Work that should not reach main yet goes on a feature branch,
  `feature/<name>`, cut from main. Its parts are pulls into it, which
  `check` and `test` run on as they do on pulls into main, and which are
  reviewed the same way. Nothing deploys from a feature branch. Keep one
  pull open from it into main, unqueued, as the check that the whole of it
  still passes there, and merge main into the feature branch as main
  moves.

## The Rust tests

The Rust tests run against the reference PDS, `@atproto/pds` from npm with
a PLC directory, which `harness/pds.mjs` starts on free ports (on the Node
`harness/.node-version` names). A test binary starts its own unless
`GRAIN_TEST_NET` names one that is up; `crates/grain/tests/common` makes an
account per test, and has `harness/authorize.mjs` approve OAuth logins as
the browser, with `harness/tls-proxy.mjs` putting a confidential client at
`https://client.grain.internal`, a name the harness resolves to 127.0.0.1.

The `test` check (`.knotless/workflows/test.yml`) runs them all,
instrumented, through `harness/cov.mjs`, and fails:

- under the coverage gate in `harness/cov.json`, lines and functions in
  percent. It is where the workspace stands, not knotless's 100%: raise it
  with the tests that reach more, never lower it. The log shows each file
  short of 100%, and then each line it counts as missed, by the function
  it is in, or `never called` where no instance of it ran. A binary that
  fails once and passes when run again is logged
  `FLAKY: <net> <binary> <test>`: fix it. One failing now and then while
  it is fixed can be quarantined in `harness/quarantine.json` (`net`,
  `binary`, `test`, `until`): failing only there it is logged
  `QUARANTINED` and passes, until the day named. A binary still running
  at its limit, three times its last time and never under ten minutes,
  is killed and fails. grain-serve's integration tests are one binary,
  `serve` (`crates/grain-serve/tests/serve.rs`), each file of its tests a
  module, so the server is linked into one test binary rather than one a
  file; the check runs each module in a process of its own, a long one
  split by its tests over several (`2/3` in the log), and names it where
  it names a binary, by its file (`spaces (test)`).
- on any XRPC answer grain-serve's tests received that its lexicon in
  `lexicons/` does not allow (`harness/answers.mjs`): an output that is not
  valid, a parameter it does not declare, a failure that is not
  `{error, message}`, a method no lexicon names. The serve tests call the
  server through `crates/grain-serve/tests/common`, which keeps each answer
  under `GRAIN_ANSWERS`; a new method's tests go through it too.
  `harness/answers-test.sh` checks that the check names wrong answers.
- on any query of the index the tests ran that scans a table growing with
  the network, or sorts many of its rows, as SQLite would plan it at
  prod's size (`harness/plans.mjs`). With `GRAIN_PLANS` naming a
  directory, the index hands each statement it runs to a planner, its
  tables said to be prod's size, a million rows for each of `GROWING`
  (`crates/grain-serve/src/index/plans.rs`). Give the query an index, or
  one that uses the index there. A scan meant to be, of a few rows an
  operator reads now and then, says so in its SQL with why,
  `-- scans: photo, as only the operator asks`, where review sees it; a
  sort, `-- sorts: photo, …`. To see the plans while fixing one, run its tests
  with `GRAIN_PLANS=<dir>` and `node harness/plans.mjs <dir>`.
- on any request grain's clients send that grain-serve answers otherwise
  than it did when recorded (`crates/grain-serve/tests/replay.rs`): the
  calls of the web's views and pages and the apps,
  in the shapes they send them (a handle where a lexicon says DID, an `@`,
  an empty value, a limit left out), each with its answer, in
  `replay.json`. A change meant to answer one otherwise records it anew
  (`GRAIN_REPLAY=record just t --test serve replay::`), and the pull shows
  the answers it changes. `harness/replay.mjs` fails a method a client calls
  that `replay.json` does not: add the call as the client sends it.

A run that passed is kept in `/opt/testcache` on the runner
(`COV_STORE`): a test binary the same byte for byte as one that passed,
against the same harness and with every workspace binary it ran the same,
is not run again, and its profile, answers and plans count. Should the
gate fall short with stored runs, they are made again, fresh.

The reference PDS serves permissioned spaces (`@atproto/pds` 0.6.1 and
later), so the test binaries named `spaces` run against it as the rest
do. Their tests of groups (`crates/grain-serve/tests/groups`) run
group-host as well, from the checkout `GRAIN_GROUP_HOST` names (its
`target/debug/group-host` and `atgrp`), and pass trivially without it:
`test.yml` builds the two from the commit of group-host's main it pins
(`GROUP_HOST_COMMIT`), the one grain's group host is deployed from, as
no release holds what grain needs yet. For a loop here, build that
commit once as `test.yml` does and set `GRAIN_GROUP_HOST`
(`harness/README.md`). What group-host
never answers, a host naming no approving member, refusing a read, a
refresh or a revoke, or paging what it lists, is tested in
`crates/grain-serve/tests/group_hosts.rs`, against a host on loopback that
answers as each test scripts it, with no PDS; groups as the index keeps
them, in `read`'s `tests/read/groups.rs`.

`check.yml` runs fmt and clippy. For a loop here, `just setup` once, `just
pds` in the background, then `just t <cargo test args>` on that PDS. Never
run `just cov` here: the check runs it.

## The end-to-end flows

The `e2e` check (`.knotless/workflows/e2e.yml`) runs grain.social as
production does and drives it in Chromium with Playwright
(`harness/e2e/`): `setup.mjs` makes the world (the stock PDS and PLC from
`harness/pds.mjs`; grain-serve as `did:web:grain.social`, the appview the
views call; a HUD server on Grain's views, sign-in on, handing the rest to
the web's build, `node serve.js`, through `HUD_WEB`; an image CDN; and a
group host with no groups in the place of grain's, at an https front of
its own, which grain-serve vouches for people to). `signing-in.spec.mjs`
signs each account in through the web's sign-in screen, HUD's page and
the PDS's approval page, side by side, and keeps its browser's state;
then `flows.spec.mjs` makes, favorites, comments on, edits and deletes a
gallery, follows, edits a profile, starts a group from the Groups page as
far as the group host, starts a conversation from a profile and answers
it (the badge, the answer arriving on the open conversation, Mark read),
and signs out, reading each write back on the screen and at the PDS, its
groups side by side in two workers, each as accounts no other writes as;
and last `answered.spec.mjs` fails on any call grain-serve or HUD logged
as failed. HUD is the version the app file names, fetched from HUD's
release of it as the `web` check fetches it, and kept in `/opt/hud`.

HUD's front is on 443, at an https origin with no port, as grain.social's
is: only there does `@hud/shell` name the web by its client document
(`<origin>/client-metadata.json`) rather than register it, and only for
that client does HUD run the app file's account setup (a Grain profile
from the Bluesky one) and treat the web as its own. On the runner it is
`harness/tls-proxy.mjs` at `client.grain.internal`, which the check puts
at 127.0.0.1 in `/etc/hosts`; here, portless's proxy, as `just groups`
has it (`harness/README.md`). A failed flow's screenshot and the servers'
logs are among the check's outputs, and its log prints the page's
accessibility snapshot, what the browser said, and the servers' logs.
`just e2e <HUD checkout>` runs it here; leave it to the check, as it
builds grain-serve, HUD and the web.

The `e2e-groups` check (`.knotless/workflows/e2e-groups.yml`) drives the
groups' states the same way, over the world `just groups` brings up: the
reference PDS, group-host, grain-serve, HUD and the web on its dev
server, each at an https name under `localtest.me` behind portless's proxy
on 443. `harness/groups-e2e/flows.spec.mjs` makes a group in each state
(public or secret, open, by request or by invite, with a pool or not,
connected or not), posts to it, switches its galleries, and moves a public
gallery into its pool, reading each back on the screens and from
grain-serve. Here, with `just groups` up: `cd harness && npx playwright
test -c groups-e2e/playwright.config.mjs` (`harness/README.md`).

## Lexicons

A new or changed schema under `lexicons/social/grain` follows the Lexicon
Style Guide (https://atproto.com/guides/lexinomicon) and passes `just lex`,
which the `lexicons` check (`.knotless/workflows/lexicons.yml`) runs:
goat's linter, less the warnings kept on purpose (`id` and `type` as field
names, which Bluesky's views use too, and the permissioned-space schemas
goat v0.2.6 cannot read), then `harness/lexicons.mjs`. That checks what the
linter does not see: `knownValues` rather than `enum`; objects in new
arrays rather than bare values; open unions; a description on every
`main`; a `maxLength` on strings without a format in what people write
(records, procedure input, and the shapes either names); accounts by DID,
not handle, unless a DID is beside it. And that every schema evolves from
main's, as the branch left main, only as atproto's Lexicon evolution
allows (https://atproto.com/specs/lexicon, "Lexicon Evolution"), since
main's are the ones published: new fields optional; a required field never
removed or made optional; no field retyped; a closed union, an enum or a
const never changed. A limit (a length, a size, an integer's range) is
Grain's to change as it writes, unchecked: a tightened one refuses the
records already over it wherever the lexicon is checked, grain-serve's
index among them, so count them first. An optional field may be removed,
though keeping it, marked deprecated in its description, is better. A DID
that a published field lacks is left as it is, for the same reason. Fix
anything either says, or say why not.

It reads grain's own schemas, less `unspecced/`, the admin methods and the
old pages' writes (`social.grain.repo.*`, `gallery.deleteGallery`) that
grain-serve does not serve (`UNSERVED` in the script), which stay as
published rather than be brought up to the guide; the other namespaces
under `lexicons/` are copies of others' schemas. What this branch has that
the guide would have otherwise, not yet published, is in its `PENDING`, to
be fixed before main.

Still by hand: no `required` a reader could do without, since it can never
be dropped; a description on any field whose name does not say what it
holds; `maxGraphemes` beside `maxLength` for text people read; reuse of
`social.grain.defs` and `com.atproto.repo.strongRef` over new shapes.

Publishing a schema does not reach every PDS. `@atproto/pds` validates writes
against copies compiled into the server (`validateRecord` in
`packages/pds/src/repo/prepare.ts`), and its `social.grain.photo` requires
`alt`, so a photo with no description sends `alt: ""`. A write has to stay
valid against what those servers ship until they upgrade.

## Project structure

| Path                 | Purpose                                                                          |
| -------------------- | -------------------------------------------------------------------------------- |
| `crates/grain`       | grain's core library and the `grain` CLI, shared by the server, CLI and MCP      |
| `crates/grain-serve` | grain-serve: the appview, push and backfill                                      |
| `crates/grain-mcp`   | An MCP server for grain's moderation                                             |
| `web/`               | grain.social: a client of HUD drawing `web/grain.social.json`                    |
| `ios/`               | The iOS app, grain-ios's next version: grain.social in HUD's native shell         |
| `android/`           | The Android app, grain-android's next version: grain.social in HUD's native shell |
| `lexicons/`          | AT Protocol lexicon schemas (JSON): records and XRPC methods, the only copy      |
| `guides/`            | The guides site, in Astro: names the app's buttons by `web/words` (its README)   |
| `harness/`           | The reference PDS the Rust tests run against, the checks' scripts, Groups' world |
| `deploy/`            | grain-serve's deploy (`deploy.sh`), the web's (`web-deploy.sh`), `logs.sh`       |
| `docs/`              | Notes on grain-serve, such as its observability                                  |

## Running

The `Justfile` holds the recipes, as knotless's does; `just` lists them.

- `just serve <flags>` — grain-serve alone
- `just test`, `just t <cargo test args>` — the Rust tests
- `just fmt` — formats the Rust workspace (rustfmt) and the web and harness
  (oxfmt, as `.oxfmtrc.json` says: tabs, single quotes, 100 columns);
  `just lint` checks both, and clippy
- `just web <HUD url>`, `just web-build` — the web, below;
  `just hud <HUD checkout>` — a HUD server drawing it; `just ios` — the iOS
  app's Xcode project; `just android-build`, `just android-run` — the
  Android app built, and installed and started

## The web and the iOS and Android apps

grain.social is drawn by HUD, a server that answers each screen
as a tool call over MCP with a view resolved against the network's
records, and a renderer that draws it. `web/` is its pages, a SvelteKit
app (adapter-node) that renders every screen on the server, signed in or
out, and hydrates it: `web/grain.social.json` says Grain's tabs, routes,
look, page head's defaults and frame (its sidebar's Create, account and
links), HUD's shell (`@hud/shell`, a package of HUD's) draws the frame
and screens from it, one catch-all route turns a URL into its screen's call by those
routes, and the server calls HUD's `/mcp` at `HUD_INTERNAL_URL` for it.
`web/src` keeps only Grain's own: its routes, its session
(`web/src/lib/server`) and the shell's config (`web/src/lib/app.ts`).
HUD is the front door: it answers its own
paths (`/mcp`, `/oauth`, `/.well-known`, `/xrpc`, `/blob`, `/icon`, ...)
and hands every other request to the app (its `HUD_WEB`), compressed; in
front of HUD, Caddy gives grain-serve its own paths (hetzner-infra's
`stacks/grain`). `just web <url>` runs the app under `vite dev`, proxying
HUD's paths to the HUD server named. The browser holds only a session cookie (`__Host-grain-session`,
HUD's tokens sealed in it with `SESSION_SECRET`); its calls and uploads go
through the app's `/api/mcp` and `/api/upload`, and signing in and out are
the app's `/auth/*`. Once hydrated, the shell opens screens itself (SvelteKit
shallow history entries, each tab its own stack), reading a link's screen
ahead as it is hovered, pressed or shown.
A view's `head` (title, description, image, canonical, JSON-LD) is the
page's; signed-out pages are kept at the edge 30 seconds, an account's
never. A deploy leaves pages cached at the edge or open in tabs that name
the last build's `/_app/immutable` files: the image's entry, `web/serve.js`,
keeps each build's files in `ASSET_ARCHIVE` (a volume) for a week after a
newer build replaces it and answers them from there, and a tab that learns
of a deploy (SvelteKit's version check) loads its next screen anew.

`ios/` and `android/` are grain.social in HUD's native shell (HUD's
`docs/sdk.md`, "The native shell"): one web view running the site as it
is deployed, with what a page can't do done natively. Signing in goes
through the system's sign-in sheet (iOS) or an Auth Tab (Android), its
answer caught at `/auth/callback`, which grain.social's
`apple-app-site-association` (`webcredentials`) and `assetlinks.json`
vouch for. A photo comes from the system's picker or camera. grain.social's
links open in the app. Push is the page's: the app hands it the device's
token and a tapped notification, and `@hud/shell` registers the token with
the app file's `push` and opens the path a tap maps to. So the apps draw
nothing of their own, and a screen changed on the web is changed in them,
with no release. `ios/` is the next version of grain-ios (its bundle id,
its marketing version past grain-ios's); `just ios` writes its Xcode
project with XcodeGen, and `ios/README.md` says how to build and run it.
`android/` is the next version of grain-android (`social.grain`, its
versionCode past grain-android's); `just android-build` builds it with
Gradle, `just android-run` installs and starts it, and `android/README.md`
says more. None of them touches grain-serve. Work on them is pulls into
main, as for the rest; `web/` deploys from main, below.

Grain's views, the screens HUD resolves for it, live in `web/views/`
(`grain-*.json`, one per screen) and are edited here, not in HUD. Layout
repeated across views is written once as a part, in
`web/parts/grain.social.json` and used as `grain.social#<name>`, or, when
one view repeats it, in that view's own `parts` and used as `#<name>`
(HUD's `docs/views.md`, "Parts"). The words a view or part draws are
Grain's, written once a language in `web/words/grain.social/<lang>.json`
(`en.json` holds them all) and named in it as `{"$w": key}`, never as
literal text, so HUD draws each screen in its reader's language (HUD's
`docs/views.md`, "Words"). A key says where its word is and what it is
for, never what it says: `<view>.<element>.<prop>` (`followers.list.empty`,
`galleryView.deleteGallery.confirm`), a shared part's under
`parts.<part>.`, one key per place a word is used, so a translation can
differ by context; only words meaning the same everywhere share a key,
under `common.` (a report's reasons, moderation labels, a group's join
policy). The app file's text a person reads (its tabs' labels, its head,
its labels' names, its pages' titles and descriptions, the sign-in
screen's lines, the frame's action, account menu and footer links) is
words too, under `shell.` (`shell.tabs.home.label`,
`shell.signIn.title`), and a route's or the account picture's `tab` names
its tab by the same word (HUD's `docs/views.md`, "An app file's words").
The web's server reads the file in the page's language
(`web/src/lib/server/app.ts`, with @hud/shell's `appIn`) and hands it to
the page, so the browser hydrates the app the server drew. HUD loads `web/grain.social.json`,
`web/views/`, `web/parts/`, `web/words/` and `web/lexicons/` as an operator's app
through `HUD_APPS`, once, at startup, refusing to start on a bad one;
`HUD_WORKSPACE=off hud check web` runs that same load and names every
problem. So `just web` locally needs a HUD server started on them: `just
hud <HUD checkout>` runs `HUD_APPS=$PWD/web HUD_PORT=8787 cargo run -p
hud -- serve` in that checkout; restart it after editing a view or a part.

The app file says the HUD it needs (`"hud": ">=0.3.0"`): an older HUD
refuses it with that message alone. The web's deploy takes hud-grain to
that version with the app when it runs an older one, from HUD's release
of it, the binary the `web` and `e2e` checks ran (hetzner-infra's
`services/grain-web`, "A newer HUD"), so `just hud-version` is all a
change needing a newer HUD does here. A view using
a prop the deployed HUD may lack writes it `?prop`, which an older HUD
drops with a warning. The lexicons HUD checks the views and push against,
and serves them with in place of any it bundles, so a HUD that drops or
changes a bundled Grain lexicon cannot refuse the app, are `lexicons/`'s
own: `web/lexicons/social/grain` and `web/lexicons/org/atgrp` are links to
them, which HUD follows, and the deploy copies what they link to. The
app file, views and parts name HUD's JSON Schemas (`$schema`) at the tag
of that version (`v0.3.0`), or on a preview of HUD's latest release, for
an editor's completion.

The app file's `"kits": {"oldest": …}` is the oldest HUD kit an app build
Grain still serves carries (builds that send no version count as 0.2.0):
`hud check` warns where a view uses a component or prop newer than it with
no `{"$kit": …}` gate or `fallback` around it. Raise it as old builds age
out, beside `web/static/app-version.json`'s minimums.

A push to main touching `web/` or the lexicons it links to deploys it to
`https://grain.social`, which next.grain.social answers too
(`web-deploy.yml`, through `deploy/web-deploy.sh`): `web/` and those
lexicons go to grain's box, which builds `web/Dockerfile` there as a
candidate image (its `npm ci` fetching HUD's packages from knotless.dev),
then serves its app (`web/grain.social.json`, `web/views/`, `web/parts/`,
`web/pages/`, and the lexicons, the links followed) to the HUD in front of
it, `hud-grain`, once that HUD's own `hud check` passes them, restarted on
them, and rolls the app over to the new image with no gap. If hud-grain
refuses the views or the new app is not healthy, both go back to what ran
before and the deploy fails. hud-grain and the app's container,
`grain-web`, are hetzner-infra's (`services/hud`, `services/grain-web`).

The apps take HUD's published packages, of one version, from HUD's
registries on knotless (`knotless://chadtmiller.com/hud`, its
`docs/sdk.md`), which reading needs no login: `web/` the npm packages
`@hud/renderer`, `@hud/shell` and `@hud/shared` (`web/.npmrc` names the
registry for the `@hud` scope), `ios/` the Swift package `hud.HUDKit`'s
`HUDShell` (through the local package `ios/HUD`, as XcodeGen names no
registry package; `ios/HUD/.swiftpm/configuration/registries.json` names
the registry, and `just ios` copies it and the pins, `ios/Package.resolved`,
into the project's workspace, where Xcode reads them), and `android/`
`place.hud:shell` from the Maven registry (`settings.gradle.kts`). A
change to them is made in HUD. To take a new version, bump it in the
three places at once, `web/package.json` (with its lock),
`ios/HUD/Package.swift` (with `ios/Package.resolved`) and
`android/gradle/libs.versions.toml`'s `hud`, and the app file's `hud`
with them, and the `$schema` of the app file, each view and the parts
(HUD's JSON Schemas at that tag): `just hud-version <x.y.z>` does it all,
in a pull of its own that the checks build. Never edit the `@hud`
versions or pins by hand. Every package of `web/` is a devDependency, so
the build bundles them all and the image needs no `node_modules`.

A grain change that needs a fix in HUD:

1. Develop against HUD's code first: `just hud <HUD checkout>`, the
   checkout carrying the fix, and `just web`.
2. Open the fix as a pull on HUD, with its `.changeset/` file (HUD's
   AGENTS.md).
3. Once it lands on HUD's main, HUD publishes a preview of that commit
   within minutes, `<x.y.z+1>-main.<UTC commit time>.<sha12>`: the `@hud`
   packages, the Android shell (`place.hud:shell`) and the `hud` binary,
   not HUDKit.
4. On grain's branch, `just hud-version next` (the newest preview) or
   `just hud-version <preview>`: the `@hud` packages (exact), the app
   file's `hud` and the Android shell at it, the `$schema`s and HUDKit at HUD's
   latest release, as a preview has no tag and no HUDKit. The pull's
   checks run against that preview: its binary, or one built from its
   commit (`harness/hud-source.sh`). With no checkout, push the
   branch as `hud-version/<name>` too: its `hud-version` workflow prints
   the recipe's diff to commit (`.knotless/workflows/hud-version.yml`).
5. It may land on main and deploy on the preview, when the owner says a
   fix is needed fast. hud-grain runs that preview or newer first
   (hetzner-infra), else the deploy's `hud check` refuses the app and the
   deploy fails. A preview deploys only on a hud-grain with HUD's
   prerelease-comparison fix: before it, a HUD that is a preview refuses
   an app naming any other `hud`, and fails every `$kit` gate.
6. When HUD next releases, move to the release: `just hud-version
   <x.y.z>`. `just hud-version` refuses a preview older than HUD's
   latest release.

The `web` check (`.knotless/workflows/web.yml`) runs `oxfmt --check web
harness` (`just fmt` writes it), then `HUD_WORKSPACE=off
hud check web`, with the `hud` of the version the app file names
(`"hud": ">=0.3.0"`: 0.3.0, or a preview), fetched from HUD's release of it
(`harness/hud-binary.mjs`; for a version with none, built from HUD's tag
or a preview's commit, `harness/hud-source.sh`) and kept between runs, then
`web/check-apps.mjs` (Grain's own rules: view names, links, permission
sets, fonts), then svelte-check, its unit tests (`npm run
unit`, `node:test` over `web/src/**/*.test.ts`) and the SvelteKit build, on a
pull touching `web/`, the lexicons it links to, `harness/` or
`.oxfmtrc.json`; the `web-image` check
builds `web/Dockerfile` as the deploy does, with kaniko, the runners
having no docker daemon to ask. The deploy runs hud-grain's own `hud check`
on the apps before it swaps them. The iOS app builds only on a Mac, so no
check builds it: build it there before a pull that changes `ios/` or
HUDKit's version. The `android` check (`.knotless/workflows/android.yml`)
builds the Android app's debug build, as `just android-build` does, on a
pull touching `android/`.

Since grain.social became this app on 2026-12-01, browsers still send
grain-serve's old login cookies, `grain_session` and `grain_accounts`,
for up to 90 days: `web/src/lib/server/old-session.ts` reads them so
the sign-in screen offers "Continue as @handle" for each account they
name, and takes an account out of them once it signs in here. It is a
one-off of the switch: on 2027-03-01, delete it and its test, and their
uses in `web/src/routes/auth/signin/+page.server.ts` and
`web/src/routes/auth/callback/+server.ts`.

The old pages' service worker stays registered in the browsers that had
it, and asks `/service-worker.js` for an update about once a minute while
a page is open. Answered by the catch-all route, each was a page drawn as
the account, its sessions refreshed. `web/static/service-worker.js`
answers it instead with a worker that deletes the old one's caches and
unregisters itself; keep it while any browser may still have the old one.

## Groups and permissioned spaces

Groups run on group hosts (`org.atgrp`, such as group-host), over
permissioned spaces, as the Atmosphere Groups proposal has them:
grain-serve reads each group through a session as the group that an admin
of it gave Grain at its host, and its pool, `social.grain.group.pool`, at
its members' own PDSes (`docs/groups.md`, `harness/README.md`). The tests
run them on the reference PDS (`@atproto/pds`, above), the server grain
builds against.

## Photo writes always send `alt`

`@atproto/pds` validates writes against schemas compiled into the server, not
the ones grain.social publishes (`validateRecord` in
`packages/pds/src/repo/prepare.ts`). Its copy of `social.grain.photo` requires
`alt`, so a photo without it is refused. Send `alt: ""` when there is no
description.

The same goes for any schema change: publishing it does not reach these servers.
A write has to stay valid against the copy they ship until they upgrade.

## Minimum app versions

`web/static/app-version.json`, served at `https://grain.social/app-version.json`,
is the oldest build of each app grain.social still serves. grain-ios, grain-android
and the Android app's builds from before the native shell read it from grain.social
on launch and on returning to the foreground, and a build below its
minimum shows a full-screen "Update Grain" that cannot be dismissed. Each app
remembers the last minimum it read, so a blocked build stays blocked offline.
The native shells (`ios/`, `android/`) read it not: they run grain.social as
it is deployed, so only a build drawn natively needs telling to update.

The numbers are build numbers, not marketing versions: `ios.minimumBuild` is
`CFBundleVersion`, which Xcode Cloud's run counter writes when it archives
(`ios/README.md`, "Build numbers"), `android.minimumVersionCode` is `versionCode`
(`android/app/build.gradle.kts`). `0` blocks nothing. Raise one
only once the build it names is live in its store, or people are told to
install an update they cannot get. The new apps are grain-ios's and
grain-android's own (`social.grain.grain`, `social.grain`), numbered past
them: iOS from build 102 (Xcode Cloud's counter, shared with grain-ios's
builds, which reached 74, set past a Mac upload's 101), Android from
`versionCode` 16 (grain-android shipped 15). Once a shell's build is live in
its store, raise its minimum to it there, and every grain-ios, grain-android
or native-drawn build is asked to update.

## Production debugging

Production is a single Hetzner host, `167.233.237.163`. grain-serve runs
there as the compose project `/etc/grain-serve`, which
`.knotless/workflows/deploy.yml` deploys from main with `deploy/deploy.sh`
(`deploy/README.md`). Beside it, hetzner-infra's project `/etc/grain` runs
the PDS, imgproxy, porxie, Caddy and the pds.js check runner, and its
projects `/etc/hud-grain` and `/etc/grain-web` run the web (above).
Infrastructure lives in `~/code/hetzner-infra`; `docs/migration-plan.md`
there is the record of how it got that way.

```sh
just logs serve --since 2h 'select(.level == "WARN" or .level == "ERROR")'
just logs web --follow
just logs deploys     # each deploy's steps, from /var/log/grain-serve-deploy.log
ssh root@167.233.237.163 docker compose -f /etc/grain-serve/docker-compose.yml ps
curl -s https://grain.social/_status
```

### Querying the index

The index is `/mnt/data/grain-serve/index.db` on the host, mounted into the
containers as `/data/index.db`, one SQLite file in WAL mode. The image has
no `sqlite3`, but its Node has `node:sqlite`, so a query runs in a
throwaway container of the running image, as its own user (uid 1000, who
owns the directory):

```sh
docker run --rm -v /mnt/data/grain-serve:/data grain-serve:current node -e '
  const db = new (require("node:sqlite").DatabaseSync)("/data/index.db", { readOnly: true });
  db.exec("PRAGMA busy_timeout = 30000");
  console.table(db.prepare("SELECT COUNT(*) AS n FROM photo").all());
'
```

serve holds the write lock while indexing: open it read-only, and keep any
write small.

### What the appview cannot rebuild

The record tables (`gallery`, `photo`, `favorite`, `repo`, ...) are
re-derivable: backfill fetches them from the network. These are not:
`oauth_key` (`pds-client-auth-key` is the key grain-serve's client of group
hosts signs with: change it and every group's session is void; its `groups`
key is the groups secret, which signs the URLs of groups' pool pictures and
the tokens group hosts notify grain-serve with: change it and those out
there fail until renewed; its `atproto` key is the one its DID document
names, which signs the admissions it vouches for people to start groups
with: change it and those signed in the last thirty minutes fail),
`push_token`, `preference`, `notification_pref`,
`notification_seen`, `label`, `mute`, `report`, `story_view`,
`gallery_seen` (the galleries each account saw in its feeds, thirty days:
lose it and For You shows them again as unseen),
`space_support`, `group_session` (each group's session an admin of it gave
Grain at its host: lose it and the group is not connected until an admin
connects it again), `group_notice` (what a read of a group found it did to
an account, as notifications: not found again), `moderation_notice` (what
grain's moderators decided of an account's reports, account and records,
as notifications and its Moderation inbox: lose it and those are gone from
both), `group_galleries` (whether
an admin made a group with a pool public: lose it and such groups are
members-only again), `chat_left` (the conversations each account left,
and when: lose it and they are back in its Messages with all that was
said), `chat_muted` (those each muted: lose it and they push and count
again), `chat_takedown` (what an admin took down in a
conversation: lose it and those messages show again), `follow_denied`
(the follow requests each private account denied: lose it and they ask
again), `private_takedown` and `friends_takedown` (what an admin took
down in a private account's space, and in an account's close friends':
lose it and those records show again), `private_content_label` (the
labels grain gave a story in either, never served: lose it and those
stories show unlabeled), `story_video`
(which video at Bunny Stream holds each story's clip, `docs/video.md`:
lose it and those stories are their covers, their videos left at Bunny,
paid for, until deleted there by hand), `video_delete` (the videos at
Bunny Stream still to delete: lose it and those are left there, paid for,
until deleted by hand), `flag_change` (when each feature flag's state
changed, the only record of when one went on: lose it and the stats know
none of it before), `usage_call` and `usage_account` (the requests and
the accounts the stats count, `docs/observability.md`: lose them and
those days count none), and `takedown`, which is where an
admin takedown lives.

`takedown` is the trap: it reads as moderation bookkeeping beside tables
backfill fills again, but each row is administrator intent that nothing
reconstructs. Lose it and the accounts it names come back. `chat_takedown`,
`private_takedown` and `friends_takedown` are the same beside the
`chat_*`, `private_*` and `friends_*` tables a read of each space fills
again.

Backups run nightly to `/var/backups/grain` and offsite to Bunny; the PDS blob
bucket mirrors from R2 to Bunny weekly.

## SQLite datetime comparison gotcha

SQLite's `datetime('now', '-4 hours')` returns space-separated format (`2026-03-16 12:00:00`) while ISO timestamps use `T` separator (`2026-03-16T12:00:00Z`). String comparison breaks because `T` > space. Use `strftime` for correct comparisons:

```sql
-- WRONG: matches too many rows
WHERE created_at >= datetime('now', '-4 hours')

-- CORRECT: ISO format matches stored timestamps
WHERE created_at >= strftime('%Y-%m-%dT%H:%M:%fZ', 'now', '-4 hours')
```
