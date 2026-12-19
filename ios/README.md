# Grain on iOS

The next version of grain-ios (`social.grain.grain`, marketing version 14):
grain.social in one web view, on HUD's native shell (`HUDShell`, a product of
`hud.HUDKit` from HUD's Swift registry; HUD's `docs/sdk.md`, "The native
shell"). The page draws every screen, as it does in a browser; the shell does
what a page can't: signing in through the system's sign-in sheet, push, the
icon's badge, and grain.social's links. Nothing of Grain's screens is in the
app, so a change to grain.social reaches it as the site deploys, with no
build.

- `Grain/GrainApp.swift`: the app, HUDShell's `ShellView` over a `Shell`
  that opens the site (below, "Generate, build, launch") with its sign-in
  callback at `/auth/callback`, and `ShellAppDelegate` as its app
  delegate, handing the shell APNs's token and the notifications tapped.
- `Grain/Debug.entitlements`, `Grain/Release.entitlements`: what each
  configuration is signed with (below, "Sign-in", "Push").
- `Grain/GrainLaunch.swift`: the launch screen `ShellView` keeps up until the
  first page can be seen: "grain" rising in letter by letter on Grain's
  background, then a bar sweeping under it while the page is still on its
  way. `UILaunchScreen` is that background alone (`LaunchBackground`), so
  the one carries on from the other; `Grain/Syne-ExtraBold.ttf`
  (`UIAppFonts`) is grain.social's wordmark's font.
- `Grain/Assets.xcassets`: Grain's own AppIcon, copied from grain-ios; the
  home screen names it Grain (`CFBundleDisplayName`); and `LaunchBackground`,
  web/grain.social.json's background, light and dark.
- `HUD/`: a local package depending on `hud.HUDKit` from HUD's Swift registry,
  its product `HUDShell`, as XcodeGen names no registry package; its
  `.swiftpm/configuration/registries.json` names the registry for the `hud`
  scope. `project.yml`'s `postGenCommand` copies that and the pins,
  `Package.resolved`, into the project's workspace, where Xcode reads them;
  `just hud-version` moves the version.
- `ci_scripts/ci_post_clone.sh`: Xcode Cloud's hook, generating the project as `just ios` does.
- `tools/app_store.py`: TestFlight's build submitted to the App Store and released, over the App Store Connect API (below, "App Store").

## Generate, build, launch

With [XcodeGen](https://github.com/yonaskolb/XcodeGen) and a booted
simulator, from the repository's root:

```sh
just ios        # xcodegen generate, with APPLE_TEAM_ID and BUNDLE_ID set
open ios/Grain.xcodeproj
```

or, from `ios/`, to build and launch without Xcode:

```sh
xcodebuild -project Grain.xcodeproj -scheme Grain -configuration Debug \
  -destination "platform=iOS Simulator,id=$(xcrun simctl list devices booted | grep -oE '[0-9A-F-]{36}' | head -1)" \
  -derivedDataPath ../target/grain-ios build
xcrun simctl install booted ../target/grain-ios/Build/Products/Debug-iphonesimulator/Grain.app
xcrun simctl launch --terminate-running-process booted social.grain.grain \
  -server http://localhost:5191
```

Its bundle id is grain-ios's, so installing it replaces grain-ios's app on
that simulator; `BUNDLE_ID=social.grain.next just ios` generates one that
installs beside it.

The app opens its build's site, the `GRAIN_SERVER` build setting
(`project.yml`, in Info.plist as `GrainServer`): Debug builds open
`https://grain.social`; Release builds open what `GRAIN_SERVER` was when the
project was generated, which `just ios` and Xcode Cloud
(`ci_scripts/ci_post_clone.sh`) make `https://grain.social` unless the
environment sets another. A Debug build launched with `-server <url>` opens
that one instead, as grain.social's web on this Mac (`just web`) is
`-server http://localhost:5191`. In Debug the page can be inspected from
Safari's Develop menu.

## Sign-in

The page signs in as it does in a browser, but its OAuth authorization
(`/oauth/authorize`) opens in the system's sign-in sheet
(`ASWebAuthenticationSession`), with Safari's saved passwords, passkeys and
sessions, and its answer, `https://grain.social/auth/callback`, is loaded
back in the web view, where grain.social finishes the sign-in. The sheet
takes an `https` callback only from an app the site vouches for: the
app's `webcredentials:grain.social`, and grain.social's
`apple-app-site-association` naming the app under `webcredentials`. Debug
builds carry it too (`Grain/Debug.entitlements`), or they could not sign
in through the sheet. Before iOS 17.4, which the app still runs on (its
deployment target is 17.0), sign-in stays in the web view.

## Links

A grain.social link opens the app (`applinks:grain.social`, in both
configurations), which loads it in the web view; a link to anywhere else
opens outside the app. `xcrun simctl openurl booted
https://grain.social/<path>` opens one on a simulator.

## Push

The page does the asking and registering, as HUD's `@hud/shell` does in
the shell (`docs/sdk.md`, "The bridge"): once an account is signed in the
shell asks to send notifications the first time, and hands the page the
device's APNs token, which the page registers with grain-serve as the
account in use (`web/grain.social.json`'s `push`:
`social.grain.notification.registerPush`, `platform` `ios`, `appId` the
bundle id), unregistering it as the account goes. A tapped notification's
fields go to the page, which opens the route its `push.open` maps
grain-serve's payload to: a gallery's (`/profile/{did}/gallery/{rkey}`), a
story's, or for a follow the account's profile. The page tells the shell
Notifications' unread count, which badges the icon.

Release builds (TestFlight, the App Store) carry `aps-environment`
`production`, as grain-ios's did: grain-serve pushes through APNs's
production gateway (topic `social.grain.grain`). Debug builds carry no
`aps-environment`, so pushes reach TestFlight and App Store builds, not
Debug ones, and a simulator's token (APNs's sandbox) is no use to
grain-serve. `xcrun simctl push booted social.grain.grain <file.apns>` shows
a notification on a simulator, `{"aps": {...}, "type": "follow", "did": …}`
as grain-serve sends it, once the app may notify; tapped, it opens in the
page.

## TestFlight

Xcode Cloud archives the app for TestFlight: the Grain Social app's
product, workflow "TestFlight (grain)", on `github.com/grainsocial/grain`,
the mirror `mirror.yml` fast-forwards from knotless. It starts when main
changes `ios/`, runs `ci_scripts/ci_post_clone.sh`, archives
`ios/Grain.xcodeproj`'s `Grain` scheme with Xcode 26.6, and its post-action
"TestFlight Internal Testing" gives each build to the Devs group. Its start
conditions and actions are edited in App Store Connect (or the API), not
here. grain-ios's own workflow, "TestFlight", is disabled.

Devs' own setting to get every build gave it none (they stayed
`READY_FOR_BETA_TESTING`), and a workflow of ours that waited on Apple for
each build held the runner every deploy runs on for up to an hour; the
post-action does it with neither. By hand: `just ios-release distribute ""
-e GROUP=Devs` (the newest, or `-e BUILD=<number>`), and `just ios-release
groups` says where each build is.

## Versions

App Store Connect takes no more builds of a version once it is approved,
nor of any below it, and the version approved is the build's TestFlight
version as well as the App Store version's own number: App Store version 12
shipped build 109, of 13, which closed 13. So Xcode Cloud archives
`project.yml`'s `MARKETING_VERSION`, or the one after the newest approved of
either kind, whichever is higher: `ci_scripts/marketing-version.swift` asks
the App Store Connect API, and `ci_post_clone.sh` writes the answer into
`project.yml` before XcodeGen reads it. Approving a build of 14 makes the
next build 15, with no commit. Raise `MARKETING_VERSION` by hand only to
jump further ahead.

It asks as an App Store Connect API key (Users and Access → Integrations →
App Store Connect API; the App Manager role reads versions) that the
workflow's environment holds as secrets: `ASC_KEY_ID`, `ASC_ISSUER_ID`, and
`ASC_PRIVATE_KEY`, the downloaded `.p8`'s contents. Without them, or should
the API fail, the build log says why (`marketing-version:`) and the build
takes `project.yml`'s version, as before.

## App Store

From TestFlight to the App Store is the `ios-release` workflow
(`.knotless/workflows/ios-release.yml`), asked for at main, which runs
`tools/app_store.py` over the App Store Connect API on a Linux runner:

```sh
just ios-release status                     # each version's state, the newest builds
just ios-release submit "What changed"      # for review
just ios-release release                    # an approved version held with -e MANUAL=1
just ios-release complete                   # a phased release to everyone now
```

`submit` takes the newest build Apple has processed (waiting up to 20
minutes for one still processing; `-e BUILD=<n>` names another) and the
App Store version of its own TestFlight version, made unless one is there
to edit, so the two numbers never part as 12 and 13 did (above). It sets
What's New to the notes for every localization and submits it for review,
to be released to everyone once Apple approves it (`-e PHASED=1` over
seven days; `-e MANUAL=1` holds it for `release`). `-e
DRY_RUN=1` finds all it would use and changes nothing. A build of a version
approved already is refused: Xcode Cloud's next build is of the one after.

It runs as the same key Xcode Cloud asks with, sealed to ci.knotless.dev
and to main as `ASC_KEY_ID`, `ASC_ISSUER_ID` and `ASC_PRIVATE_KEY` (the
workflow's head has the commands); that key's App Manager role submits and
releases too. From a checkout, the same three in the environment run
`python3 tools/app_store.py` from `ios/`.

## Build numbers

`CFBundleVersion` is the build number `web/static/app-version.json`'s
`ios.minimumBuild` compares, across this app and grain-ios's, both
`social.grain.grain`. This app reads no minimum (it runs grain.social as it
is deployed: AGENTS.md, "Minimum app versions"), but raising the minimum to
one of its builds is what asks every grain-ios user to move to it, and that
works only if its number is above every grain-ios build's.

Xcode Cloud writes its own run counter into `CFBundleVersion` when it
archives, whatever `CURRENT_PROJECT_VERSION` (100) says, and that counter
is the product's, shared with grain-ios's workflow: grain-ios's builds
reached 74, and an upload from a Mac took 101, so the counter was set to go
on from 102 (App Store Connect → Xcode Cloud → Settings → Build Number).
Don't upload from a Mac as well: a number it takes that Xcode Cloud's
counter has not passed is one the counter's later builds fall below. Raise
the minimum to this app's build only once it is live on the App Store
(AGENTS.md, "Minimum app versions").

## Walk it

There are no UI tests: the screens are grain.social's, walked in a browser
(`harness/README.md`). On a simulator, launch the app (above) and walk it
by hand; signing in needs the sheet, so a site whose `webcredentials` name
the app (grain.social).

None of this runs on grain's runners, which are Linux.
