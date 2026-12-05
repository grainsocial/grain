# Grain on iOS

The next version of grain-ios (`social.grain.grain`, marketing version 14),
the iOS counterpart of the web shell in `web/`: Grain's tabs along the foot
(Home, Explore, Notifications, Messages, Profile), each a navigation stack of HUD's
server-resolved views drawn natively by HUDKit (`hud.HUDKit`, from HUD's Swift registry),
its tool calls made on a HUD server's `/mcp`. Its tabs and look come from
`web/grain.social.json`, as the web shell's do. Signed out, it browses as a
guest; Sign in goes through the server's OAuth.

- `Grain/GrainApp.swift`: the app, its tab bar and each tab's stack; its app delegate, HUDKit's `PushAppDelegate`; grain.social links opened as their routes.
- `Grain/Shell.swift`: the server, the accounts kept on the device and the one in use, each tab's levels, signing in and out, switching accounts, push, and opening a route's path. Settings' Accounts lists every account kept (in the order first kept, each its picture, name and handle as its own profile answered, read with its own tokens and kept 10 minutes, as `frame.account.picture` says), the one in use ticked; a tap on another switches to it, Add account signs in to one more (one kept already has its tokens replaced, no second row), and Sign out (or Delete account's) leaves the account used before it. Signing in, out or switching starts every tab afresh, as the web loads its page anew: no screen, last tree, read-ahead, badge or open form of the account before is drawn again. A level opened again draws its tree as last drawn at once (HUDKit's `LastTree`: the account's own, at most 10 minutes old) while its call is read afresh; a write lets the account's go.
- `Grain/LevelScreen.swift`: one level, its view drawn by HUDKit's TreeView, and how a view's context is wired. Each time a level shows (opened, gone back to, its tab chosen again) it is read afresh, a thin line moving under the bar meanwhile, the answer drawn in place where it was scrolled, with the pages loaded past the first kept after it. While it shows, a tree with `events` (a conversation, the inbox) is read again in place as the app's event source (`events`, HUDKit's `EventLoop`, which `GrainApp.swift` runs while the app is active) answers an entry it fits. A call refused for want of a permission the account's server has yet to grant the app (signed in, so no sign-in) draws HUDKit's `PermissionAsk`: Try again for a permission set's, which the account's server grants shortly; Sign in again for one the app asks for itself (`Shell.signInAgain`: the same account, the tabs kept, the screen read afresh).
- `Grain/Badges.swift`: each tab's `badge` (Notifications', Messages'), counted as the web shell counts them: at first, as the app comes to the front, each minute (but one with `on` while the event source answers, which counts it a moment after an entry it fits), after a procedure call; none on the tab on show. The app's icon takes Notifications' count.
- `Grain/StoryPager.swift`: people's stories over the tabs, from the stories strip (a `pages` list), swiped between as grain-ios does; Your story with none of one's own is its New story form alone over the tab (HUDKit's `OpenedForm`), Cancel or Share closing it back to the tab.
- `Grain/Config.swift`: `grain.social.json` read, its palettes as HUDKit themes, its `signIn` as HUDKit's `SignInPlan`.
- `Grain/SignInSheet.swift`: signing in, as grain-ios's LoginView, from `grain.social.json`'s `signIn`: over Grain's photo, the wordmark, the heading and its line, the handle field with the accounts the typeahead (typeahead.waow.tech) finds as it is typed (arrows and tab move through them, return or a tap picks one and signs in), Sign in, Create one (a new account, `prompt=create`), the legal line, its links in Safari; errors in red.
- `Grain/Fonts/`: Syne and Plus Jakarta Sans, Google Fonts' variable TTFs (OFL), registered in `UIAppFonts`; titles are Syne at weight 800.
- `Grain/Assets.xcassets`: Grain's own AppIcon and sign-in photo (`login-bg`), copied from grain-ios; the home screen names it Grain (`CFBundleDisplayName`).
- `GrainUITests/`: walks the app and pages through stories, saving its screens; `LocationsTests.swift` opens Locations (Explore → Places, See all), taps into the map's gathered pins until a place's own shows and opens it, its timings in `GRAIN_SHOTS/locations.txt`; `LastTreeTests.swift` opens a gallery from Home, goes back, opens it again and leaves the tab and comes back, checking each screen is there at once and read afresh, what it saw when in `GRAIN_SHOTS/last-tree.txt`; `SignInTests.swift`, signed out, opens Sign in from Notifications and types a handle, saving the sheet empty (`sign-in`) and with the accounts suggested (`sign-in-suggest`); with GRAIN_TEST_HANDLE and GRAIN_TEST_PASSWORD (a test PDS's account, never a real one) it is refused for a handle that is no account, then signs in; `PinTests.swift`, with the same test account (signing in where the app is signed out) and a camera of Explore's it has not pinned (GRAIN_CAMERA, else Canon EOS 650D), pins and unpins the camera pushed from Explore, which keeps its back and title, then unpins it chosen in Home's strip, where it becomes a screen pushed over Home's root.
- `HUD/`: a local package depending on `hud.HUDKit` from HUD's Swift registry, as XcodeGen names no registry package; its `.swiftpm/configuration/registries.json` names the registry for the `hud` scope. `project.yml`'s `postGenCommand` copies that and the pins, `Package.resolved`, into the project's workspace, where Xcode reads them; `just hud-version` moves the version.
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
  -server http://localhost:8787
```

Its bundle id is grain-ios's, so installing it replaces grain-ios's app on
that simulator; `BUNDLE_ID=social.grain.next just ios` generates one that
installs beside it.

`-server <url>` names the HUD server; without it, the app calls its
build's, the `GRAIN_SERVER` build setting (`project.yml`, in Info.plist as
`GrainServer`): Debug builds call `https://grain.social`; Release builds
call what `GRAIN_SERVER` was when the project was generated, which `just
ios` and Xcode Cloud (`ci_scripts/ci_post_clone.sh`) make
`https://grain.social` unless the environment sets another. A HUD server
on this Mac (`hud serve`) is `-server http://localhost:8787`, though
signing in needs https.

A Debug build launched with `-open <path>` opens that route as a link
would (`xcrun simctl launch --terminate-running-process booted
social.grain.grain -server <url> -open /messages`): Debug builds take no
grain.social links, and `just parity` (AGENTS.md, "Looking the same on the
web, iOS and Android") opens each screen so, signing in first with
`GrainUITests`' `SignInTests/testSignedIn`.

## Push

As grain-ios does: once someone is signed in (at launch, or on signing
in), the app asks to send notifications the first time, and with leave
registers the device's APNs token with grain-serve as them
(`social.grain.notification.registerPush`, `serviceDid`
`did:web:grain.social`, `platform` `ios`, `appId` the bundle id), through
the HUD server's `call_procedure`. Before signing out, switching to
another account or another signing in, it unregisters the token as them
(`unregisterPush`), and registers it as the account now in use. The calls
are `web/grain.social.json`'s `push`, which HUD checks as it loads the app
file and HUDKit's `Push` makes. A tapped notification opens the route
its `push.open` maps grain-serve's payload to: a gallery's
(`/profile/{did}/gallery/{rkey}`), a story's, or for a follow the
account's profile. The icon is badged with the notifications' unread count (`Badges`).

The entitlements are grain-ios's, in Release alone: `aps-environment`
`production` (grain-serve pushes through APNs's production gateway) and
`applinks:grain.social`. So pushes reach TestFlight and App Store builds,
not Debug ones, and a simulator's token (APNs's sandbox) is no use to
grain-serve. `xcrun simctl push booted social.grain.grain <file.apns>` shows
a notification on a simulator, `{"aps": {...}, "type": "follow", "did": …}`
as grain-serve sends it, once the app may notify.

## TestFlight

Xcode Cloud archives the app for TestFlight: the Grain Social app's
product, workflow "TestFlight (grain)", on `github.com/grainsocial/grain`,
the mirror `mirror.yml` fast-forwards from knotless. It starts when main
changes `ios/` or `web/grain.social.json`, runs
`ci_scripts/ci_post_clone.sh` and archives `ios/Grain.xcodeproj`'s `Grain`
scheme with Xcode 26.6. Its start conditions and actions are edited in
App Store Connect (or the API), not here. grain-ios's own workflow,
"TestFlight", is disabled.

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

`CFBundleVersion` is the build number `app-version.json`'s
`ios.minimumBuild` compares, across this app and grain-ios's, both
`social.grain.grain`: it is 72 now, grain-ios's iOS 11. This app reads no
minimum yet, but raising the minimum to one of its builds is what asks
every grain-ios user to move to it, and that works only if its number is
above every grain-ios build's.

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

The UI tests open Home, push a gallery and go back, open Explore and
Notifications, then open a story of Home's strip, drag to the next
person's and drag down to close, saving each screen to `GRAIN_SHOTS`
(`GRAIN_SERVER` names the server):

```sh
TEST_RUNNER_GRAIN_SHOTS=$PWD/../target/grain-shots \
  xcodebuild -project Grain.xcodeproj -scheme Grain \
  -destination "platform=iOS Simulator,id=$(xcrun simctl list devices booted | grep -oE '[0-9A-F-]{36}' | head -1)" \
  -derivedDataPath ../target/grain-ios test
```

None of this runs on grain's runners, which are Linux.
