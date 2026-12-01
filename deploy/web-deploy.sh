#!/bin/sh
# Deploys grain.social's web, web/, to grain's box: the server-rendered app
# built as an image there, and Grain's app for HUD (web/grain.social.json,
# web/views, web/parts, web/pages and the lexicons web/lexicons links to)
# beside it, both of one commit, through grain-web-deploy (hetzner-infra's
# services/grain-web), the forced command of the key this runs with.
#
#   GRAIN_HOST=root@<box> deploy/web-deploy.sh [build|up|drop]
#
# - build: sends the committed files of web/ and of the lexicons its links
#   name at the commit (git archive), from which the box builds the image
#   web/Dockerfile makes as the candidate grain-web:build-<commit>, its npm
#   ci fetching HUD's packages from HUD's registry on knotless.dev, and
#   stages its apps, the links followed. Changes nothing that runs.
# - up: the candidate goes up: its apps are served and hud-grain, the HUD in
#   front of grain.social, restarted on them; then the app rolls over
#   to it, a new container beside the old, which stops once the new one is
#   healthy. If either does not come up, both go back to what ran before
#   and this fails.
# - drop: the candidate goes, unused.
#
# With no step named, build then up. The commit is KNOTLESS_RUN_SHA, as
# knotless-run sets it, or HEAD.
#
# .knotless/workflows/web-deploy.yml runs it on each push to main,
# with GRAIN_NEXT_DEPLOY_KEY, a key the box takes only for
# grain-web-deploy. Without it, ssh uses one's own key to root.
set -eu
cd "$(dirname "$0")/.."

STEP=all
case "${1:-}" in build | up | drop) STEP=$1 ;; "") ;; *) sed -n '8p' "$0" >&2; exit 2 ;; esac
: "${GRAIN_HOST:?GRAIN_HOST: root@<grain box>}"
sha=${KNOTLESS_RUN_SHA:-$(git rev-parse HEAD)}

# Keep-alives, as the build runs a minute or more with nothing said.
set -- -o StrictHostKeyChecking=accept-new -o ServerAliveInterval=30
if [ -n "${GRAIN_NEXT_DEPLOY_KEY:-}" ]; then
  key=$(mktemp)
  trap 'rm -f "$key"' EXIT
  printf '%s\n' "$GRAIN_NEXT_DEPLOY_KEY" > "$key"
  chmod 600 "$key"
  set -- "$@" -i "$key" -o IdentitiesOnly=yes
fi
# The leading word is the forced command's own name, so the same line works
# with root's key, where it runs as a command.
box() { ssh "$@" "$GRAIN_HOST" grain-web-deploy "$step" "$sha"; }

short=$(echo "$sha" | cut -c1-12)
if [ "$STEP" = all ] || [ "$STEP" = build ]; then
  echo "→ building grain.social's web at $short on $GRAIN_HOST"
  step=build
  git archive --format=tar "$sha" -- web lexicons/social/grain lexicons/org/atgrp | box "$@"
fi
if [ "$STEP" = all ] || [ "$STEP" = up ]; then
  echo "→ putting $short up"
  step=up
  box "$@" </dev/null
fi
if [ "$STEP" = drop ]; then
  echo "→ dropping $short"
  step=drop
  box "$@" </dev/null
fi
