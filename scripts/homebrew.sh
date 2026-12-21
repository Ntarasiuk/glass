#!/bin/sh
# Points the Homebrew cask (Ntarasiuk/homebrew-tap, Casks/glass.rb) at a published release:
# its version and its SHA-256s. Everything else about the cask is edited in the tap.
#   scripts/homebrew.sh            the version in Cargo.toml
#   scripts/homebrew.sh 0.24.1     that version
#   scripts/homebrew.sh --print    show the updated cask, push nothing
# Commits with your own `gh` sign-in. scripts/release.sh runs it.
set -eu
cd "$(dirname "$0")/.."

print=
[ "${1:-}" != --print ] || { print=1; shift; }
version=${1:-$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)}
tap=repos/Ntarasiuk/homebrew-tap/contents/Casks/glass.rb
case "$version" in *-*) echo "Homebrew: $version is a pre-release; left alone."; exit 0 ;; esac

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
sum() {
  curl -fsSL "https://github.com/Ntarasiuk/glass/releases/download/v$version/glass-$version-darwin-$1.tar.gz.sha256" -o "$tmp/sum" || return 1
  cut -d' ' -f1 "$tmp/sum" | grep -Ex '[0-9a-f]{64}'
}
arm=$(sum arm64) && intel=$(sum x86_64) || { echo "Homebrew: no checksums for $version." >&2; exit 1; }

gh api "$tap" -H 'Accept: application/vnd.github.raw' > "$tmp/old.rb"
# (A cask still on the universal download, one sha256, moves to one per chip.)
awk -v version="$version" -v arm="$arm" -v intel="$intel" '
  /^  arch arm:/ { getline; next }
  /^  version "/ { print "  arch arm: \"arm64\", intel: \"x86_64\"\n"; print "  version \"" version "\""; next }
  /^  sha256 / { print "  sha256 arm:   \"" arm "\","; print "         intel: \"" intel "\""; next }
  /^         intel: "/ { next }
  { sub(/darwin-universal/, "darwin-#{arch}"); print }
' "$tmp/old.rb" | cat -s > "$tmp/new.rb"
for line in "  version \"$version\"" "  sha256 arm:   \"$arm\"," "         intel: \"$intel\""; do
  grep -qxF "$line" "$tmp/new.rb" || { echo "Homebrew: the cask has no version or sha256 line to update." >&2; exit 1; }
done
grep -q 'darwin-#{arch}' "$tmp/new.rb" || { echo "Homebrew: the cask's url isn't one this knows." >&2; exit 1; }
if [ -n "$print" ]; then cat "$tmp/new.rb"; exit 0; fi
if cmp -s "$tmp/old.rb" "$tmp/new.rb"; then echo "Homebrew already has $version."; exit 0; fi
gh api -X PUT "$tap" -f message="glass $version" -f content="$(base64 < "$tmp/new.rb" | tr -d '\n')" \
  -f sha="$(gh api "$tap" --jq .sha)" >/dev/null
echo "Homebrew has $version."
