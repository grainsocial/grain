// Grain on Android: the app (`app`) around HUD's Android kit,
// place.hud:hudkit, from HUD's Maven registry on knotless, which reading
// needs no login; its version is gradle/libs.versions.toml's `hud`.
pluginManagement {
    repositories {
        google {
            content {
                includeGroupByRegex("com\\.android.*")
                includeGroupByRegex("com\\.google.*")
                includeGroupByRegex("androidx.*")
            }
        }
        mavenCentral()
        gradlePluginPortal()
    }
}

dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        mavenCentral()
        maven("https://knotless.dev/maven/did:plc:bcgltzqazw5tb6k2g3ttenbj/3n2kdckpvmnlo/") {
            content { includeGroup("place.hud") }
        }
    }
}

rootProject.name = "Grain"
include(":app")
