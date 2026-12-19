# Grain on Android

The next version of grain-android (`social.grain`, versionCode 17, 0.10.0):
grain.social itself in HUD's native shell (`place.hud:shell` from HUD's
Maven registry, plain Views), one web view on the site, with the parts a
web page can't do done natively: signing in in an Auth Tab, the photo
picker and camera for file inputs, App Links, and push. What it draws is
the web app's (`web/`), as a browser draws it; the page and the shell talk
through `window.hudNative` (HUD's docs/sdk.md, "The native shell").

- `app/src/main/java/social/grain/`
  - `MainActivity.kt`: the shell (`ShellActivity`) on the build's server, its sign-in coming back to `/auth/callback`; the server a debug build's intent names; grain-android's `grain://profile/…` links as the server's `/profile/…`; and FCM's token, fetched when the shell asks for it.
  - `Push.kt`: `GrainMessagingService`, FCM's data messages drawn as notifications, whose tap hands their fields to the shell, and FCM's rotated tokens.
  - `GrainLaunch.kt`: the launch screen the shell keeps up until the first page can be seen (`onCreateLaunchView`): "grain" rising in letter by letter on Grain's background, then a bar sweeping under it while the page is still on its way, as iOS's `GrainLaunch` draws it.
- `app/src/main/res`: grain-android's icon, the notification's glyph and channel, the theme's splash (Grain's background alone, which `GrainLaunch` carries on from) and the launch screen's colors and font (`font/syne_extrabold.ttf`, grain.social's wordmark's).
- The build takes HUD's shell, `place.hud:shell`, from HUD's Maven registry on knotless (`settings.gradle.kts`), at `gradle/libs.versions.toml`'s `hud`, which `just hud-version` moves. To try a change to the shell before HUD releases it, publish it from a HUD checkout (`cd android && ./gradlew :shell:publishToMavenLocal -PhudVersion=<hud>`) and put `mavenLocal()` first in `settings.gradle.kts`'s repositories meanwhile.

## Build, install, launch

With a JDK 17 and the Android SDK, from the repository's root:

```sh
just android                     # android/local.properties, naming the SDK
just android-build               # the debug APK, android/app/build/outputs/apk/debug
just android-run                 # installed on the emulator or device attached, and started
just android-run http://10.0.2.2:5191   # running the web app on this machine from then on
just android-run ""              # back to the build's, https://grain.social
```

The debug build is `social.grain.debug`, "Grain debug", beside a release
install. A build runs the site `-Pserver=<url>` names (`BuildConfig.SERVER`),
else `https://grain.social`. Only a debug build takes another at run time
(`--es server`, `just android-run <url>`), starting afresh on it, so no
other app can repoint a release. The web app on this Mac is
`http://10.0.2.2:<port>` from the emulator: the debug build's network
security config lets it reach 10.0.2.2 and localhost in plain http, and
trusts user-installed authorities, as HUD's harness's (its
`.local/tls/ca.pem`, for `hud.harness.internal`). A debug build's web
view can be inspected from Chrome's `chrome://inspect`.

## Signing in

The page's sign-in (`…/oauth/authorize`) opens in an Auth Tab where the
browser has them (Chrome 137 on), which catches the redirect back to
`https://grain.social/auth/callback`, where grain.social's web takes HUD's
answer, and loads it in the web view. The Auth Tab catches it only for an
app grain.social vouches for: its `/.well-known/assetlinks.json`
(`web/src/routes/.well-known/assetlinks.json`) names the fingerprints Play
Console lists (App integrity → App signing, `PLAY_SHA256`), Play App
Signing's among them, which sign what Play installs, and grain-android's
upload key's, which signs builds not from Play. Anywhere else (no Auth
Tab, the person closes it, links not verified) the sign-in goes on in the
web view itself. The debug build (`social.grain.debug`), signed with each
machine's debug key, is named in none, so it always signs in in the web
view.

## Links

`https://grain.social/` and the paths the manifest lists (profiles,
galleries, stories, hashtags, cameras, locations, feeds, explore, search,
notifications, messages, groups, settings, and sign-in's `/auth/callback`)
open in the app as App Links once `assetlinks.json` names its signing
key, the shell loading them in its web view; a link it follows off
grain.social opens outside, in the browser or the app that takes it.
grain-android's `grain://profile/<handle>` opens the same profile. The
debug build is named in no `assetlinks.json`: `adb shell am start -a
android.intent.action.VIEW -d https://grain.social/profile/<handle>
social.grain.debug` opens one on it (or `adb shell pm
set-app-links-user-selection --user 0 --package social.grain.debug true
grain.social` lets every link in). Its server being another, a
grain.social link opens outside.

## Push

grain-serve sends to FCM (`crates/grain-serve/src/push/fcm.rs`,
`--fcm-project-id`): data-only messages, which `GrainMessagingService`
draws itself, on grain-android's channel ("Social activity"). The page
does the rest through the shell, as on iOS: once someone signs in, the
shell asks leave to notify (Android 13 on, once) and asks
`MainActivity` for FCM's token, which it hands to the page
(`ShellActivity.pushToken`, again when FCM rotates it); the page registers
it as the account in use with the app file's `push.register`, and
unregisters it as they sign out or switch. A tapped notification's fields
come to the shell (`ShellActivity.EXTRA_PUSH`), and the page opens the
path `push.open` maps them to.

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
