// Grain on Android, the next version of grain-android (`social.grain`):
// grain.social in HUD's native shell (place.hud:shell), one web view on the
// site, with sign-in, file inputs, links and push done natively.
import org.jetbrains.kotlin.gradle.dsl.JvmTarget
import java.util.Properties

plugins {
    alias(libs.plugins.android.application)
}

// Push: the Firebase project's config (grain-android-4d6d5), kept out of git
// as grain-android keeps it, at src/release/google-services.json on the
// machine that builds releases (README's Push). Under src/release because
// the debug build's `.debug` id has no client in it, which the plugin would
// fail on; without it, a build registers for no push.
if (file("src/release/google-services.json").exists()) {
    apply(plugin = "com.google.gms.google-services")
    extensions.configure<com.google.gms.googleservices.GoogleServicesPlugin.GoogleServicesPluginConfig>("googleServices") {
        missingGoogleServicesStrategy = com.google.gms.googleservices.GoogleServicesPlugin.MissingGoogleServicesStrategy.WARN
    }
}

// Release signing: grain-android's upload key, which Play App Signing
// re-signs with the app's own (android/RELEASE.md). keystore.properties
// (storeFile, storePassword, keyAlias, keyPassword) and the keystore it
// names sit in android/ on the machine that builds releases, kept out of
// git; without them a release builds unsigned, so the android check and a
// fresh clone still compile it.
val keystore = Properties().apply {
    val file = rootProject.file("keystore.properties")
    if (file.exists()) file.inputStream().use { load(it) }
}

android {
    namespace = "social.grain"
    compileSdk = 37

    defaultConfig {
        // grain-android's app, so Google Play takes this as its next version:
        // a versionCode past grain-android's 15 (0.8.0).
        // minSdk is grain-android's, Android 8 (the shell's too), so every
        // phone grain-android ran on is offered it.
        applicationId = "social.grain"
        minSdk = 26
        targetSdk = 36
        // `-PversionCode=<n>`: the android-release workflow's, one past the
        // highest Play holds (android/RELEASE.md); this one otherwise.
        versionCode = providers.gradleProperty("versionCode").map(String::toInt).getOrElse(17)
        versionName = "0.10.0"
    }

    signingConfigs {
        create("release") {
            if (!keystore.isEmpty) {
                storeFile = rootProject.file(keystore.getProperty("storeFile"))
                storePassword = keystore.getProperty("storePassword")
                keyAlias = keystore.getProperty("keyAlias")
                keyPassword = keystore.getProperty("keyPassword")
            }
        }
    }

    // The site the shell runs (BuildConfig.SERVER): `-Pserver=<url>`, else
    // grain.social. Only a debug build takes another at run time.
    val server = providers.gradleProperty("server").getOrElse("https://grain.social")
    buildTypes {
        debug {
            // Beside a release install, told apart by its name.
            applicationIdSuffix = ".debug"
            manifestPlaceholders["appLabel"] = "Grain debug"
            buildConfigField("String", "SERVER", "\"$server\"")
        }
        release {
            signingConfig = signingConfigs.getByName("release").takeIf { !keystore.isEmpty }
            buildConfigField("String", "SERVER", "\"$server\"")
            manifestPlaceholders["appLabel"] = "@string/app_name"
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildFeatures {
        buildConfig = true
    }
}

kotlin {
    compilerOptions {
        jvmTarget.set(JvmTarget.JVM_17)
    }
}

dependencies {
    implementation(libs.hud.shell)
    implementation(libs.androidx.core.ktx)
    // grain-android's Firebase, for push's token and messages.
    implementation(platform("com.google.firebase:firebase-bom:34.18.0"))
    implementation("com.google.firebase:firebase-messaging")
    // Firebase brings an androidx.fragment too old for activity results;
    // release lint fails on it (InvalidFragmentVersionForActivityResult).
    implementation("androidx.fragment:fragment-ktx:1.8.9")
}
