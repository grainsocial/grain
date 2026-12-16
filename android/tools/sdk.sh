#!/bin/sh
# The Android SDK at $ANDROID_HOME, for the runners' android and
# android-release workflows (.knotless/workflows), which keep it between
# runs: installed once per set of versions below, skipped while they hold.
# It needs curl and unzip only then, and has apt install whichever the
# image lacks then, not on every run. cmdline-tools is pinned, so an SDK
# moving under the pipeline turns no unrelated push red. The platform and
# build tools track app/build.gradle.kts: compileSdk 37 is packaged as
# `android-37.0` under the newer SDK versioning.
set -eu

CMDLINE_TOOLS=commandlinetools-linux-16111833_latest.zip
ANDROID_PLATFORM='platforms;android-37.0'
ANDROID_BUILD_TOOLS='build-tools;36.0.0'

have="$CMDLINE_TOOLS $ANDROID_PLATFORM $ANDROID_BUILD_TOOLS"
[ "$(cat "$ANDROID_HOME/.installed" 2>/dev/null)" = "$have" ] && exit 0
if ! command -v curl >/dev/null || ! command -v unzip >/dev/null; then
	apt-get update -qq
	apt-get install -y -qq curl unzip >/dev/null
fi
find "$ANDROID_HOME" -mindepth 1 -delete 2>/dev/null || true
mkdir -p "$ANDROID_HOME/cmdline-tools"
curl -fsSL -o /tmp/cmdline-tools.zip "https://dl.google.com/android/repository/$CMDLINE_TOOLS"
unzip -q /tmp/cmdline-tools.zip -d "$ANDROID_HOME/cmdline-tools"
mv "$ANDROID_HOME/cmdline-tools/cmdline-tools" "$ANDROID_HOME/cmdline-tools/latest"
sdk="$ANDROID_HOME/cmdline-tools/latest/bin/sdkmanager"
# sdkmanager reads yes once per licence and closes the pipe.
yes 2>/dev/null | "$sdk" --licenses >/dev/null 2>&1 || true
"$sdk" "platform-tools" "$ANDROID_PLATFORM" "$ANDROID_BUILD_TOOLS" >/dev/null
echo "$have" > "$ANDROID_HOME/.installed"
