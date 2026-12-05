#!/bin/sh
# HUD's source of a version, checked out into a new directory to be built,
# for the checks that run a HUD (web, e2e, e2e-groups) when the version has
# no binary to fetch (harness/hud-binary.mjs exits 2): a release at its
# tag, v<version>; a preview of HUD (<x.y.z>-main.<UTC commit
# time>.<sha12>) at the commit to HUD's main it is published from, its
# version written as HUD's preview workflow writes it before building
# (HUD's scripts/release/preview.mjs), so the hud built says it and `hud
# check` holds the app file's `"hud": ">=<preview>"` to it.
#
#   harness/hud-source.sh <version> <dir>

set -eu
version=$1
dir=$2
url=https://knotless.dev/chadtmiller.com/hud

git init -q "$dir"
case "$version" in
*-main.*)
	sha=${version##*.}
	time=${version#*-main.}
	time=${time%%.*}
	# HUD's main from the commit's own time on: a shallow fetch holding it,
	# where a fetch by an abbreviated sha cannot.
	since=$(echo "$time" | sed -E 's/^(....)(..)(..)(..)(..)(..)$/\1-\2-\3 \4:\5:\6 +0000/')
	git -C "$dir" fetch -q --shallow-since="$since" "$url" refs/heads/main
	git -C "$dir" -c advice.detachedHead=false checkout -q "$sha"
	cd "$dir"
	made=$(node scripts/release/preview.mjs version)
	if [ "$made" != "$version" ]; then
		echo "hud $version: HUD's main at $sha is preview $made" >&2
		exit 1
	fi
	node scripts/release/preview.mjs set "$version"
	echo "hud $version from HUD's main at $(git rev-parse HEAD)"
	;;
*)
	git -C "$dir" fetch -q --depth 1 "$url" "refs/tags/v$version"
	git -C "$dir" -c advice.detachedHead=false checkout -q FETCH_HEAD
	;;
esac
