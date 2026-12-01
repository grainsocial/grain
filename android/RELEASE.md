# Releasing Grain on Android

This app is grain-android's next version: the same Play listing
(`social.grain`), the same upload key, and versionCodes past grain-android's.

## On the machine that releases

Each lives in `android/`, kept out of git (`.gitignore`), copied from
grain-android's checkout:

| File | What |
| --- | --- |
| `keystore.properties` | `storeFile`, `storePassword`, `keyAlias`, `keyPassword` |
| `upload-keystore.jks` | grain-android's upload key, which `keystore.properties` names |
| `app/src/release/google-services.json` | Firebase's config for push (`grain-android-4d6d5`) |
| `play-service-account.json` | the service account `tools/publish_play.py` publishes as |

```sh
cp <grain-android>/keystore.properties <grain-android>/upload-keystore.jks android/
cp <grain-android>/play-service-account.json android/
cp <grain-android>/app/src/release/google-services.json android/app/src/release/
```

The upload key is not the app's signing key: Play App Signing re-signs
every bundle with the app's own, which Google holds. A lost upload key is
reset through Play support. Without `keystore.properties` a release builds
unsigned, so the `android` check and a fresh clone still compile it, and
Play refuses it.

## Cutting a release

1. Raise `versionCode` (every upload takes a new one, even a build that
   never ships) and `versionName` in `app/build.gradle.kts`.
2. Try the release build on a device before uploading it. R8 strips what
   nothing names, and that fails only in a release build, as an empty
   screen: `just android-release-run` installs it, signed with the upload
   key, as `social.grain` on the device attached (uninstall Play's first:
   Play's copy is signed with the app's key, not the upload key).
3. `just android-publish` builds the bundle
   (`app/build/outputs/bundle/release/app-release.aab`) and submits it to
   the internal track. Try it from Play there: signing in, push, a
   grain.social link opening in the app (`/.well-known/assetlinks.json`
   names Play's signing key).
4. `just android-publish production --rollout 0.2` to a fifth of everyone;
   `just android-rollout <versionCode> 0.5`, then `just android-rollout
   <versionCode>` to all, without building again.

`--dry-run` after any of them runs it all and discards it at the end, which
checks the credentials and the bundle without spending a versionCode.
Committing submits for review; it does not go live at once.

## Once it is live

Raise `android.minimumVersionCode` in `web/static/app-version.json` to it
only once Play serves it to everyone, or people are asked to install an
update they cannot get (AGENTS.md, "Minimum app versions"). Play offers a
build only to devices at its `minSdk` or above: one below a new minimum on
an older device is shown "Update Grain" with nothing to update to.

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
