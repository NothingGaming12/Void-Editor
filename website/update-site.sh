#!/bin/sh
# Update the running Void Editor website on the homelab server.
#
#   sh website/update-site.sh            # from anywhere inside the checkout
#
# What it does, in order:
#   1. git pull (fast-forward only) in the repository this script lives in
#   2. docker compose up -d --build in website/ (rebuilds both sites from the
#      new checkout: the guide, CHANGELOG.md, release.json; then swaps the
#      container)
#   3. prints the addresses to check
#
# Run it as the user that owns the checkout and may use Docker. It never
# uses sudo, holds no secrets and changes nothing outside the checkout and the
# void-site container. The landing page's "what's new" and download files are
# built from CHANGELOG.md and release.json at build time, so this rebuild is
# what publishes a new release on the site.
set -eu

here=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
repo=$(git -C "$here" rev-parse --show-toplevel)

echo "== git pull ($repo)"
git -C "$repo" pull --ff-only

echo "== docker compose up -d --build (website/)"
cd "$repo/website"
docker compose up -d --build

echo "== status"
docker compose ps

port=7280
cat <<EOF

Done. Check:
  local:   http://localhost:$port/           (landing; or http://void.localhost:$port/)
           http://void-docs.localhost:$port/ (docs)
  public:  https://void.nothing-gaming.site/
           https://void-docs.nothing-gaming.site/
  the "what's new" section and the download button should show $(sed -n 's/.*"version": *"\([^"]*\)".*/v\1/p' "$repo/website/release.json" | head -n 1)
  logs:    docker compose logs -f   (in $repo/website)
EOF
