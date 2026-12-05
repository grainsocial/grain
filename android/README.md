# Grain on Android

The next version of grain-android (`social.grain`, versionCode 17, 0.9.1),
the Android counterpart of the web shell in `web/` and of `ios/`: Grain's
tabs along the foot (Home, Explore, Notifications, Messages, Profile), each a stack of
HUD's server-resolved views drawn natively by HUD's Android kit
(`place.hud:hudkit` from HUD's Maven registry, Jetpack Compose), its tool calls made on a HUD
server's `/mcp`. Its tabs, routes and look come from `web/grain.social.json`,
as the web shell's and the iOS app's do. Signed out, it browses as a guest;
Sign in goes through the server's OAuth in a Custom Tab.

- `app/src/main/java/social/grain/`
  - `MainActivity.kt`: the activity, the server an intent names, and grain.social links (and grain-android's `grain://profile/…`) opened as their routes; `Grain`, the one shell and update gate of the process.
  - `Shell.kt`: the server, the accounts kept on the device and the one in use, each tab's levels, signing in and out, switching accounts, the badges, the app's event source (`events`, asked while the activity is started), the account's scheme, and opening a route's path, as `ios/Grain/Shell.swift`.
  - `Badges.kt`: each tab's `badge` (Notifications', Messages'), counted as the web shell counts them: at first, in front again, each minute (but one with `on` while the event source answers, which counts it a moment after an entry it fits), after a procedure call; none on the tab on show.
  - `Level.kt`: one level of a stack: its call, what it answered, its tree as last drawn (`LastTree`) until then, a page more, read afresh in place.
  - `LevelScreen.kt`: a level's screen: its view drawn by the kit's `ResultView` under a top bar holding its title and its lifted `Bar`, pulled to refresh, a page more at its foot, a thin line while it reads afresh, its skeleton while it loads, read again in place as the event source answers an entry its tree's `events` fits (a conversation, the inbox), the kit's `PermissionAsk` where its call was refused for want of a permission the account's server has yet to grant (Try again for a permission set's; Sign in again, `Shell.signInAgain`, for one the app asks for itself); and how a view's context is wired (`ViewContext.wire`).
  - `ShellScreen.kt`: the tab bar, each tab's stack, a sheet (a story's comments), the badges.
  - `StoryPager.kt`: people's stories over the tabs, from the stories strip (a `pages` list) or a story's link, swiped between and dragged down to close.
  - `SignInScreen.kt`: signing in from `grain.social.json`'s `signIn`, over grain-android's photo: the wordmark, the heading, the handle field with the accounts the typeahead finds, Sign in, Create one, the legal line.
  - `UpdateGate.kt`: "Update Grain" below `https://grain.social/app-version.json`'s `android.minimumVersionCode`, remembered offline.
  - `Push.kt`: push's device (`FcmDevice`: leave to notify, asked once, and FCM's token) and `GrainMessagingService`, FCM's data messages drawn as notifications whose tap opens their path; HUD's `Push` does the rest (`Shell.push`).
  - `GrainConfig.kt`: `grain.social.json` read, its palettes as the kit's themes, Syne (titles, weight 800) and Plus Jakarta Sans (text) from `res/font`, the variable TTFs `ios/Grain/Fonts` has (OFL).
- `app/src/main/res`: grain-android's icon and sign-in photo.
- The build copies `web/grain.social.json` into the app's assets, and takes HUD's Android kit, `place.hud:hudkit`, from HUD's Maven registry on knotless (`settings.gradle.kts`), at `gradle/libs.versions.toml`'s `hud`, which `just hud-version` moves. To try a change to the kit before HUD releases it, publish it from a HUD checkout (`cd android && ./gradlew :hudkit:publishToMavenLocal`) and put `mavenLocal()` first in `settings.gradle.kts`'s repositories meanwhile.

## Build, install, launch

With a JDK 17 and the Android SDK, from the repository's root:

```sh
just android                     # android/local.properties, naming the SDK
just android-build               # the debug APK, android/app/build/outputs/apk/debug
just android-run                 # installed on the emulator or device attached, and started
just android-run http://10.0.2.2:8787   # calling a HUD server on this machine from then on
just android-run ""              # back to the build's, https://grain.social
```

The debug build is `social.grain.debug`, "Grain debug", beside a release
install. A build calls the server `-Pserver=<url>` names (`BuildConfig.SERVER`),
else `https://grain.social`. Only a debug build takes another at run time
(`--es server`, `just android-run <url>`), so no other app can repoint a
release. A HUD server on this Mac (`just hud <HUD checkout>`) is
`http://10.0.2.2:8787` from the emulator, though signing in needs https: the
debug build's network security config lets it reach 10.0.2.2 and localhost
in plain http, and trusts user-installed authorities, as HUD's harness's (its
`.local/tls/ca.pem`, for `hud.harness.internal`).

Signing in comes back to the build's own `<application ID>:/oauth/callback`
(`social.grain:` or `social.grain.debug:`), never HUD's gallery app's
`place.hud.app:`, in an Auth Tab where Chrome has them (137 on), else a
Custom Tab. A Custom Tab minimized mid sign-in (Chrome's picture in picture)
stays in a task of Chrome's that the app can't close.

Links: `https://grain.social/` paths the app has routes for (profiles,
galleries, stories, hashtags, cameras, locations, search, notifications,
settings) open in it as App Links once grain.social's
`/.well-known/assetlinks.json` names the app's signing keys. The next
grain.social answers it (`web/src/routes/.well-known/assetlinks.json`),
naming the fingerprints Play Console lists (App integrity → App signing,
`PLAY_SHA256`), Play App Signing's among them, which sign what Play
installs, and grain-android's upload key's, which signs builds not from
Play. The debug build
(`social.grain.debug`) is signed with each machine's debug key and named in
none: `adb shell am start -a android.intent.action.VIEW -d
https://grain.social/profile/<handle> social.grain.debug` opens one on it
(or `adb shell pm set-app-links-user-selection --user 0
--package social.grain.debug true grain.social` lets every link in).

## Push

grain-serve sends to FCM (`crates/grain-serve/src/push/fcm.rs`,
`--fcm-project-id`): data-only messages, which `GrainMessagingService`
draws itself, on grain-android's channel. The app follows the app file's
`push` through HUD's `Push`, as iOS does: once someone signs in, it asks
leave to notify (Android 13 on, once), registers FCM's token with
`social.grain.notification.registerPush` through `call_procedure` as them
(again when FCM rotates it), and unregisters it as them before they sign
out, switch, or another account signs in. A tapped notification opens the
path `push.open` maps its fields to.

The Firebase project's config (`grain-android-4d6d5`, package
`social.grain`) stays out of git, as grain-android keeps it. Before
building a release that registers, copy it in, where `.gitignore` keeps it
out:

```sh
cp <grain-android>/app/src/release/google-services.json android/app/src/release/
```

Without it, or in a debug build (`social.grain.debug` has no client in
it), the build makes no token and registers nothing.

## Releasing

Built on the runner, signed with grain-android's upload key and published
to Play, when asked at main by `just android-release` (the
android-release workflow): `RELEASE.md` says how.
