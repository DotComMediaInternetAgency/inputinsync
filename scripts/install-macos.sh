#!/usr/bin/env bash
set -euo pipefail

BUNDLE="${1:-target/release/bundle/macos/InputInSync.app}"
DEST="/Applications/InputInSync.app"

codesign --verify --deep --strict "$BUNDLE"
# Stop a running app first. Only then ask it to quit: naming an app that is not
# installed yet can make macOS ask where it is.
running() { pgrep -xi InputInSync >/dev/null; }
wait_for_exit() {
  for _ in {1..20}; do
    running || return 0
    sleep 0.25
  done
}
if running; then
  osascript -e 'tell application "InputInSync" to quit' >/dev/null 2>&1 || true
  wait_for_exit
  if running; then
    pkill -KILL -xi InputInSync >/dev/null 2>&1 || true
    wait_for_exit
  fi
  if running; then
    echo "InputInSync is still running. Quit it and run this again." >&2
    exit 1
  fi
fi
rm -rf "$DEST"
ditto "$BUNDLE" "$DEST"
codesign --verify --deep --strict "$DEST"
for rollback_path in /Applications/.InputInSync.app.rollback-*; do
  [ -e "$rollback_path" ] || continue
  rm -rf "$rollback_path"
done
open -a "$DEST"
