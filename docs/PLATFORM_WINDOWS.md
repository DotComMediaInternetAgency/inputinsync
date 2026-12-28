# Windows Platform Specification

This document covers all Windows-specific APIs, permissions, and behaviors for **InputInSync** (targeting **Windows 10 / 11 x64 & ARM64**).

---

## 1. System Tray & App Lifecycle

- **System Tray (`Shell_NotifyIcon` via Tauri `TrayIconBuilder`)**:
  - Uses `tray-windows.png` (derived from `brand/symbol/inputinsync-symbol-dark.png`) and hides to the Windows System Tray on `CloseRequested`, keeping KVM, clipboard sync, and Mobile Remote active in the background.
  - Tray restore actions use the shared restore helper to unminimize, show, and focus the target window; failures and missing window labels are written to stderr.
  - Exposes the same menu as macOS: live device rows, `Add device…`, `Open InputInSync`, `Quick Settings`, `Mobile Remote`, **`Settings…` (`Ctrl+,`)**, `Help` and `Quit InputInSync` (`Ctrl+Q`), plus `Bring pointer back from <device>` while the pointer is away and `Update available…` when there is one. `Permission needed…` never appears, as Windows needs no permissions.
- **Run at Startup**:
  - Managed via `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` through the Registry API (`RegSetKeyValueW` / `RegDeleteKeyValueW`), with the executable path quoted.
- **Links**:
  - The default browser is opened with `ShellExecuteW`, never through `cmd`. Only `http` and `https` links are accepted.
- **Install / Upgrade Workflow**:
  - Build, package, install, launch, release, and runtime operations are externally managed by default. An explicit user request authorizes only the named operation. NSIS uses per-machine installation mode under Program Files. An authorized install uses the repository-owned `scripts/install-windows.ps1` workflow to stop running processes, replace the installation, verify the executable, then launch it. See [`DEVELOPMENT.md`](DEVELOPMENT.md) for the authorization boundary.

---

## 2. Firewall & Network Discovery

- **Windows Defender Firewall**:
  - Installer / first-run setup offers a 1-click UAC-elevated rule to allow inbound TCP/UDP for `inputinsync.exe` on Private (LAN) and Tailscale interfaces.
- **LAN Broadcast & Tailscale Discovery**:
  - Uses UDP `:7446` (`255.255.255.255` + per-interface `/24` subnet broadcasts) plus `tailscale_peers()` parsing `tailscale status --json` (`tailscale` / `C:\Program Files\Tailscale\tailscale.exe`) (run with `CREATE_NO_WINDOW`, polled every `15 s` by a single task) and TCP `:7445` identity/PIN probes (`PAIR_HELLO`/`PAIR_ACK`) to discover macOS peers automatically, expiring unpaired beacons after `15 s`.

---

## 3. Input Capture, Injection & Edge Handoff

- **Capture (`SetWindowsHookEx`)**:
  - Installs `WH_MOUSE_LL` and `WH_KEYBOARD_LL` hooks on a dedicated high-priority message-pump thread.
  - **Edge Detection**: The driver lists monitors with `EnumDisplayMonitors` and reports pointer positions and requested deltas; the core decides when an edge is crossed. Injected input carries a `dwExtraInfo` marker that the hooks ignore.
  - **Warp Sound (`play_warp_sound`)**: Uses `winmm.dll` `PlaySoundW` (`SND_MEMORY | SND_ASYNC | SND_NODEFAULT`) on a coalescing background worker thread to play the in-memory synthesized 44.1 kHz RIFF/WAVE soft wind cue without blocking `WH_MOUSE_LL` or spawning subprocesses.
  - When switching control to a peer (`set_cursor_locked(true)`), the cursor is parked at the center of the primary monitor, the hooks consume local events (including the wheel and side buttons), and deltas stream to the peer over TCP `:7445`. Remote movement is applied with absolute virtual-desktop `SendInput`, so it is not accelerated twice.
  - Pointer speed and scroll preferences are applied by the core, as on macOS. Windows scrolling is treated as traditional: a reversed wheel or touchpad direction set in Windows is not read when another computer asks for this PC's direction.
  - The persisted **Shared keyboard and mouse** setting (default on) makes input follow the computer in use and lets this device's own input join in while it is controlled. When it is off, local mouse movement takes control back.
  - The core sends `CLAIM` when deliberate local input is used on the computer the pointer left. The peer answers with `ATTACH` if it is idle and sharing is enabled. Edge resistance is Off `0 px / 0 ms`, Light `40 px / 80 ms`, Medium `120 px / 180 ms`, or Firm `300 px / 400 ms`; the shared core applies it in both directions and restarts a push after a gap longer than 200 ms or movement away.
  - `PlaySoundW` has no volume control, so each warp volume (`0–100`, default `100`) is a scaled copy of the cue, built once and kept in memory. The **Border warp sound** preference gates playback.
- **Injection & Keymaps (`SendInput`)**:
  - Translates incoming binary opcodes to `INPUT` structs (`MOUSEINPUT`, `KEYBDINPUT`) with `MOUSEEVENTF_MOVE`, `MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK`, `MOUSEEVENTF_WHEEL` / `MOUSEEVENTF_HWHEEL`, and symmetric USB HID ↔ Windows Virtual Key mappings (`vk_to_hid` / `hid_to_vk` covering `A–Z`, `0–9`, OEM punctuation, `VK_CAPITAL`, `F1–F12`, and navigation keys).
  - **Modifier Translation**: Ctrl and Cmd/Win are swapped automatically when the two devices run different systems (in the Rust core). **Settings → Keys** on the controlling computer can change this per peer. Injected input cannot press Ctrl+Alt+Del or Win+L.

---

## 4. Live Screen Mirroring (GDI)

`PlatformDriver::capture_screen` copies the requested region of the primary screen with `StretchBlt`, scales it to the requested maximum width, and JPEG-encodes it in process. Frames are sent only when they differ from the last frame. The pointer is sent separately and frame acknowledgements limit queued images. DXGI Desktop Duplication and hardware-encoded video are not implemented. The secure desktop (UAC prompts, lock screen) cannot be captured.

---
## 5. Active Apps Enumeration & Switching

- **Enumeration**:
  - Uses `EnumWindows` filtered to visible, non-tool, top-level windows (`IsWindowVisible`, excluding `WS_EX_TOOLWINDOW` and cloaked UWP/System frames via `DwmGetWindowAttribute(DWMWA_CLOAKED)`).
  - Resolves `pid` (`GetWindowThreadProcessId`), executable path (`QueryFullProcessImageNameW`), window title (`GetWindowTextW`), and extracts the application icon (`WM_GETICON` / `SHGetFileInfoW` → `32×32` PNG cached by exe path).
- **Instant Switching (`APP_ACTIVATE`)**:
  - Restores minimized windows (`ShowWindow(hwnd, SW_RESTORE)` if `IsIconic(hwnd)`).
  - Bypasses Windows foreground-lock restrictions cleanly (`AttachThreadInput` / `AllowSetForegroundWindow` + `SetForegroundWindow(hwnd)` + `BringWindowToTop(hwnd)`).

---

## 6. Cross-Device App & Website Handoff

- **Reading the tab**: UI Automation on the front browser window (`windows` crate): the page document's address, else the address bar with `https://` added. Chrome, Edge, Firefox, Brave, Vivaldi, Opera and Arc. Private windows are recognised by English titles only.

- **URL Extraction (Windows as Source)**:
  - Uses **Windows UI Automation (`IUIAutomation`)** on the dragged browser `HWND` to locate the address bar (`ControlType = Edit` / `Document` with URL pattern) across Chrome, Edge, Brave, Firefox, and Arc—no browser extension required.
- **App Lookup & Launch (Windows as Destination)**:
  - Maps canonical `appKey` → executable (`chrome` → `chrome.exe`, `edge` → `msedge.exe`, `firefox` → `firefox.exe`, `brave` → `brave.exe`, `arc` → `Arc.exe`).
  - Resolves installation via `HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\<exe>` (and `HKCU` equivalent).
  - **If found**: launches a new window (`CreateProcessW` with `--new-window "<url>"` for Chromium, `-new-window "<url>"` for Firefox).
  - **If not found** (e.g., `safari` on Windows or uninstalled browser): returns `APP_HANDOFF_RES(AppNotFound)` and displays a Windows warning toast with an optional **"Open in Default Browser"** fallback.

---

## 7. UAC & Remote Unlock (Optional)

- Standard user processes cannot inject input into elevated (UAC) prompts or the Secure Desktop (Lock Screen).
- When **Remote unlock** is enabled, an optional Windows Service (`LocalSystem` with `uiAccess` / SAS injection) handles `Ctrl+Alt+Del` (`SendSAS`) and elevated windows securely.

---

## 8. API & Tooling References

- Use **Context7** (`antigravity-plugins-partners/plugin/context7`) for up-to-date `windows-rs`, GDI, UI Automation (`IUIAutomation`), and `tauri` crate documentation during driver implementation.

## Keeping the input hooks

Windows removes a low-level hook that answers too slowly, without saying so. The hook thread runs at raised priority with power throttling off, and checks once a second (`hook_watch.rs`): if the pointer moved twice unseen, or the check comes after a long stall such as sleep, it installs both hooks again. Injected input that Windows refuses (an elevated window or the secure desktop) is logged.

## Game mode

While paused, the hook thread unhooks both low-level hooks and hooks them again afterwards. A game is a program with a visible window inside an installed game's folder. Folders come from Steam and Epic's files, `XboxGames`, the GOG, Ubisoft and Rockstar registry keys, the Uninstall entries of game publishers, and the default EA, Amazon Games and itch.io folders. Toasts use the app identifier that the installer's shortcut carries.
