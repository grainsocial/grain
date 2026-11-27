// Grain on Android, the next version of grain-android (`social.grain`): the
// counterpart of the web shell in next/ and of ios/, next/grain.social.json's
// tabs drawn by HUD's Android kit (place.hud:hudkit), each a stack of the
// views a HUD server resolves. The app file is the one next/ and ios/ read,
// copied into the build's assets.
import org.jetbrains.kotlin.gradle.dsl.JvmTarget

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

android {
    namespace = "social.grain"
    compileSdk = 37

    defaultConfig {
        // grain-android's app, so Google Play takes this as its next version:
        // a versionCode past grain-android's 15 (0.8.0), which
        // web/static/app-version.json's android.minimumVersionCode lets in.
        applicationId = "social.grain"
        minSdk = 28
        targetSdk = 36
        versionCode = 16
        versionName = "0.9.0"
    }

    // The HUD server it calls (BuildConfig.SERVER): `-Pserver=<url>`, else
    // the build type's: the next grain.social's preview for debug builds,
    // grain.social for release builds, the store's. Build a release for a
    // test track calling the preview with -Pserver=https://next.grain.social.
    // Only a debug build takes another at run time.
    val server = providers.gradleProperty("server")
    buildTypes {
        debug {
            // Beside a release install, told apart by its name.
            applicationIdSuffix = ".debug"
            manifestPlaceholders["appLabel"] = "Grain debug"
            buildConfigField("String", "SERVER", "\"${server.getOrElse("https://next.grain.social")}\"")
        }
        release {
            buildConfigField("String", "SERVER", "\"${server.getOrElse("https://grain.social")}\"")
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
// copy of next/ whose services name a grain-serve on this machine.
val appDir: String = providers.gradleProperty("appFile").getOrElse(rootProject.file("../next").path)

/** Copies next/grain.social.json, the app's tabs, routes and look, into a directory of the build's assets. */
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
}
