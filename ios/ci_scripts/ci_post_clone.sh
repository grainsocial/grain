#!/bin/sh
# Xcode Cloud hook: runs after the repository is cloned, before Xcode Cloud
# looks for the project, which it finds beside this directory, in ios/.
# Grain.xcodeproj is XcodeGen output and isn't committed, so it is
# generated here, as `just ios` does: its postGenCommand (project.yml) puts
# HUD's registry and the committed pins, ios/Package.resolved, in its
# workspace, as Xcode Cloud resolves packages from the pins alone.
set -ex

brew install xcodegen

cd "$CI_PRIMARY_REPOSITORY_PATH/ios"

# project.yml interpolates these, as grain-ios's does. Build numbers are
# Xcode Cloud's: it writes its run counter into CFBundleVersion when it
# archives, whatever CURRENT_PROJECT_VERSION says. GRAIN_SERVER is the HUD
# server the archive calls: the next grain.social's preview for TestFlight,
# unless the workflow's environment names another, as the App Store's
# workflow names https://grain.social.
export APPLE_TEAM_ID="${APPLE_TEAM_ID:-YN68LN9T7Z}"
export BUNDLE_ID="${BUNDLE_ID:-social.grain.grain}"
export GRAIN_SERVER="${GRAIN_SERVER:-https://next.grain.social}"

xcodegen generate
