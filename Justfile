# grain task runner. `just` on its own lists what is here.

# The stable toolchain's own binaries first: cargo finds its clippy and
# rustfmt on the PATH, where another install's (Homebrew's) can come first
# and lint with an older clippy than CI's check. As knotless's.
toolchain := `dirname "$(rustup which --toolchain stable cargo)"`
cargo := "env PATH='" + toolchain + ":" + env_var('PATH') + "' rustup run stable cargo"

# Appview the live-data dev server reads from.
appview := "https://grain.social"

default:
    @just --list

# The web against grain-serve here: grain-serve on 2600, keeping its index
# in target/dev and fed from Jetstream, and the pages, redrawn as their
# source changes, at http://127.0.0.1:3000, which hands grain-serve its
# paths (vite.config.ts). Logging in takes a public URL a PDS can fetch the
# client metadata from: `just dev https://<a tunnel to :3000>`.
dev public="http://127.0.0.1:3000":
    #!/usr/bin/env bash
    set -euo pipefail
    mkdir -p target/dev
    {{cargo}} build -p grain-serve
    target/debug/grain-serve --index target/dev/index.db --public-url '{{public}}' \
      --jetstream wss://jetstream.us-west.bsky.network &
    trap 'kill $!' EXIT
    npm run dev

# The pages against a deployed grain-serve, for looking at UI changes
# against real data: read as anyone there, so what needs a session (logging
# in, notifications, writes) takes `just dev` (vite.config.ts).
dev-live target=appview:
    GRAIN_SERVE_URL={{ target }} npm run dev

# grain-serve, with the flags given: `just serve --index target/dev/index.db`.
serve *args:
    {{cargo}} run --release -p grain-serve -- {{args}}

# The web pages, built into build/: the SvelteKit app in web/, under
# adapter-node.
web:
    npm run build

# The pages, from build/, reading from a `just serve` on its default port,
# as the image runs them (deploy/docker-compose.yml).
pages: web
    HOST=127.0.0.1 PORT=2601 GRAIN_SERVE_URL=http://127.0.0.1:2600 HOST_HEADER=x-forwarded-host PROTOCOL_HEADER=x-forwarded-proto node build

# The Rust tests, against a reference PDS each test binary starts. CI
# runs these under the coverage gate (`cov`): here, `t` for a loop.
test:
    {{cargo}} test --workspace

# Formatting and clippy over the Rust workspace, as CI's check runs them.
lint:
    {{cargo}} fmt --all --check
    {{cargo}} clippy --workspace --all-targets -- -D warnings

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

# The pages end to end, as CI's e2e check runs them (harness/e2e): grain-serve
# and the web's build, driven in Chromium over the stock PDS. CI runs it:
# here, only for a loop the runner is too slow for.
e2e:
    {{cargo}} build -p grain-serve --bin grain-serve
    npm run build
    cd harness && env -u GRAIN_DEV_ENV npx playwright test -c e2e/playwright.config.mjs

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

# The next grain.social (next/), its SvelteKit server under `vite dev`,
# redrawn as its source changes, at http://localhost:5191: its pages call
# the HUD server named (HUD_INTERNAL_URL), and HUD's own paths (/mcp,
# /oauth, /xrpc, /blob and the rest) are proxied to it, as HUD in front of
# the pages answers them in production: `just next
# https://next.grain.social`, or one on this machine. Signing in takes a
# HUD whose HUD_PUBLIC_URL is this server's origin, with OAuth on.
next hud="http://localhost:8787":
    cd next && npm ci --no-audit --no-fund && HUD_INTERNAL_URL={{hud}} npx vite dev

# A HUD server on 8787 drawing Grain from next/ (HUD_APPS), for `just next`:
# `just hud <HUD checkout>`. It reads the views at startup, so restart it
# after changing one.
hud checkout:
    cd {{checkout}} && HUD_APPS={{justfile_directory()}}/next HUD_PORT=8787 cargo run -p hud -- serve

# Groups' world on this machine (harness/groups.mjs, harness/README.md):
# the spaces alpha's PDS and PLC, group-host, grain-serve, HUD and the next
# shell at https://grain-world.localtest.me, seeded, each start empty, all
# stopped by ctrl-c. `just groups <HUD checkout> [<group-host checkout>]`,
# GRAIN_DEV_ENV naming the alpha's dev-env; each is built first, one at a time.
groups hud group_host=(env_var('HOME') + "/code/group-host"):
    {{cargo}} build -p grain-serve
    cd {{hud}} && {{cargo}} build -p hud
    cd {{group_host}} && {{cargo}} build -p group-host -p atgrp
    hud="$(cd {{hud}} && pwd)/target/debug/hud"; host="$(cd {{group_host}} && pwd)"; cd harness && node groups.mjs --hud "$hud" --group-host "$host"

# The next grain.social's pages, checked, unit tested and built into
# next/build (`node build` runs them), as the next check builds them.
next-build:
    cd next && npm ci --no-audit --no-fund && npm run check && npm run unit && npm run build

# The iOS app's project, ios/Grain.xcodeproj, from ios/project.yml, as
# grain-ios's: its team and bundle id from APPLE_TEAM_ID and BUNDLE_ID, or
# grain-ios's own; the server its Release builds call from GRAIN_SERVER, or
# https://grain.social, the App Store's (Debug builds call next.grain.social).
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
# next.grain.social unless `-Pserver` named another).
android-run server="-": android
    cd android && ./gradlew :app:installDebug --console=plain -q
    adb shell am start -n social.grain.debug/social.grain.MainActivity {{ if server == "-" { "" } else { "--es server '" + server + "'" } }}

# HUD's version, the one its registries' packages are taken at, moved in
# the three places that take them: next/'s @hud packages (package.json and
# its lock), ios/'s hud.HUDKit (ios/HUD/Package.swift and the pins,
# ios/Package.resolved) and android/'s hudkit (gradle/libs.versions.toml's
# `hud`); and the app file's `hud` with them, the HUD the next check builds
# for `hud check`, and the `$schema` of the app file, of each view and of
# the parts, HUD's JSON Schemas at that version's tag: `just hud-version 0.3.0`.
hud-version version:
    cd next && npm install --save-dev --no-audit --no-fund @hud/renderer@^{{version}} @hud/shell@^{{version}} @hud/shared@^{{version}}
    sed -i.bak -E 's/^([[:space:]]*"hud": ">=)[^"]*"/\1{{version}}"/' next/grain.social.json
    sed -i.bak -E 's#(/hud/raw/v)[^/]*(/schemas/json/)#\1{{version}}\2#' next/grain.social.json next/views/*.json next/parts/*.json
    sed -i.bak -E 's/(id: "hud\.HUDKit", exact: ")[^"]*"/\1{{version}}"/' ios/HUD/Package.swift
    sed -i.bak -E 's/("version" : ")[^"]*"/\1{{version}}"/' ios/Package.resolved
    sed -i.bak -E 's/^hud = "[^"]*"/hud = "{{version}}"/' android/gradle/libs.versions.toml
    rm next/grain.social.json.bak next/views/*.json.bak next/parts/*.json.bak ios/HUD/Package.swift.bak ios/Package.resolved.bak android/gradle/libs.versions.toml.bak
