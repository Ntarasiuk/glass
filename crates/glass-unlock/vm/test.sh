#!/bin/sh
# Tests unlocking on a real lock screen, in a macOS VM you can throw away. Not on a Mac you
# need: a mistake here can keep you out of it, or let others in.
#
#   vm/test.sh <ssh-destination> <password> [ssh options…]
#   PART=passkey|faults|cut runs one part (see guest.zsh).
#
# The VM needs passwordless sudo, "require password immediately", its user at the desktop, and
# Accessibility for /usr/libexec/sshd-keygen-wrapper (so that SSH may press keys).
set -eu
dest=$1 password=$2
shift 2
cd "$(dirname "$0")/.."
root=../../target out=../../target/unlock
rm -rf "$out" && mkdir -p "$out"
MACOSX_DEPLOYMENT_TARGET=14.0 cargo build -q --locked --release -p glass-unlock --bins --example soft_passkey &
build=$!
clang -Wall -framework ApplicationServices -o "$out/screen" vm/screen.c &
swiftc -O -target arm64-apple-macos14 -o "$out/sepkey" vm/sepkey.swift
wait $build && wait
cp "$root/release/glass-unlock" "$root/release/examples/soft_passkey" vm/guest.zsh "$out/"
codesign --force --options runtime --sign - "$out/glass-unlock" 2>/dev/null
tar -C "$out" -cf - . | ssh "$@" "$dest" 'rm -rf glass-unlock-test && mkdir glass-unlock-test && tar -C glass-unlock-test -xf -'
ssh "$@" "$dest" "zsh glass-unlock-test/guest.zsh '$password' ${PART:-all}"
