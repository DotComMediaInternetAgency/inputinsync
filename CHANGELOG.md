# Changelog

All notable changes are listed here, newest first. Versions follow `MAJOR.MINOR.PATCH`
and go up by `0.0.1` only when a release is approved.

## [Unreleased]

### Added

- **Settings → Pointer and Scrolling**, set per paired computer for when it controls this one:
  pointer speed (Automatic or 25–400%), scroll direction (the other computer's or this one's) and
  scroll speed (as sent or 25–400%). Pointer speed can be switched off altogether. System mouse
  settings are never changed.
- **Tap Command alone to open Start** on a Windows computer, while Command with another key
  stays Ctrl.
- **Macro tools on the Mac now reach the other computer:** record shortcuts to keep on this Mac,
  and send what Mac apps type or paste. Pasting needs Clipboard Sync.
- **Settings → Keyboard**, set per paired computer for when this one controls it: what Control,
  Option and Command (or Ctrl, Alt and Windows) send, on each side. Keep shortcuts matching (the
  default), match key position so Command is the Windows key, or choose each key.

### Fixed

- A macro tool’s shortcut now reaches the other computer with its modifiers, even when the tool
  only flags them on the key and never presses them.
- Launch at login stays off once you turn it off in System Settings. Starting the app or changing another setting no longer turns it back on.
- On macOS, the system no longer slows InputInSync down in the background (App Nap). The Mac and its display still sleep as usual.
- On macOS, the pointer no longer crawls or loses movement when another computer controls it.

### Changed

- A tidier Menu Bar and System Tray menu: device status and **Add device…** at the top, with **Quick Settings**, **Mobile Remote** and **Help** submenus. Bringing the pointer back, missing permissions and updates appear only when they apply. The switch shortcut is now only in the main window and Settings.
- On macOS 13 and later, InputInSync is listed under **Open at Login** in System Settings. An existing setting is moved over once. Settings shows the real status and any problem.
- On macOS, InputInSync starts quietly in the Menu Bar at login, and opens its window only if a permission is missing.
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
