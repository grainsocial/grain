# harness

## Groups' world on this machine

`just groups <HUD checkout> [<group-host checkout>]` runs everything Groups
needs on this machine, fresh each time, and stops it all on ctrl-c
(`harness/groups.mjs`). It draws `web/`:

- the reference PDS and a PLC directory
  (`harness/pds.mjs`), with `alice.test`, `bob.test`, `carol.test` and
  `dave.test`, each with the password `password`;
- group-host 0.4.0, built from its checkout (`~/code/group-host` by default), as
  `did:web:opensocial.fyi`, its groups' handles under
  `.grain-groups.localtest.me`;
- grain-serve as `did:web:grain.social`, fed by a Jetstream of the PDS's and
  the host's firehoses, its images from a local CDN
  (`harness/groups-net.mjs`);
- a HUD server drawing `web/`, and the web on its dev server at
  **https://grain-world.localtest.me**.

Each part starts as soon as what it needs is up (the PDS and the dev
servers at once; the group host, HUD and the image CDN once the PDS is up;
Jetstream once the host is, then grain-serve), and the seed's people and
groups are made at once, each said with how long it took. It prints every
address, account and group. Logs go to `target/groups/logs`, and what it
made to `target/groups/world.json`.

The services keep the DIDs Grain's views name and listen here: HUD is told
where (`HUD_SERVICES`), the PDS too (`pds.mjs --services`), and group-host
takes its DID as `SERVICE_DID`, its console (group-host's `web/` on its dev
server) at `https://console.grain-groups.localtest.me` (`CONSOLE_URL`). Each
group's admin connects Grain to it (below): grain-serve, a confidential OAuth
client of the host, holds a session as the group that the admin approved in
the host's console, reads the group's spaces with it, and is told of their
changes at its notify endpoint. The host fetches grain-serve's client
document and calls that endpoint at `http://127.0.0.1:<port>`
(`--groups-url`), which it takes while it is on http itself; it trusts only
the web's CAs, so not portless's names. A browser starts connecting and
comes back at grain-serve's https name (`--connect-url`), as a view's link
must be https, and lands on the group's page in the shell (`--site-url`),
told `?connect=connected`, `refused` or `failed`. HUD trusts the local CA (`HUD_CA_CERTS`) and
loads grain-serve's pictures from the local CDN and the pictures of groups'
spaces from grain-serve itself at `https://grain-pictures.localtest.me`
(`--group-pictures`, `HUD_ORIGINS`), as HUD 0.25.0 does. Every screen is
drawn from what HUD, grain-serve and group-host answer.

### What it needs

- The harness's packages (`cd harness && npm ci`): their `@atproto/dev-env`
  runs `@atproto/pds` 0.6.1 or later, which serves permissioned spaces, its
  space URIs `at:space/<did>/<type>/<skey>`.
- group-host's harness packages (`cd <group-host>/harness && npm install`)
  for portless, and portless's proxy on 443, started once a boot:
  `PORTLESS_TLD=localhost,localtest.me PORTLESS_WILDCARD=1 PORTLESS_SYNC_HOSTS=0 npx portless proxy start -p 443`.
  It gives the shell, the image CDN and every group an https name under
  `localtest.me`, which public DNS resolves to 127.0.0.1, with a certificate
  from a CA in the system's trust store.
- Node at `harness/.node-version`, and the web's packages (`cd web && npm ci`).

### Seeded

As Grain's group views were drawn to, written through group-host's command (`atgrp`)
and its methods with service auth from each person's PDS:

| Group                | Handle                                        | Joining                                | Who                                                          |
| -------------------- | --------------------------------------------- | -------------------------------------- | ------------------------------------------------------------ |
| Rainshadow Riders    | `rainshadow-riders.grain-groups.localtest.me` | by request, members-only pool, 3 rules | alice admin, bob moderator, carol member, dave asked to join |
| Desert Bike Gang     | `desert-bike-gang.grain-groups.localtest.me`  | open, public                           | bob admin, alice member, dave invited                        |
| Cascade Night Riders | `night-riders.grain-groups.localtest.me`      | invite only, members-only pool         | carol admin                                                  |
| Gravel Grinders      | `gravel-grinders.grain-groups.localtest.me`   | by request, members-only pool          | alice admin, bob member                                      |

Each group has a picture and a description, in its `org.atgrp.about`
record (`atgrp profile set`), and Rainshadow Riders a website there too;
how it is joined is its `org.atgrp.config`. Rules are in the members space,
so only members read them. bob's moderator role holds
`include:org.atgrp.authModerate` and `space:*?collection=com.atproto.label.record`.
alice and bob have Grain profiles and galleries of photos (drawn here,
nothing fetched) on their PDS. A members-only pool is the space
`at:space/<group>/social.grain.group.pool/self`, which members read and write.

Each group but Gravel Grinders is connected to Grain by its admin as a
browser would: `/groups/connect?group=<did>` at grain-serve sends it to the
host's approval page, which sends it to the console; the admin signs in
there through their PDS (`harness/authorize.mjs`) and approves, and the host
sends it back to grain-serve (`connectGrain` in `groups-seed.mjs`). Gravel
Grinders is left not connected: grain-serve shows its profile
alone. Only a member whose roles configure the group connects it: one the
host lets approve without that, as bob in Gravel Grinders, comes back
`?connect=refused`, and grain-serve revokes the session it was given.

### Signing in

Open https://grain-world.localtest.me, Sign in, give `alice.test`, Continue at
HUD's page, then at the PDS's own page the password `password`, and
Authorize. Use a Chromium browser: the PDS is at `http://localhost:<port>`,
and Safari's WebKit refuses its secure cookies there, so its form says "The
data you submitted is invalid".

A group's profile (`/profile/<group handle>`) draws once grain-serve has
read it: at once for a connected group, and for one not as Jetstream
brings its declaration. A
member's write in a pool shows within moments, as the host tells
grain-serve of it; every group is read whole again hourly.

### Starting a group

The host starts groups only for its founders (`INVITE_REQUIRED=true`):
alice, bob and carol, who make the seed's groups, are its operators
(`HOST_ADMINS`), and so founders; dave is not, and is the one to try Start
a group as. Sign in as `dave.test`, open https://grain-world.localtest.me/groups
and press Start a group. grain-serve vouches for an account of any age here
(`--founder-age-days 0`, as every account is minutes old), to the host as
its own DID (`--group-host-did did:web:opensocial.fyi`), and the button
links to the console's `/new?admit=` (`--group-host-url
https://console.grain-groups.localtest.me`) with the admission it signed
as the page was drawn. The host takes grain-serve's admissions
(`FOUNDER_ISSUERS=did:web:grain.social`) and reads its `did.json`, which
names the key they're signed with, from grain-serve's port
(`DID_WEB_HOSTS=grain.social=127.0.0.1:<port>`).

### grain-serve's tests of groups

`crates/grain-serve/tests/groups/` (in the `spaces` module of the `serve`
test binary) starts group-host from the checkout `GRAIN_GROUP_HOST` names
(`target/debug/group-host` and `atgrp` built) per test, over the reference
PDS, and makes its groups as the seed does. Without `GRAIN_GROUP_HOST` they
pass trivially:

```sh
GRAIN_GROUP_HOST=~/code/group-host \
  GRAIN_ANSWERS=/tmp/answers GRAIN_PLANS=/tmp/plans cargo test -p grain-serve --test serve spaces::
node harness/answers.mjs /tmp/answers && node harness/plans.mjs /tmp/plans
```

### The network checks

`node harness/groups-checks.mjs` (with the world up) checks what the plan
stands on and prints each as passing or failing with what the servers said:
(a) the PDS proxies `org.atgrp` calls to the host with service auth, (b) HUD's
sign-in asks for and is granted the scope they need, and a call made with
that session goes through (sign in as alice first), (c) a member writes into
a group's members-only space and the host hears of it, (d) a photo's blob is
held by a space record, is not served to anyone by its CID, and the host
reads it.

`node harness/shared-session-check.mjs` checks Grain's shared session as a
group: an admin approving it at the console, its reads of the meta (`about`,
`config`), members (rules, roles, memberships, members' `confirmation`s) and
pool spaces, its sync, labels and narrowing, and dave reading his `inbox`
space (`at:space/<dave>/org.atgrp.inbox/self`), made by his app if missing.

### Walking every group screen

`node harness/groups-walk.mjs [--out <dir>]` (with a freshly seeded world up,
and `npm install` in `harness/` for Playwright) signs in as alice, bob, carol
and dave in Chromium, and signed out, and walks each group screen at 390 and
1440 wide: the group's profile in each standing, its ⋯ menus, its rules to
a member (and none to an outsider or anyone signed out, as rules are
members-only; joining asks no agreement first), its website from `about`,
and members; alice approving dave and making carol a moderator; carol posting a
members-only gallery through New gallery's Post to (its photo carrying camera
data), seen in the pool, on the gallery's page and in the Groups feed
(`/feeds/groups`); bob submitting a public gallery; dave's invite, taken up,
and his `group-admitted` notifications; Explore's groups; a person's group
pills; alice leaving a group; carol muting one. It shoots each to
`<screen>-<persona>-<phone|desktop>.png` in `~/Desktop/grain-groups/real`,
writes `walk.json` (each step, done or why not) and `index.html`, an overview
of the shots by screen. It acts on the world, so it runs once per seeding.

### The groups flows

`harness/groups-e2e` checks each state a group stands in, end to end, with
the world up (`cd harness && npx playwright test -c
groups-e2e/playwright.config.mjs`): an open group whose galleries are
public; an invite-only one with its pool, whose galleries no one else sees;
one not connected; one made public and members-only again, a public
gallery then moved into its pool; and a secret one (its face its members'
alone), with no pool, where nothing is posted, and with one, where posts go
in, it is never made public, and a public gallery submitted before moves
in. Each flow makes its own groups (`makeGroup` in `groups-seed.mjs`, the
run's mark in their handles and names), so it runs again on the same
world, and asserts what the screens show and what grain-serve answers. The
`e2e-groups` check (`.knotless/workflows/e2e-groups.yml`) runs it on the
runner over a world of its own.

### Parity: the same screens on the web, iOS and Android

`just parity [routes…]` (`parity/parity.mjs`; AGENTS.md, "Looking the same
on the web, iOS and Android") takes each route of `web/grain.social.json`
over this world, signed in as alice, on the web, the iOS simulator and the
Android emulator, and lays each screen's three side by side in
`target/parity/<route>-<scheme>.png`, with `index.html` showing them all.
It finds the world by the `groups.mjs` serving `grain-world.localtest.me`
(or `--world <world.json>`), and writes into it, once, what the routes need
that the seed lacks: a gallery of alice's with a place, a camera and
`#harbor` ("Harbor at first light"), a story, and bob's favorite of the
gallery.

- iOS: a booted iPhone simulator (`--sim <udid>`, else the first booted
  one). The script trusts portless's CA on it (`simctl keychain
  add-root-cert`), builds this checkout's Debug app (`--bundle`, by default
  `social.grain.parity`, beside the store's), signs it in once through
  `GrainUITests`' `testSignedIn` with the app launched `-signInVia <dir>`,
  so Chromium approves its request (the simulator's WebKit keeps no
  secure cookies of the PDS at `http://localhost`, as Safari's doesn't),
  and opens each screen by launching it `-open <path>`.
- Android: one emulator attached (`--serial`), a Google APIs image, which
  `adb root` takes. The script makes it reach the world: `adb reverse
  tcp:443 tcp:443` (`*.localtest.me` is 127.0.0.1 there too, so every
  name reaches portless's proxy; binding 443 takes root), `adb reverse` of
  the PDS's port, and portless's CA in the user store
  (`/data/misc/user/0/cacerts-added/<subject_hash_old>.0`), which the debug
  build and Chrome trust. It builds the debug build at grain.social's
  `android.minimumVersionCode` (the update gate reads it from there), points
  it at the world (`--es server`), signs it in through its sign-in screen
  and Chrome's tab, and opens each screen as its link's intent. Open
  Chrome once on a fresh emulator first: its first-run screens can hold
  the tab.

Each native screen is taken once three takes a moment apart match; the
simulator's appearance and the emulator's night mode follow each pass and
are put back after. The platforms go one after another, never two devices
drawing at once, and `--only` takes one in its turn: `--only ios` while the
simulator is yours, `--only android` later, each triptych showing what
this run left out as the last run took it (kept in
`target/parity/raw/<platform>/`). `--scheme dark` takes one pass, and
`--no-build` reinstalls what was built last.
