# Releasing Grain on Android

This app is grain-android's next version: the same Play listing
(`social.grain`), the same upload key, and versionCodes past grain-android's.

## The android-release workflow

Releases are built and published on the runner, at main, when asked:
`.knotless/workflows/android-release.yml` builds the bundle with versionCode
one past the highest Play holds (`publish_play.py --next-version-code`,
passed as `-PversionCode`), signs it with the upload key and submits it to
a track. No one raises versionCode by hand; `versionName` in
`app/build.gradle.kts` is still raised by a pull when it should read
differently.

1. Try the release build on a device before releasing it. R8 strips what
   nothing names, and that fails only in a release build, as a crash or a
   page that never loads: `just android-release-run` installs it, signed
   with the upload key, as `social.grain` on the device attached
   (uninstall Play's first: Play's copy is signed with the app's key, not
   the upload key). Signed so, it is one `assetlinks.json` names, so
   signing in goes through the Auth Tab as Play's build does.
2. `just android-release` builds main and submits it to the internal track.
   Try it from Play there: signing in (in an Auth Tab, back in the app),
   a photo picked for a post, push, a grain.social link opening in the app
   (`/.well-known/assetlinks.json` names Play's signing key). The run's log
   names the versionCode it took.
3. `just android-release production "" <versionCode>` sends that same build
   to everyone at once, building nothing. A staged rollout is there when
   wanted, a fraction second: `just android-release production 0.2
   <versionCode>` to a fifth. Release notes go fourth:
   `just android-release internal "" "" "What changed"`.

`-e DRY_RUN=1` (`knotless run rerun knotless://grain.social/grain --ref
refs/heads/main --workflow android-release -e DRY_RUN=1`) runs it all and
discards it at the end, which checks the credentials and the bundle
without spending a versionCode. Asked for on another branch, it builds an
unsigned bundle and publishes nothing. Committing submits for review; it
does not go live at once.

## Its secrets

Sealed to runner.knotless.dev, where it builds, and to main, so no pull
sees them; each from grain-android's checkout, where it began:

| Secret | What |
| --- | --- |
| `ANDROID_UPLOAD_KEYSTORE` | grain-android's upload key, `upload-keystore.jks`, base64 |
| `ANDROID_KEYSTORE_PROPERTIES` | `keystore.properties`: `storeFile=upload-keystore.jks`, `storePassword`, `keyAlias`, `keyPassword` |
| `GOOGLE_SERVICES_JSON` | Firebase's config for push (`grain-android-4d6d5`) |
| `PLAY_SERVICE_ACCOUNT` | the service account `tools/publish_play.py` publishes as |

```sh
repo=knotless://grain.social/grain
seal="--runner runner.knotless.dev --ref refs/heads/main"
base64 < upload-keystore.jks | knotless secret set $repo ANDROID_UPLOAD_KEYSTORE $seal
knotless secret set $repo ANDROID_KEYSTORE_PROPERTIES $seal < keystore.properties
knotless secret set $repo GOOGLE_SERVICES_JSON $seal < app/src/release/google-services.json
knotless secret set $repo PLAY_SERVICE_ACCOUNT $seal < play-service-account.json
```

The upload key is not the app's signing key: Play App Signing re-signs
every bundle with the app's own, which Google holds. A lost upload key is
reset through Play support.

## From a checkout

`just android-release-run` reads the same files in `android/`, kept out of
git (`.gitignore`): `keystore.properties`, `upload-keystore.jks` and
`app/src/release/google-services.json`. Without `keystore.properties` a
release builds unsigned, so the `android` check and a fresh clone still
compile it, and Play refuses it. `tools/publish_play.py` runs from
`android/` too, with `play-service-account.json` there, should the runner
be out of reach: build with `./gradlew :app:bundleRelease
-PversionCode=$(python3 tools/publish_play.py --next-version-code)`.

## Once it is live

The shell reads no minimum: it runs grain.social as it is deployed. The
builds drawn natively before it (grain-android's, and this app's up to
0.9.1) do, so raise `android.minimumVersionCode` in
`web/static/app-version.json` to the shell's first versionCode once Play
serves it to everyone, or people are asked to install an update they
cannot get (AGENTS.md, "Minimum app versions"). Play offers a build only
to devices at its `minSdk` or above: one below a new minimum on an older
device is shown "Update Grain" with nothing to update to.

## Publishing from the command line, once

Play's API authenticates as a service account, which is made in one
console and given the app in another:

1. In the Google Cloud console, a project with the **Google Play Android
   Developer API** on; a service account in it, and a JSON key for it, saved
   as `android/play-service-account.json` (`$GRAIN_PLAY_SERVICE_ACCOUNT`
   names another path). It can ship to production: keep it as the upload key
   is kept.
2. In the Play Console, **Users and permissions**: invite its
   `client_email` and grant it Grain, with **Release to production, exclude
   devices, and use Play App Signing**.

What the API does not do is in the Console: content declarations (Data
safety, content rating, target audience, child safety) and the store
listing.
