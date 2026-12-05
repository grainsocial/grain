# grain task runner. `just` on its own lists what is here.

# The stable toolchain's own binaries first: cargo finds its clippy and
# rustfmt on the PATH, where another install's (Homebrew's) can come first
# and lint with an older clippy than CI's check. As knotless's.
toolchain := `dirname "$(rustup which --toolchain stable cargo)"`
cargo := "env PATH='" + toolchain + ":" + env_var('PATH') + "' rustup run stable cargo"

# oxfmt, from the web's packages (`npm ci` in web/), over the web and the
# harness, as .oxfmtrc.json says; the web check runs it. As commons's.
oxfmt := "web/node_modules/.bin/oxfmt"
js := "web harness"

default:
    @just --list

# grain-serve, with the flags given: `just serve --index target/dev/index.db`.
serve *args:
    {{cargo}} run --release -p grain-serve -- {{args}}

# The Rust tests, against a reference PDS each test binary starts. CI
# runs these under the coverage gate (`cov`): here, `t` for a loop.
test:
    {{cargo}} test --workspace

# Formatting and clippy over the Rust workspace, as CI's check runs them,
# and the web's and harness's formatting, as the web check does.
lint:
    {{cargo}} fmt --all --check
    {{oxfmt}} --check {{js}}
    {{cargo}} clippy --workspace --all-targets -- -D warnings

# Formats the Rust workspace, the web and the harness.
fmt:
    {{cargo}} fmt --all
    {{oxfmt}} {{js}}

# What the coverage report leaves out: tests, the harness, examples and the
# standard library.
ignore := "(tests/|harness/|examples/|rustlib/)"

# The harness's packages (the reference PDS) and the coverage tools.
setup:
    cd harness && npm install --no-audit --no-fund
    rustup component add llvm-tools-preview --toolchain stable
    command -v cargo-llvm-cov >/dev/null || {{cargo}} install cargo-llvm-cov

# Rust tests; arguments go to `cargo test`, against the PDS `just pds` left
# running if there is one. CI runs these: here, only for a loop the runner
# is too slow for, with CARGO_BUILD_JOBS=2.
t *args:
    GRAIN_TEST_NET={{justfile_directory()}}/target/test-net.json {{cargo}} test --workspace {{args}}

# A reference PDS left running for tests to share, so each test binary
# need not start its own. Stop it with ctrl-c.
pds:
    mkdir -p target
    tail -f /dev/null | node harness/pds.mjs > target/test-net.json

# The tests under the coverage gate, harness/cov.json's, as CI's test
# check runs them. CI runs it: never here.
cov:
    node harness/cov.mjs '{{ignore}}'

# That the XRPC answers the last `cov` gathered are as their lexicons say,
# and that the check names wrong ones.
answers:
    harness/answers-test.sh
    node harness/answers.mjs target/llvm-cov-target/cov-report/answers

# That no query the last `cov` ran scans a table growing with the network,
# as SQLite would plan it at prod's size.
plans:
    node harness/plans.mjs target/llvm-cov-target/cov-report/plans

# grain.social end to end, as CI's e2e check runs it (harness/e2e): the
# web's build behind HUD, grain-serve as its appview, over the stock PDS,
# driven in Chromium; HUD's front on 443 through portless's proxy, as
# `just groups` has it (harness/README.md). `just e2e <HUD checkout>
# [<group-host checkout>]`, HUD's at the version web/grain.social.json
# names, its web built, on harness/.node-version's Node. CI runs it: here,
# only for a loop the runner is too slow for.
e2e hud group_host=(env_var('HOME') + "/code/group-host"):
    {{cargo}} build -p grain-serve --bin grain-serve
    cd {{hud}} && {{cargo}} build -p hud
    cd web && npm run build
    hud="$(cd {{hud}} && pwd)/target/debug/hud"; portless="$(cd {{group_host}} && pwd)/harness/node_modules/.bin/portless"; cd harness && E2E_HUD="$hud" E2E_PORTLESS="$portless" npx playwright test -c e2e/playwright.config.mjs

# Builds grain-serve's image on a host and restarts it there
# (deploy/README.md).
deploy *args:
    deploy/deploy.sh {{args}}

# What grain-serve logs on the host: `just logs serve 'select(.duration_ms > 1000)'`
# (deploy/logs.sh, deploy/README.md).
[positional-arguments]
logs *args:
    deploy/logs.sh "$@"

# The lexicons: goat's lint (github.com/bluesky-social/goat), less the
# warnings kept on purpose; what that lint does not see; and that they only
# grow from main's (harness/lexicons.mjs), as CI's lexicons check runs it.
lex:
    node harness/lexicons.mjs

# grain.social's web (web/), its SvelteKit server under `vite dev`,
# redrawn as its source changes, at http://localhost:5191: its pages call
# the HUD server named (HUD_INTERNAL_URL), and HUD's own paths (/mcp,
# /oauth, /xrpc, /blob and the rest) are proxied to it, as HUD in front of
# the pages answers them in production: `just web
# https://next.grain.social`, or one on this machine. Signing in takes a
# HUD whose HUD_PUBLIC_URL is this server's origin, with OAuth on.
web hud="http://localhost:8787":
    cd web && npm ci --no-audit --no-fund && HUD_INTERNAL_URL={{hud}} npx vite dev

# A HUD server on 8787 drawing Grain from web/ (HUD_APPS), for `just web`:
# `just hud <HUD checkout>`. It reads the views at startup, so restart it
# after changing one.
hud checkout:
    cd {{checkout}} && HUD_APPS={{justfile_directory()}}/web HUD_PORT=8787 cargo run -p hud -- serve

# Groups' world on this machine (harness/groups.mjs, harness/README.md):
# the reference PDS and PLC, group-host, grain-serve, HUD and the web at
# https://grain-world.localtest.me, seeded, each start empty, all stopped
# by ctrl-c. `just groups <HUD checkout> [<group-host checkout>]`; each is
# built first, one at a time.
groups hud group_host=(env_var('HOME') + "/code/group-host"):
    {{cargo}} build -p grain-serve
    cd {{hud}} && {{cargo}} build -p hud
    cd {{group_host}} && {{cargo}} build -p group-host -p atgrp
    hud="$(cd {{hud}} && pwd)/target/debug/hud"; host="$(cd {{group_host}} && pwd)"; cd harness && node groups.mjs --hud "$hud" --group-host "$host"

# grain.social's web, checked, unit tested and built into web/build
# (`node build` runs them), as the web check builds it.
web-build:
    cd web && npm ci --no-audit --no-fund && npm run check && npm run unit && npm run build

# The iOS app's project, ios/Grain.xcodeproj, from ios/project.yml, as
# grain-ios's: its team and bundle id from APPLE_TEAM_ID and BUNDLE_ID, or
# grain-ios's own; the server its Release builds call from GRAIN_SERVER, or
# https://grain.social, which Debug builds call too.
ios:
    cd ios && APPLE_TEAM_ID=${APPLE_TEAM_ID:-YN68LN9T7Z} BUNDLE_ID=${BUNDLE_ID:-social.grain.grain} GRAIN_SERVER=${GRAIN_SERVER:-https://grain.social} xcodegen generate

# The Android app's project set up, as `just ios` sets up iOS's:
# android/local.properties naming the Android SDK (ANDROID_HOME, else
# Android Studio's on a Mac). Needs a JDK 17.
android:
    test -f android/local.properties || echo "sdk.dir=${ANDROID_HOME:-$HOME/Library/Android/sdk}" > android/local.properties

# The Android app's debug build (android/app/build/outputs/apk/debug), with
# HUD's Android kit from HUD's Maven registry.
android-build: android
    cd android && ./gradlew :app:assembleDebug --console=plain -q

# The debug build installed on the running emulator or the one device
# attached, and started; `just android-run http://10.0.2.2:8787` calls that
# HUD server from then on (`just android-run ""` goes back to the build's,
# grain.social unless `-Pserver` named another).
android-run server="-": android
    cd android && ./gradlew :app:installDebug --console=plain -q
    adb shell am start -n social.grain.debug/social.grain.MainActivity {{ if server == "-" { "" } else { "--es server '" + server + "'" } }}

# The same screens on the web, iOS and Android, side by side
# (harness/parity/parity.mjs): each route of web/grain.social.json, or those
# named (`just parity messages /profile/bob.test`), signed in as alice.test
# on the local world (`just groups`), dark and light, the iOS and Android
# apps built from this checkout and installed on the booted simulator and
# the emulator, into target/parity/<route>-<scheme>.png and its index.html.
# `--only web,ios`, `--scheme dark`, `--sim <udid>`, `--serial <adb serial>`,
# `--no-build` and `--as bob` say otherwise.
parity *args: android
    node harness/parity/parity.mjs {{args}}

# The release build, signed with the upload key (android/RELEASE.md),
# installed as social.grain on the device attached and started: R8's
# release-only failures show here before Play has the bundle.
android-release-run: android
    cd android && ./gradlew :app:installRelease --console=plain -q
    adb shell am start -n social.grain/social.grain.MainActivity

# Asks the android-release workflow to release main to Google Play
# (android/RELEASE.md): built with the next versionCode, signed with the
# upload key, submitted to a track. `just android-release` to internal;
# a build Play holds moved on, nothing built: `just android-release
# production "" 18` to everyone at once, or a staged rollout's fraction
# second, `just android-release production 0.2 18`. Release notes fourth.
android-release track="internal" rollout="" version_code="" notes="":
    knotless run rerun knotless://grain.social/grain --ref refs/heads/main --workflow android-release -e TRACK={{quote(track)}} {{ if rollout == "" { "" } else { "-e ROLLOUT=" + quote(rollout) } }} {{ if version_code == "" { "" } else { "-e VERSION_CODE=" + quote(version_code) } }} {{ if notes == "" { "" } else { "-e NOTES=" + quote(notes) } }}
    @echo "knotless run list knotless://grain.social/grain --ref refs/heads/main --workflow android-release --log"

# Asks the ios-release workflow to act on the App Store (ios/README.md,
# "App Store"): `just ios-release status`, `just ios-release submit "<What's
# New>"` (TestFlight's newest build, for review), `just
# ios-release release`, `just ios-release complete`. More of its variables
# after: `just ios-release submit "<notes>" -e MANUAL=1 -e DRY_RUN=1`.
ios-release action="status" notes="" *vars:
    knotless run rerun knotless://grain.social/grain --ref refs/heads/main --workflow ios-release -e ACTION={{quote(action)}} {{ if notes == "" { "" } else { "-e NOTES=" + quote(notes) } }} {{vars}}
    @echo "knotless run list knotless://grain.social/grain --ref refs/heads/main --workflow ios-release --log"

# HUD's version, the one its registries' packages are taken at, moved in
# the three places that take them: web/'s @hud packages (package.json and
# its lock), ios/'s hud.HUDKit (ios/HUD/Package.swift and the pins,
# ios/Package.resolved) and android/'s hudkit (gradle/libs.versions.toml's
# `hud`); and the app file's `hud` with them, the HUD the checks run for
# `hud check` and the flows, and the `$schema` of the app file, of each
# view and of the parts, HUD's JSON Schemas at that version's tag: `just
# hud-version 0.3.0`.
#
# Or a preview of HUD, published from each commit to HUD's main
# (`0.41.1-main.<UTC commit time>.<sha12>`), or `next`, the newest one
# (the highest @hud/shell HUD's registry has, which keeps no dist-tags):
# the @hud packages (exact), the app file's `hud` and hudkit at it; the
# `$schema`s and HUDKit at HUD's latest release, as a preview has no tag
# and no HUDKit. A preview older than that release is refused for the
# release.
hud-version version:
    #!/usr/bin/env bash
    set -euo pipefail
    # The version asked for (`next`: the highest, a preview), and the
    # latest release, by semver over the versions HUD's registry has.
    read -r version release < <(HUD_VERSIONS=$(cd web && npm view @hud/shell versions --json) node -e '
        const [asked] = process.argv.slice(1);
        const release = /^\d+\.\d+\.\d+$/;
        const preview = /^\d+\.\d+\.\d+-main\.\d{14}\.[0-9a-f]{12}$/;
        const cmp = (a, b) => {
            const [x, p = ""] = a.split("-"), [y, q = ""] = b.split("-");
            const n = x.split(".").map(Number), m = y.split(".").map(Number);
            return n[0] - m[0] || n[1] - m[1] || n[2] - m[2] || !p - !q || (p < q ? -1 : p > q ? 1 : 0);
        };
        const all = [].concat(JSON.parse(process.env.HUD_VERSIONS)).filter((v) => release.test(v) || preview.test(v)).sort(cmp);
        const latest = all.filter((v) => release.test(v)).at(-1);
        const quit = (why) => { console.error(why); process.exit(1); };
        const version = asked === "next" ? all.at(-1) : asked;
        if (asked === "next" && !preview.test(version))
            quit(`HUD has published no preview since its release ${latest}: nothing changed`);
        if (!release.test(version) && !preview.test(version))
            quit(`${version}: neither a release (x.y.z), a preview (x.y.z-main.<time>.<sha12>) nor next`);
        if (!all.includes(version)) quit(`HUD has published no ${version}`);
        if (preview.test(version) && cmp(version, latest) < 0)
            quit(`HUD ${latest} is released since preview ${version}: take it, just hud-version ${latest}`);
        console.log(version, release.test(version) ? version : latest);
    ' {{quote(version)}})
    if [ "$version" = "$release" ]; then
        range="^$version" exact=""
    else
        range="$version" exact="--save-exact"
    fi
    (cd web && npm install --save-dev $exact --no-audit --no-fund "@hud/renderer@$range" "@hud/shell@$range" "@hud/shared@$range")
    sed -i.bak -E 's/^([[:space:]]*"hud": ">=)[^"]*"/\1'"$version"'"/' web/grain.social.json
    sed -i.bak -E 's/^hud = "[^"]*"/hud = "'"$version"'"/' android/gradle/libs.versions.toml
    sed -i.bak -E 's#(/hud/raw/v)[^/]*(/schemas/json/)#\1'"$release"'\2#' web/grain.social.json web/views/*.json web/parts/*.json
    sed -i.bak -E 's/(id: "hud\.HUDKit", exact: ")[^"]*"/\1'"$release"'"/' ios/HUD/Package.swift
    sed -i.bak -E 's/("version" : ")[^"]*"/\1'"$release"'"/' ios/Package.resolved
    rm web/grain.social.json.bak web/views/*.json.bak web/parts/*.json.bak ios/HUD/Package.swift.bak ios/Package.resolved.bak android/gradle/libs.versions.toml.bak
    echo "HUD $version: web's @hud packages ($range), the app file's hud (>=$version), android's hudkit"
    echo "HUD $release: the \$schemas (v$release) and iOS's hud.HUDKit"
    if [ "$release" != "$version" ]; then
        echo "$version is a preview of HUD; once HUD releases past it: just hud-version <that release>"
    fi
