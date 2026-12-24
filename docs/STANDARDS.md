# Engineering & Standardization Guide

Versioning and release standards: ask before any `+0.0.1` bump and record changes in `CHANGELOG.md`; see [`RELEASING.md`](RELEASING.md).

This document defines durable architectural, UI, cross-platform, and verification standards for **InputInSync**. Follow [`DEVELOPER_INSTRUCTIONS.md`](DEVELOPER_INSTRUCTIONS.md) for the contributor workflow and ownership rules.

---

## 1. Cross-Platform Parity Rules

Every core feature must be implemented behind shared abstractions so macOS and Windows behave identically for the user:

1. **Trait-First OS Abstraction (`crates/inputinsync-platform`)**:
   - Never call macOS or Windows APIs from `inputinsync-core` or `src-tauri` directly.
   - Add new capabilities to `PlatformDriver` in `crates/inputinsync-platform/src/lib.rs`, then implement both `macos.rs` and `windows.rs` (using `#[cfg(target_os = "...")]`). Shared CLI/JSON parsers (such as `parse_tailscale_peers_json`) belong in `crates/inputinsync-platform/src/lib.rs` to avoid duplication.
   - Keep **USB HID keycode coverage** (`hid_to_macos_keycode`/`macos_keycode_to_hid` and `vk_to_hid`/`hid_to_vk`) symmetric across macOS and Windows (`A–Z`, `0–9`, punctuation, CapsLock, `F1–F12`, and navigation keys).
   - Keep **`set_cursor_locked(bool)`** and **`tailscale_peers()`** balanced and idempotent on both platforms (prevent unbalanced cursor hide/show counts on macOS). While another device controls the pointer, the local cursor must not track remote motion: Windows parks it and consumes local events in its low-level hook; macOS hides and parks it, then re-parks it if macOS moves it despite the swallowed event. Restore the local cursor when control returns.
   - One unit of relative pointer movement is one macOS point or one Windows pixel. Drivers do not rescale it; speed is a per-peer preference applied in `inputinsync-core`.
   - macOS applies posted events late, so the driver trusts the pointer position it last set for 100 ms, or until this device's own mouse moves.
   - Scroll direction and speed preferences behave the same on both platforms. `PlatformDriver::natural_scrolling` reports the system direction (macOS reads it; Windows is treated as traditional).
   - The persisted Clipboard Sync preference must gate both outgoing clipboard polling and incoming clipboard writes.
   - The persisted Border Warp Sound preference (`warp_sound`, defaulting to `true`) must gate `PlatformDriver::play_warp_sound()` on departing border warps (`!effect.entering`). Audio synthesis stays shared in `crates/inputinsync-platform/src/lib.rs`, and OS playback (`AudioToolbox` `AudioQueue` on macOS; `PlaySoundW` with `SND_MEMORY | SND_ASYNC | SND_NODEFAULT` on Windows) must run asynchronously off the input-hook thread without temp files or subprocesses.
   - The persisted Shared keyboard and mouse preference (`shared_control`, defaulting to `true`) makes input follow the computer in use (`CLAIM`/`ATTACH`) and lets the controlled device's own input join in. Off, the controlled device's mouse takes control back and no claims are sent or honored.
   - The edge failsafe (`edge_resistance`: `off` 0 px/0 ms, `low` 40 px/80 ms, `medium` 120 px/180 ms, `high` 300 px/400 ms) applies to crossing in both directions; a gap longer than 200 ms or moving away starts the push over. Keyboard shortcuts and explicit jumps bypass it.
   - `warp_volume` (`0`–`100`) sets the loudness passed to `PlatformDriver::play_warp_sound` (`AudioQueue` volume on macOS; scaled samples on Windows).
   - Statistics (`inputinsync-core/src/stats.rs`) hold numbers only, are shared only with paired devices and behave the same on macOS and Windows. A device shares only its own counts. Time saved is always presented as an estimate.
   - Mobile mirroring uses `PlatformDriver::capture_screen` for native capture, changed JPEG frames (`SCREEN_FRAME`) and separate pointer updates over the authenticated WebSocket. ScreenCaptureKit is the macOS implementation; GDI is the Windows implementation. Preserve `FRAME_ACK` backpressure, the two-frame window, and timeout recovery; WebRTC and hardware video encoding are not current implementations.
   - On macOS, report Accessibility, Input Monitoring, and Screen Recording separately. Global keyboard capture requires Input Monitoring; screen capture requires Screen Recording. Do not describe Active Apps enumeration as depending on Screen Recording unless its implementation changes.
2. **Unified Trigger, Networking & State Logic (`crates/inputinsync-core`)**:
   - Stateful logic (`TriggerMatcher` for non-blocking double-click/hotkey detection, `CoreEngine` live TCP/UDP discovery, `3 s` RTT `Heartbeat`/`HeartbeatAck` monitoring, `15 s` unpaired beacon expiry, `PairHello`/`PairAck` pairing, `config.json` persistence, and clipboard sync) must live in `inputinsync-core`—never duplicated inside OS drivers.
   - Unit tests in `crates/inputinsync-core` must guard `config_path()` with `#[cfg(not(test))]` so automated tests never read or overwrite the user's real `config.json`.
3. **Menu Bar & System Tray Parity (`src-tauri/src/lib.rs`)**:
   - Both macOS (`NSStatusItem`) and Windows (`Shell_NotifyIcon`) must expose the exact same menu hierarchy:
     - `Bring pointer back from <device>`, only while the pointer is away
     - One live row per paired control device (click a connected one to jump), or what was found while none is paired, then `Add device…`
     - `Permission needed…` and `Update available…`, only when they apply
     - `Open InputInSync`, `Quick Settings` (four switches), `Mobile Remote`, `Settings…` (`CmdOrCtrl+,`), `Help`, `Quit InputInSync` (`CmdOrCtrl+Q`)
   - Keep other actions in the windows, not the menu. Change the menu only on the main thread (`tray::refresh`), and only where it differs.
   - Launch at login shows what the system reports (`PlatformDriver::login_item_status`). Never turn it on again at startup or when another setting changes; only a new installation or an old macOS LaunchAgent may register it.
   - On macOS, also wire the native Application Menu (`InputInSync → Settings… ⌘,`) to the same unified `settings` window (`?view=settings`).
   - `Permission needed…` opens the always-on-top `permissions-guide` window on macOS for guided TCC onboarding beside System Settings, or the main window when only Input Monitoring is missing.
   - Closing any window (`WindowEvent::CloseRequested`) must always hide to the Menu Bar / System Tray rather than terminating background KVM or mobile services. All paths that reveal a window must use the shared restore helper in `src-tauri/src/lib.rs` to unminimize, show, then focus; report missing labels and platform operation errors instead of discarding them.
   - On macOS, the app must be unhidden before a hidden window is shown, and Dock/app reopen events must use the shared restore helper.
   - On macOS, hide the Dock icon when the main, Settings, and Permission Guide windows are all hidden. Keep the Menu Bar item and services active, and restore Dock visibility before restoring a window. Native Hide follows the same behavior; auxiliary tab and warp windows do not control Dock visibility.
4. **Quiet Windows Background Processes (`crates/inputinsync-platform/src/windows.rs`)**:
   - Clipboard polling and writes must use the native clipboard API rather than launching recurring shell subprocesses.
   - Start console programs only through `hidden_command` (`CREATE_NO_WINDOW`). Use a Windows API instead where one exists (registry, `ShellExecuteW`).

---

## 2. Unified UI & Design Token Standards

1. **Single Frontend Codebase (`src/`)**:
   - Desktop UI changes apply equally to macOS and Windows. Never fork UI layouts per OS.
   - The main window surface must fill the entire viewport edge-to-edge without an outer bordered card wrapper.
2. **Design Tokens (`tailwind.config.js`, `src/index.css`)**:
   - Use the Stitch warm-charcoal & amber tokens (`dark-surface`, `dark-surface-container`, `dark-primary-container`, `dark-secondary`, `success-container`, `danger-container`, `warning-container`)—never introduce arbitrary literal hex colors outside token config.
   - All interactive controls must preserve visible `:focus-visible` outlines.
   - Desktop controls and tabs use bundled `lucide-react` icons; keep icons decorative to assistive technology when visible text names the control. Labels and text must communicate state without relying on color alone.
   - Peer connection actions must stay state-aware and consistent with the action they perform: green success styling and plug icon for Connect, red danger styling and unplug icon for Disconnect, spinner plus status text while pairing is pending. Give each peer action an accessible name.
   - When the paired primary peer is disconnected, the Arrange Displays canvas remains visible but dimmed and desaturated, with a **Run app or connect device** overlay that covers its controls. Disable the canvas controls until the peer reconnects.
3. **Offline-First Assets**:
   - Desktop (`src/`) and embedded Mobile (`web-mobile/index.html`) UIs must render cleanly without external CDNs or remote icon fonts. Use local SVG/PNG assets and bundled icon components (`lucide-react` on desktop, pure CSS/inline SVG in `web-mobile/`).
4. **App Icons (`brand/symbol/` & `src-tauri/icons/`)**:
   - UI headers (`src/App.tsx`, `src/Settings.tsx`) use `brand/symbol/inputinsync-symbol-dark.png`; bundle and tray icons are in `src-tauri/icons/`.
   - Keep `src-tauri/icons/*.png` in `RGBA` format as required by `tauri::generate_context!()`.

---

## 3. Protocol & Persistence Standards

1. **Binary Framing (`crates/inputinsync-protocol`)**:
   - All wire opcodes (`0x01`–`0x56`) must be little-endian, documented in [`docs/PROTOCOL.md`](PROTOCOL.md), and covered by round-trip unit tests in `crates/inputinsync-protocol/src/lib.rs`.
   - TCP KVM frames on port `7445` use a 4-byte little-endian length prefix followed by the `WireMessage` payload.
   - Only `PAIR_HELLO` may be handled before authentication. New control messages go through `dispatch_peer_message`.
   - Links from another device must pass `is_web_url` before reaching the OS.
2. **Preset, Peer & Config Compatibility (`PersistedConfig` / `PeerDevice`)**:
   - Every addition to `PersistedConfig` or `PeerDevice` in `crates/inputinsync-core/src/lib.rs` must use `Option<T>` / `#[serde(default)]` with sensible defaults so existing `config.json` files never fail to load.
   - Never seed synthetic/mock peers in `CoreEngine` or `FALLBACK_STATE`: peer entries must originate exclusively from live UDP discovery beacons, Tailscale probes, manual IP/hostname probes (`add_manual_peer`), or previously paired `config.json` entries (initially disconnected until a real TCP handshake succeeds).
3. **Async IPC & Honest Error Surfacing (`src-tauri/src/lib.rs` & `src/`)**:
   - Networked Tauri commands (`toggle_peer`, `request_pairing`, `scan_network`, `add_manual_peer`, `handoff_active_browser`, `send_tab`, `send_text`, `make_share_only`) must be `async` and return `Result<HubSnapshot, String>` rather than mutating local state on unreachable peers.
   - Frontend callers (`callTauriResult` in `src/App.tsx`) must surface returned error strings clearly in the inline error banner (`lastError` / `uiError`) instead of silently swallowing failures.

---

## 4. Developer Verification & Workflow Checklist

Before considering any code or documentation change complete:

1. **Run relevant static checks**:
   - Use formatting, type, and lint checks that apply to the changed files. Documentation-only changes should receive available link/reference checks.
   - The composed `npm run verify:prebuild` runs typecheck, Rust formatting, Clippy, and tests. Run tests or that full gate only when the user asks to test or verify the implementation.
2. **Zero Warnings Policy**:
   - Rust Clippy runs with `-D warnings`; do not suppress warnings with `#[allow(...)]` unless unavoidable and justified in a comment.
3. **Keep Docs Synchronized**:
   - Any new protocol opcode, Tauri IPC command, tray menu item, OS permission, or user-visible workflow must be reflected in `README.md`, `AGENTS.md`, and the matching `docs/*.md` specification in the same change.
4. **Authorized Build & Install Operations**:
   - Follow [`AGENTS.md`](../AGENTS.md) and [`docs/DEVELOPMENT.md`](DEVELOPMENT.md): builds, packaging, and `/Applications/InputInSync.app` installs require explicit authorization in the active conversation.
   - Successful macOS installs replace the canonical bundle and remove legacy hidden rollback copies; do not retain duplicate app bundles.
   - Install and upgrade workflows must stop running app processes before replacing the existing macOS or Windows installation. Keep `scripts/install-macos.sh` and `scripts/install-windows.ps1` as the repository-owned entry points.
   - Repository install workflows must start the installed app after verifying the replacement succeeded. Do not launch the old bundle or an unverified install.
   - Windows NSIS is configured for per-machine installation under Program Files; the Windows installer script removes the prior per-user copy when upgrading.
