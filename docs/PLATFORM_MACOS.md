# macOS Platform Specification

This document covers all macOS-specific APIs, permissions, and behaviors for **InputInSync** (targeting **macOS 12.3+**, Apple Silicon & Intel).

Relative KVM mouse input is applied as points, one per unit of movement, on Retina and standard displays alike; the per-peer pointer speed is applied by the core first. macOS applies posted events late, so the driver trusts the position it last set for 100 ms, or until this Mac's own mouse moves. "Natural scrolling" is read from `com.apple.swipescrolldirection` (on when unset) to honour the per-peer scroll direction.

---

## 1. Menu Bar & App Lifecycle

- **Menu Bar (`NSStatusItem` via Tauri `TrayIconBuilder`) & Native App Menu**:
  - Uses monochrome template icon (`tray-template.png`, `icon_templated`). The menu, built in `src-tauri/src/tray.rs`, is the same on Windows: device rows, **`Open InputInSync`**, **`Quick Settings`**, **`Mobile Remote`**, **`Settings…` (`⌘,`)**, **`Help`** and **`Quit InputInSync` (`⌘Q`)**.
  - Each paired control device has a row, such as `DCM-ASUS · Standby`. Clicking a `Connected` row moves the pointer there (or back, if it is away); `Standby` rows are disabled. With nothing paired, found devices show as `Not paired` and open the main window, or a disabled `Searching for devices…` is shown. Share-only devices are not listed. **`Add device…`** opens the main window with a device search running.
  - `Quick Settings` switches **Shared keyboard and mouse**, **Clipboard sync**, **Border warp sound** and **Launch at login**. The last shows the status macOS reports, refreshed every 3 seconds, and opens Settings if a change fails or needs approval. `Mobile Remote` has **Copy share link** and **Rotate QR token**. `Help` has **Permission Guide…**, **Check for Updates…** and the version.
  - Three items appear only when they apply: **`Bring pointer back from <device>`** while the pointer is on another computer, **`Permission needed…`** while Accessibility or Input Monitoring is missing, and **`Update available…`** while a newer version is available, downloading or ready.
  - The switch shortcut and all other settings are in the windows.
  - Sets the native macOS Application Menu (`InputInSync → About InputInSync`, **`Settings… ⌘,`**, `Hide InputInSync`, `Quit InputInSync ⌘Q`) so `⌘,` opens the unified Settings window consistently.
  - Window `CloseRequested` hides to the Menu Bar rather than quitting background KVM & Mobile services.
  - When the main, Settings, and Permission Guide windows are all hidden, the app hides its Dock icon while leaving the Menu Bar item and KVM & Mobile services active. The native **Hide InputInSync** command also hides the Dock icon. Auxiliary tab and warp windows do not keep the Dock icon visible.
  - Menu bar restore actions (`Open InputInSync`, `Add device…`, `Update available…`, `Check for Updates…`, Settings, `Permission Guide…` and `Permission needed…`), Dock/app reopen events, and second launches use the shared restore helper. It restores Dock visibility, unhides the app, then unminimizes, shows, and focuses the target window. Failed operations and missing window labels are written to stderr instead of being silently ignored.
- **Launch at Login**:
  - macOS 13 and later: `SMAppService.mainApp` (`crates/inputinsync-platform/src/login_mac.rs`), so InputInSync is listed under **Open at Login** in System Settings. macOS 12.3 to 12: a LaunchAgent, `~/Library/LaunchAgents/com.inputinsync.app.plist`, that starts the app with `--login`.
  - The Settings and main window switches show the status macOS reports, refreshed every 2 seconds. Errors are shown in Settings. When macOS requires approval, Settings shows **Open Login Items**, which opens that page of System Settings.
  - **Migration**: on macOS 13 and later, a LaunchAgent left by an earlier version is replaced once by a login item, and then removed. The file is only touched if it has InputInSync's label and executable. If launch at login was off in the app, or the agent was switched off in System Settings, nothing is registered. If registering fails, the LaunchAgent stays and Settings shows why.
  - Launch at login is on by default for a new installation. After that, starting the app or changing another setting never registers it again. Development builds never register.
- **Start at Login**:
  - A login start stays in the Menu Bar, without a window or Dock icon. The main window opens if Accessibility or Input Monitoring is missing, and always on a manual start or when the running app is opened again.
  - All windows are created hidden, and `setup` decides. A login item is recognised by the Apple event that opened the app (`oapp` with `keyAEPropData` = `keyAELaunchedAsLogInItem`), read while the app finishes launching; the LaunchAgent uses the `--login` argument.
- **App Nap**:
  - An `NSProcessInfo` activity (`UserInitiatedAllowingIdleSystemSleep`) is held while the app runs, so that input sharing is not delayed in the background. The Mac and its display still sleep as usual.
- **Canonical Install Destination**:
  - `/Applications/InputInSync.app`.
  - The repository installer replaces the existing bundle and removes legacy hidden rollback copies after verifying the replacement signature.
- **Install / Upgrade Workflow**:
  - Build, package, install, launch, release, and runtime operations are externally managed by default. An explicit user request authorizes only the named operation. An authorized install uses the repository-owned `scripts/install-macos.sh` workflow: it stops the running app, replaces `/Applications/InputInSync.app`, verifies its signature, removes legacy hidden rollback copies, then launches the installed app. See [`DEVELOPMENT.md`](DEVELOPMENT.md) for the authorization boundary.

---

## 2. Required macOS Permissions

| Permission | API / Purpose | Onboarding Behavior |
| :--- | :--- | :--- |
| **Accessibility** (`AXIsProcessTrusted`, `CGRequestPostEventAccess`) | Required for `CGEventTap` (global mouse/keyboard capture at screen edges) and `CGEventPost` (injecting remote mouse/keyboard events). | Opens the floating always-on-top **Device Control and Data Access** guide (`permissions-guide` window) beside System Settings (`Privacy & Security → Accessibility`). |
| **Input Monitoring** (`CGPreflightListenEventAccess`, `CGRequestListenEventAccess`) | Required for global keyboard events from the low-level KVM hook. macOS can deliver pointer events while withholding key events without it. | Shows live in Settings and the Permission Guide; the app requests it when keyboard capture starts. Reopen the app after granting. |
| **Screen Recording** (`CGPreflightScreenCaptureAccess`, `CGRequestScreenCaptureAccess`) | Required for **Live Screen Mirroring** through ScreenCaptureKit. | Registered in *Recently Requested* via `CGRequestScreenCaptureAccess()` and tracked live in the floating Permission Guide. |
| **Permission Guide Positioning & Sheet Detection** (`CGWindowListCopyWindowInfo`) | Positions the floating guide beside System Settings and highlights the authentication step when `SecurityAgent` (Touch ID / password sheet) appears. | Does not inspect inside System Settings UI (blocked by macOS TCC); grant checks use Accessibility, Input Monitoring, and Screen Recording preflight APIs. |
| **Local Network** | Required on macOS 15+ for UDP `:7446` subnet discovery beacons, TCP `:7445` pairing/KVM streams, Tailscale peer probing (`tailscale status --json`), and LAN HTTP/WebSocket hosting. | `NSLocalNetworkUsageDescription` + `_inputinsync._tcp` in `Info.plist`. |

---

## 3. Input Capture, Injection & Edge Handoff

- **Capture (`CGEventTap`)**:
  - Installed at `.cgSessionEventTap` with `.defaultTap` for `mouseMoved`, `leftMouseDown/Up`, `rightMouseDown/Up`, `scrollWheel`, `keyDown/Up`, and `flagsChanged`.
  - **Edge Detection & Cursor Lock (`set_cursor_locked`)**: The driver reports pointer positions and deltas and lists all active displays; the core decides when an edge is crossed. While controlling a peer, the cursor is dissociated, hidden and parked (tracked by `CURSOR_LOCKED` to keep hide/show balanced). macOS honors this unreliably from an app that is not in front, so the app sets the private `SetsCursorInBackground` window server property and puts the pointer back whenever a swallowed move still shifts it. After unlocking or warping it posts a marked mouse-moved event, so that the app under the pointer picks the cursor shape again. The tap is re-enabled every second in case macOS disables it, and events injected by InputInSync are marked so it ignores them. Warp sound volume is the `AudioQueue` volume parameter.
  - **Warp Sound (`play_warp_sound`)**: Uses `AudioToolbox` (`AudioQueueNewOutput` / `AudioQueueStart`) on a coalescing background worker thread to play the in-memory synthesized 44.1 kHz soft wind PCM cue without blocking `CGEventTap` or writing temporary files.
  - The persisted **Shared keyboard and mouse** setting allows this Mac's input to claim control back from the computer the pointer left. The core accepts claims only when this Mac is not busy and no other KVM session is active.
  - **Edge failsafe** is applied by the core in both directions: Off `0 px / 0 ms`, Light `40 px / 80 ms`, Medium `120 px / 180 ms`, Firm `300 px / 400 ms`. A gap longer than 200 ms or movement away resets the push. Keyboard and tray jumps bypass it.
  - The persisted **Warp sound volume** (`0–100`, default `100`) is passed to `AudioQueueSetParameter`; the **Border warp sound** toggle gates playback.
- **Injection (`CGEventPost`)**:
  - Injects relative/absolute mouse moves, clicks, pixel scroll (`CGEventCreateScrollWheelEvent`), and expanded USB HID → macOS Virtual KeyCode (`CGKeyCode`) covering `A–Z`, `0–9`, ANSI punctuation, CapsLock, `F1–F12`, and navigation keys (`Home`, `End`, `PageUp`, `PageDown`, `Delete`, Arrows).
  - **Modifier Translation**: Ctrl and Cmd/Win are swapped automatically when the two devices run different systems (in the Rust core). **Settings → Keys** on the controlling computer can change this per peer.
  - **Game mode** drops both event taps while paused and builds them again. Games are matched by program path (`proc_pidpath`) or app category; notifications need the app bundle and the user's permission.
  - **App input**: a session-level event tap (`start_app_input_hook`) reads what other apps type, while shortcuts are set to run on the computer you type on. It needs Accessibility.

---

**Keyboard capture:** the app checks Input Monitoring and requests it when the KVM hook starts, because macOS can deliver mouse events but withhold keystrokes without it. Reopen the app after granting it.

## 4. Live Screen Mirroring (`ScreenCaptureKit`)

- `crates/inputinsync-platform/src/screen_mac.rs` maintains one `SCStream` for the main display, captures at its pixel size up to 30 fps, and sets `showsCursor = false` because the pointer is sent separately. It crops the normalized requested region, scales it to the requested maximum width, and encodes a JPEG in process.
- Capture is requested through `PlatformDriver::capture_screen`; the core sends only changed frames and pauses after the mobile client has two frames in flight. The stream stops after 3 seconds without another request.
- Requires macOS 12.3 or later and Screen Recording permission. This implementation sends JPEG over the authenticated WebSocket; hardware `H.264`/`HEVC` video and WebRTC are not implemented.

---

## 5. Active Apps Enumeration & Switching

- **Enumeration**: `lsappinfo list`, keeping apps of type `Foreground` (those with a Dock icon); `lsappinfo front` marks the active one. It needs no Automation permission.
- **Instant Switching (`APP_ACTIVATE`)**: opens the app's `.app` bundle through LaunchServices, which unhides it and reopens a window if it has none, then uses System Events to bring it forward and restore a window if all are minimised.
- **Hide / End task (`APP_ACTION`)**: `Hide` goes through System Events; `End task` sends `SIGTERM`, so the app gets no chance to save.

---

## 6. Cross-Device App & Website Handoff

- **Reading the tab**: AppleScript, asking the browser whose window is closest to the front (`CGWindowListCopyWindowInfo`, no permission needed). Chrome, Safari, Arc, Brave, Edge, Vivaldi and Opera; Firefox has no scripting for it. macOS asks once to allow controlling each browser (`NSAppleEventsUsageDescription`). Safari cannot tell whether a window is private.

- **URL Extraction (macOS as Source)**:
  - For AppleScript-capable browsers (Chrome, Safari, Arc, Brave, Edge), queries the active tab URL via `NSAppleScript` / ScriptingBridge (e.g., `tell application "Google Chrome" to get URL of active tab of front window`).
  - Fallback for non-AppleScript browsers (Firefox): reads the address bar `AXValue` via Accessibility (`AXUIElement`).
- **App Lookup & Launch (macOS as Destination)**:
  - Maps canonical `appKey` → macOS Bundle ID (`chrome` → `com.google.Chrome`, `edge` → `com.microsoft.edgemac`, `firefox` → `org.mozilla.firefox`, `brave` → `com.brave.Browser`, `arc` → `company.thebrowser.Browser`, `safari` → `com.apple.Safari`).
  - Checks `NSWorkspace.shared.urlForApplication(withBundleIdentifier:)`.
  - **If found**: opens a new window directly to the URL (`open -na "<AppName>" --args --new-window "<url>"`, or `make new document` for Safari).
  - **If not found**: returns `APP_HANDOFF_RES(AppNotFound)` and displays a native macOS warning notification + in-app toast with an optional **"Open in Default Browser"** fallback.

---

## 7. Remote Unlock (Optional)

- Following a `PrivilegedInputDaemon` pattern, an optional `LaunchDaemon` helper allows unlocking the macOS Lock Screen remotely when **Remote unlock** is enabled in the footer.

---

## 8. API & Tooling References

- Use **Context7** (`antigravity-plugins-partners/plugin/context7`) for up-to-date `objc2`, `core-graphics`, `screencapturekit`, and `tauri` Rust crate documentation during driver implementation.
