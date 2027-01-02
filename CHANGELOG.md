# Changelog

All notable changes are listed here, newest first. Versions follow `MAJOR.MINOR.PATCH`
and go up by `0.0.1` only when a release is approved.

## [Unreleased]

### Added

- **Stay awake while connected** (Settings → Phone, on by default): no sleep, screen saver or
  idle lock while a phone or the web remote is connected.
- **Game mode syncs** between connected computers: turning it on or off, or pausing for a
  game, applies to all of them.
- The phone's app list shows which apps are hidden (minimised on Windows).
- **Android app** (in `android/`): a native remote with trackpad, live screen, app switching,
  keyboard, clipboard and link sharing. Approve the phone once on the computer; no QR code.
- **Settings → Phone** on the computer: allow or block phones, see which are connected, remove
  them, and see the LAN and Tailscale addresses the app uses. The app learns these by itself and
  switches between them.

## [0.1.2] - 2026-12-26

### Added

- **Game mode** pauses InputInSync from the moment you turn it on until you turn it off: no input
  crosses in either direction, the keyboard and mouse hooks are removed, and clipboard sync and
  screen mirroring stop. With it off, a notification asks when a recognised game starts, and
  **Pause until it closes** pauses for that game only. Games from Steam, Epic, Xbox, GOG, EA,
  Ubisoft, Battle.net, Riot, Rockstar, Amazon Games and itch.io are recognised on Windows; Steam,
  Epic, GOG, Battle.net, itch.io and apps categorised as games on macOS.
- A log file, `inputinsync.log`, beside the settings, records disconnects, input hook reinstalls
  and input that Windows blocked. It holds no addresses, device names or typed text.

### Fixed

- Copy, cut, paste, select all, undo and redo reach the controlled computer when shortcuts are set
  to run on the computer you type on.
- The pointer is now released within a few seconds when the connection silently dies, for example
  after sleep or a network change, instead of staying stuck.
- Windows: InputInSync keeps its input hooks responsive in the background, and installs them again
  if Windows removes them.

## [0.1.1] - 2026-12-24

### Added

- **Settings → Input → Pointer and Scrolling**, set per paired computer for when it controls this one:
  pointer speed (Automatic or 25–400%), scroll direction (the other computer's or this one's) and
  scroll speed (as sent or 25–400%). Pointer speed can be switched off altogether. System mouse
  settings are never changed.
- **Settings → Keys**, set per paired computer for when this one controls it: what each modifier
  sends when held or tapped, Mac-style translations (⌘Tab to Alt+Tab), and presets
  for matching shortcuts, Mac style or the same key positions.
- **Which computer runs your shortcuts?** Choose, per computer, whether shortcuts run on the computer you type on
  or the one you control.
- **Mac app text reaches the other computer:** with shortcuts on this computer, what
  Mac apps type or paste is sent across. Pasting needs Clipboard Sync.

### Fixed

- A shortcut sent by another app now reaches the other computer with its modifiers, even when the app
  only flags them on the key and never presses them.
- Launch at login stays off once you turn it off in System Settings. Starting the app or changing another setting no longer turns it back on.
- On macOS, the system no longer slows InputInSync down in the background (App Nap). The Mac and its display still sleep as usual.
- On macOS, the pointer no longer crawls or loses movement when another computer controls it.

### Changed

- Settings is grouped into **General**, **Input**, **Keys**, **Shortcuts** and **System** tabs.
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
