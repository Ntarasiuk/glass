#!/bin/sh
# Deploys glassdesk.dev from main without a release, for a change to site/, web/ or skills/: it
# keeps serving the current release's files. With wrangler (your own `wrangler login`), after
# the site's tests, from a clean copy of what's on GitHub.
#   scripts/site.sh          test, deploy, check it's live
#   scripts/site.sh check    all but the deploy
set -eu
cd "$(dirname "$0")/.."

git fetch -q origin main
tree=$(mktemp -d)/glass
git worktree add -q --detach "$tree" origin/main
trap 'git worktree remove --force "$tree"' EXIT
echo "Site from $(git log -1 --format='%h %s' origin/main)"
cd "$tree"
(cd site && npm ci --no-audit --no-fund)
for t in site accounts push; do node --test "tests/site/$t.test.mjs"; done
cd site
if [ "${1:-}" = check ]; then
  GLASS_DEPLOY=1 node build.mjs
  npx wrangler deploy --dry-run
  echo "Ready to deploy."
  exit 0
fi
npm run deploy

# Live: the web client's page must start from the files just built.
built=$(grep -o 'v/[0-9]*/main\.js' public/app/index.html | head -1)
[ -n "$built" ] || { echo "No main.js in the page just built."; exit 1; }
for _ in $(seq 12); do
  if curl -fsS "https://glassdesk.dev/app/?$(date +%s)" | grep -qF "$built"; then echo "glassdesk.dev is live."; exit 0; fi
  sleep 5
done
echo "glassdesk.dev doesn't serve $built yet."
exit 1
