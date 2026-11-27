plugins {
    alias(libs.plugins.android.application) apply false
    alias(libs.plugins.kotlin.compose) apply false
    // Push's Firebase config, applied by app/ only where a release's config is
    // there (grain-android's version; not in HUD's catalog, which has no push).
    id("com.google.gms.google-services") version "4.5.0" apply false
}
