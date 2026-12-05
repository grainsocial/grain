// Grain on Android, the next version of grain-android (`social.grain`): the
// counterpart of the web shell in web/ and of ios/, web/grain.social.json's
// tabs drawn by HUD's Android kit (place.hud:hudkit), each a stack of the
// views a HUD server resolves. The app file is the one web/ and ios/ read,
// copied into the build's assets.
import org.jetbrains.kotlin.gradle.dsl.JvmTarget
import java.util.Properties

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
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
        // a versionCode past grain-android's 15 (0.8.0), which
        // web/static/app-version.json's android.minimumVersionCode lets in.
        // minSdk is grain-android's, Android 8 (hudkit's since HUD 0.33.1),
        // so every phone grain-android ran on is offered it.
        applicationId = "social.grain"
        minSdk = 26
        targetSdk = 36
        // `-PversionCode=<n>`: the android-release workflow's, one past the
        // highest Play holds (android/RELEASE.md); this one otherwise.
        versionCode = providers.gradleProperty("versionCode").map(String::toInt).getOrElse(17)
        versionName = "0.9.1"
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

    // The HUD server it calls (BuildConfig.SERVER): `-Pserver=<url>`, else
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
        compose = true
        buildConfig = true
    }
}

kotlin {
    compilerOptions {
        jvmTarget.set(JvmTarget.JVM_17)
    }
}

// `-PappFile=<dir>` takes the app file from another directory: a local HUD's
// copy of web/ whose services name a grain-serve on this machine.
val appDir: String = providers.gradleProperty("appFile").getOrElse(rootProject.file("../web").path)

/** Copies web/grain.social.json, the app's tabs, routes and look, into a directory of the build's assets. */
abstract class AppFile : DefaultTask() {
    @get:InputFile abstract val source: RegularFileProperty
    @get:OutputDirectory abstract val output: DirectoryProperty

    @TaskAction
    fun copy() {
        source.get().asFile.copyTo(output.get().file("grain.social.json").asFile, overwrite = true)
    }
}

val appFile = tasks.register<AppFile>("appFile") { source.set(File(appDir, "grain.social.json")) }
// Each variant's assets, so every task reading them (merging, lint) runs after it.
androidComponents.onVariants { it.sources.assets?.addGeneratedSourceDirectory(appFile, AppFile::output) }

dependencies {
    implementation(libs.hudkit)
    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.activity.compose)
    implementation(libs.androidx.lifecycle.runtime.compose)
    implementation(libs.kotlinx.coroutines.android)
    implementation(libs.androidx.browser)
    implementation(libs.androidx.material.icons.core)
    implementation(libs.okhttp)
    implementation(libs.coil.compose)
    // grain-android's Firebase, for push's token and messages.
    implementation(platform("com.google.firebase:firebase-bom:34.18.0"))
    implementation("com.google.firebase:firebase-messaging")
    // Firebase brings an androidx.fragment too old for activity results;
    // release lint fails on it (InvalidFragmentVersionForActivityResult).
    implementation("androidx.fragment:fragment-ktx:1.8.9")
    debugImplementation(libs.androidx.ui.tooling)
    testImplementation("junit:junit:4.13.2")
    testImplementation(libs.kotlinx.coroutines.test)
}
