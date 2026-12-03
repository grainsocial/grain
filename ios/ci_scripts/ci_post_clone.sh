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
# server the archive calls, TestFlight's and the App Store's alike:
# https://grain.social, unless the workflow's environment names another.
export APPLE_TEAM_ID="${APPLE_TEAM_ID:-YN68LN9T7Z}"
export BUNDLE_ID="${BUNDLE_ID:-social.grain.grain}"
export GRAIN_SERVER="${GRAIN_SERVER:-https://grain.social}"

# The marketing version: project.yml's, or the one after the newest App
# Store Connect approved, as it takes no more builds of that one
# (marketing-version.swift, README.md's "Versions").
floor=$(sed -n 's/^ *MARKETING_VERSION: "\(.*\)"$/\1/p' project.yml)
version=$(swift ci_scripts/marketing-version.swift "$floor")
sed -i '' "s/^\( *MARKETING_VERSION:\) \".*\"$/\1 \"$version\"/" project.yml

xcodegen generate
