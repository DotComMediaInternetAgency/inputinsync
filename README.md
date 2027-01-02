# InputInSync

**One keyboard and mouse for your Mac and Windows PC, a remote control on your phone, and a quick way to send tabs and text between your computers.** No cloud service and no account: devices talk to each other over your network or Tailscale.

![InputInSync main window](docs/assets/screenshots/hub.jpg)

| Settings and updates | Send a tab | Send text |
| :---: | :---: | :---: |
| ![Settings](docs/assets/screenshots/settings.jpg) | ![Send a tab](docs/assets/screenshots/send-tab.jpg) | ![Send text](docs/assets/screenshots/send-text.jpg) |

Screenshots use sample data.

## Install

Download the latest version from [Releases](https://github.com/DotComMediaInternetAgency/inputinsync/releases/latest): the `.dmg` for macOS 12.3 or newer (`aarch64` for Apple silicon, `x64` for Intel) or the `-setup.exe` for Windows. A release may not include every platform.

The apps are not signed by Apple or Microsoft, so the first start shows a warning. On macOS, open the app once, then choose **Open Anyway** under System Settings → Privacy & Security. On Windows, choose **More info → Run anyway**. macOS also asks for Accessibility, Input Monitoring and (for mirroring) Screen Recording permission.

Install it on each computer, open both, press **Connect** and **Approve** on the other one.

## Updates

InputInSync checks GitHub for new versions, downloads them and asks before restarting. Both behaviours are on by default and can be turned off in **Settings → System → Updates**. Downloads are accepted only with a valid update signature. What changed is listed in [CHANGELOG.md](CHANGELOG.md).

## Security

Devices pair with your approval and authenticate every connection, but **traffic between them is not encrypted by InputInSync**. That includes what you type on the other computer and your clipboard. Use it on a network you trust, or over Tailscale, which encrypts the traffic. See [SECURITY.md](SECURITY.md).

## Features

| Capability | Description |
| :--- | :--- |
| **Desktop KVM (Mac ↔ Windows)** | Move your cursor past any configured screen edge (Left / Right / Top / Bottom) to transfer mouse and keyboard control between macOS and Windows over LAN or Tailscale. While the other device controls the pointer, the local cursor stays parked instead of following remote movement; it is hidden on macOS. With **Shared keyboard and mouse** on, input follows the computer you touch, and both computers' keyboards and mice drive it. An adjustable edge failsafe prevents accidental switches, and pushing back past the shared edge returns control. Clipboard sync is separately configurable. A warp animation and optional soft wind sound mark border crossings; sound volume is adjustable. |
| **Cross-Device App & URL Drag Handoff** | Drag an open browser window (e.g., `google.com` in Chrome) across the screen edge onto your Mac or Windows PC to open that same website in a new window of the matching app on the destination device—with a clear warning if the app isn't installed. |
| **Send a Tab to Any Paired Device** | Press Ctrl + Option/Alt + T, pick a device (over LAN or Tailscale) and your front browser tab opens there, with the wind effect. The shortcut, default device, effect, sound and receiving rules are in Settings. |
| **Send Text** | Ctrl + Option/Alt + X opens a box with your clipboard text; send it to a paired device, which shows it with a Copy button. |
| **Share-Only Devices** | Pair a device for tabs and text only, for example over Tailscale, while your keyboard and mouse stay with your local computer. It can never control yours. |
| **Android App** | A native remote: approve the phone once and it reconnects by itself over your network or Tailscale. Trackpad, live screen, app switching, keyboard, clipboard and link sharing. Manage phones under **Settings → Phone**. See [`docs/ANDROID.md`](docs/ANDROID.md). |
| **Shareable Link + QR Code** | Generate an instant local or Tailscale URL + QR code on either machine. Scan with any phone or tablet to control the machine in a mobile browser—no viewer app required. |
| **Mobile: Trackpad-Only Mode** | Ultra-low-latency multi-touch trackpad (tap, two-finger scroll, hold-and-slide drag, soft keyboard, OS-aware modifier bar `⌘ ⌃ ⌥ ⇧` / `Ctrl Win Alt`) without video streaming overhead. |
| **Mobile: Live Screen Mirroring** | View changed JPEG frames over the authenticated WebSocket while controlling the host or its active KVM peer. macOS uses ScreenCaptureKit; Windows uses GDI. Zoomed views request only the visible screen region. |
| **Active Apps & Instant Switching** | View running applications/windows on the controlled Mac or Windows machine from your phone (or peer desktop) and switch focus with a single tap. |
| **Statistics** | Counts, combined across paired computers, of switches, time on the other computer, keys and clicks sent and more, with an adjustable estimate of the time saved. |
| **Unified Cross-Platform UI & Settings** | Identical warm-charcoal & amber Stitch design across macOS and Windows, dedicated **Settings** window (`⌘,` / `Ctrl+,` and native macOS App Menu) including launch, remote unlock, clipboard sync, **Shared keyboard and mouse**, **Border warp sound** toggles, **Edge failsafe** and **warp sound volume**, paired with native **macOS Menu Bar** and **Windows System Tray** controls. Network tabs and peer actions use clear icons and connection-state colors; the display layout shows a **Run app or connect device** prompt while its paired device is offline. |
| **Guided macOS Permission Onboarding** | Floating always-on-top **Device Control and Data Access** guide with live Accessibility, Input Monitoring, and Screen Recording status. When all primary windows are hidden, InputInSync stays active from the Menu Bar and hides its Dock icon; menu actions and app reopen restore hidden windows. |
| **Customizable Fast Switch Keybinds** | Jump between Mac and Windows without hitting a screen edge using presets (`Double Middle Click`, `Middle Click`, `⌘/Ctrl + Middle Click`, `Side Button 4/5`, `Ctrl+Alt+S`, `Double-Tap Option/Alt`) or a custom recorded mouse/keyboard binding. Shortcuts are recorded with a **Record** button, with suggestions and warnings about clashes. |
| **Clipboard Sync, Live Discovery & Approval Pairing** | Automatic search of the local network and Tailscale with visible progress, `+ Add Device` by IP or name when nothing turns up, and **no PINs**: click **Connect**, then **Approve** on the other device. Clipboard sync can be switched off. |

### Pointer and scrolling

**Settings → Input → Pointer and Scrolling** sets how another computer's mouse behaves here. Set it on the computer being controlled, once per paired computer:

| Setting | Choices |
| :--- | :--- |
| Match pointer speed | On (default) or off, which moves the pointer exactly as sent |
| Pointer speed | **Automatic** (default: faster when this main screen is wider than theirs, never slower) or 25–400% |
| Scroll direction | **Same as the other computer** (default) or **Same as this computer** |
| Scroll speed | **As sent** (default) or 25–400% |

Choosing one computer for direction and the other for speed gives a hybrid. Your system mouse and trackpad settings are not changed.

### Game mode

Turn on **Game mode** in **Settings → General** or the tray menu, and InputInSync pauses on this computer and the connected ones until you turn it off: no input crosses between computers. It is remembered after a restart. **Resume now** turns it off everywhere. If you were controlling that computer from another one, the pointer goes back to the other one. With Game mode off, a notification asks when a recognised game starts: **Pause until it closes**, or carry on. Pausing for a game pauses the connected computers too, until the game closes or you resume from any of them. All computers need a version with Game mode sync, and one that was away catches up when it reconnects.

While paused, no input crosses in either direction, the keyboard and mouse hooks are removed, and clipboard sync, screen mirroring and mobile control stop. **Send a tab** and text sharing keep working.

Games are recognised from the records the launchers keep:

- **Windows:** Steam, Epic, Xbox, GOG, EA, Ubisoft, Battle.net, Riot, Rockstar, Amazon Games and itch.io.
- **macOS:** Steam, Epic, GOG, Battle.net, itch.io and any app categorised as a game.

A game installed on its own, outside these, is not recognised on Windows. Allow InputInSync's notifications to get the question.

### Keys

**Settings → Keys** maps this computer's keys to another computer's. Set it on the computer you type on, once per paired computer. A change applies from the next switch.

| Preset | What it does between a Mac and Windows |
| :--- | :--- |
| Match shortcuts (default) | Command is Ctrl and Control is the Windows key, so copy and paste stay where they are |
| Mac style | The same, plus: tapping Command opens Start, ⌘Tab is Alt+Tab, ⌘Q is Alt+F4 and ⌘Space is Windows search (Win+S) |
| Same key positions | Command is the Windows key and Control is Ctrl |

Every row can then be changed:

- **Modifier keys:** what each modifier sends when held and, on a Mac controlling Windows, when tapped on its own. Left and right can be set separately.
- **Which computer runs your shortcuts?** Choose, once per controlled computer, between the one you type on and the one being controlled. Both are shown by name. There is nothing to add.
  - **Being controlled** (default): every shortcut is sent there.
  - **You type here:** shortcuts with Control, Option or Command (Ctrl, Alt or Windows) run where you type, so your own shortcut apps and screenshots keep working. Copy, cut, paste, select all, undo and redo (⌘C, X, V, A, Z and ⇧⌘Z on a Mac, the Ctrl equivalents on Windows) still go to the controlled computer. Typing goes across too, and on a Mac so does what your apps type or paste. Pasting needs Clipboard Sync.

Windows does not let other programs press Ctrl+Alt+Del or Win+L.

Clipboard Sync can be switched off to stop both outgoing clipboard polling and incoming clipboard updates.

Windows clipboard sync uses the native clipboard API without launching shell helpers.

---

## If something goes wrong

InputInSync writes `inputinsync.log` beside its settings (`%APPDATA%\InputInSync` on Windows, `~/Library/Application Support/InputInSync` on macOS). It records disconnects and input problems, and holds no addresses, device names or typed text.

## Documentation Index

- **[`docs/ANDROID.md`](docs/ANDROID.md)** — Android app: connecting, structure, and how it follows Google's guidelines.
- **[`docs/DEVELOPER_INSTRUCTIONS.md`](docs/DEVELOPER_INSTRUCTIONS.md)** — Cross-layer ownership, macOS/Windows parity, UI consistency, lifecycle, and documentation rules.
- **[`docs/DEVELOPMENT.md`](docs/DEVELOPMENT.md)** — Project layout, contributor verification rules, local-only verification, and externally managed operation boundaries.
- **[`docs/RELEASING.md`](docs/RELEASING.md)** — Version rule, changelog, release script, signing keys and updates.
- **[`docs/STANDARDS.md`](docs/STANDARDS.md)** — Durable engineering, UI token, cross-platform parity, privacy, and protocol standardization rules.

- **[`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md)** — System architecture, Rust core, Tauri 2 unified UI, embedded mobile web app, networking (LAN + Tailscale), and security model.
- **[`docs/PROTOCOL.md`](docs/PROTOCOL.md)** — Binary wire protocol for KVM edge handoff, mouse/keyboard/clipboard, QR session auth, and active-apps enumeration & switching.
- **[`docs/DESIGN_SYSTEM.md`](docs/DESIGN_SYSTEM.md)** — Unified UI/UX specification, reference screenshots, monitor arrangement canvas, tray/menu bar parity, and mobile 3-mode controller.
- **[`docs/PLATFORM_MACOS.md`](docs/PLATFORM_MACOS.md)** — macOS native drivers (`CGEventTap`, ScreenCaptureKit, Menu Bar, Accessibility, Input Monitoring & Screen Recording permissions, Remote Unlock).
- **[`docs/PLATFORM_WINDOWS.md`](docs/PLATFORM_WINDOWS.md)** — Windows native drivers (`WH_MOUSE_LL`, `SendInput`, GDI capture, `EnumWindows`, System Tray, UAC & Firewall, Remote Unlock).
- **[`docs/MOBILE_SCREEN_MIRRORING.md`](docs/MOBILE_SCREEN_MIRRORING.md)** — Current JPEG capture, region selection, transport, acknowledgements, and platform implementation.

---

## Build and Install Authorization

Build, package, install, launch, release, and runtime operations are externally managed by default. For InputInSync, an explicit user request in the active conversation can authorize the specific operation named; authorization for a build does not also authorize installation or release. An authorized install includes the repository script's launch after successful install verification. The canonical macOS install path is `/Applications/InputInSync.app`; Windows NSIS installs per machine under Program Files. The repository install scripts stop running instances, replace the existing version, verify the installed app, then launch it. The macOS installer removes legacy hidden rollback copies after signature verification. See [`docs/DEVELOPMENT.md`](docs/DEVELOPMENT.md) for contributor verification and operation boundaries.

---

## License

[MIT](LICENSE).
