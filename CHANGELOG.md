# Changelog

All notable changes are listed here, newest first. Versions follow `MAJOR.MINOR.PATCH`
and go up by `0.0.1` only when a release is approved.

## [Unreleased]

### Added

- **Settings → Pointer and Scrolling**, set per paired computer for when it controls this one:
  pointer speed (Automatic or 25–400%), scroll direction (the other computer's or this one's) and
  scroll speed (as sent or 25–400%). Pointer speed can be switched off altogether. System mouse
  settings are never changed.

### Fixed

- On macOS, the pointer no longer crawls or loses movement when another computer controls it.

### Changed

- On macOS, closing or hiding the last primary window removes the Dock icon while InputInSync keeps running from the Menu Bar. Reopening a window restores the Dock icon.

## [0.1.0] - 2026-12-23

First public release.

### Added

- A **Record** button for the switch, backup, tab and text shortcuts, with suggested keys.
- Warnings when a shortcut clashes with another one here or with a common system shortcut.
- The backup switch shortcut can now be any keys, not only Ctrl + Option/Alt + S.
- Automatic updates from signed GitHub releases, with a prompt before restarting and two
  settings, both on by default.
- Share-only devices: pair a computer for tabs and text without giving it control.
- Send text to a paired device with its own shortcut.
- Send the browser tab in front to any paired device, over LAN or Tailscale.
- Release script that builds on your own computer, and a changelog.

### Changed

- Keyboard shortcuts now need exactly their modifiers: holding an extra one no longer triggers them.
- Version numbers in the app now come from the build.

### Fixed

- The tab and text shortcut fields now capture the keys you press.
- A plain key can no longer become the switch shortcut and take over typing. One saved that way is cleared.
- The sender is now told when a sent tab is opened or ignored, instead of showing
  "Waiting" indefinitely.
