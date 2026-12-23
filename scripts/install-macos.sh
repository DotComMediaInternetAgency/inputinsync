#!/usr/bin/env bash
set -euo pipefail

BUNDLE="${1:-target/release/bundle/macos/InputInSync.app}"
DEST="/Applications/InputInSync.app"

codesign --verify --deep --strict "$BUNDLE"
osascript -e 'tell application "InputInSync" to quit' >/dev/null 2>&1 || true
for _ in {1..20}; do
  pgrep -xi InputInSync >/dev/null || break
  sleep 0.25
done
pkill -KILL -xi InputInSync >/dev/null 2>&1 || true
rm -rf "$DEST"
ditto "$BUNDLE" "$DEST"
codesign --verify --deep --strict "$DEST"
for rollback_path in /Applications/.InputInSync.app.rollback-*; do
  [ -e "$rollback_path" ] || continue
  rm -rf "$rollback_path"
done
open -a "$DEST"
