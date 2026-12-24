# Architecture

InputInSync is a **single-binary peer-to-peer host and controller** for macOS and Windows, combining:
1. **Software KVM**: edge-transition mouse, keyboard, and clipboard sharing between macOS and Windows.
2. **Browser-Based Mobile Remote**: QR code / shareable URL opening a zero-install web controller with **Trackpad-Only Mode**, **Live Screen Mirroring**, and **Active Apps Switcher**.

---

## 1. High-Level System Diagram

```mermaid
flowchart LR
    subgraph Mac["macOS Host (Tauri 2 + Rust Core)"]
        M_UI["Unified React UI + Menu Bar"]
        M_DRV["macOS Driver (CGEventTap / ScreenCaptureKit / LaunchServices)"]
        M_CORE["inputinsync-core (Discovery, KVM, HTTP/WS)"]
        M_UI <--> M_CORE
        M_CORE <--> M_DRV
    end

    subgraph Win["Windows Host (Tauri 2 + Rust Core)"]
        W_UI["Unified React UI + System Tray"]
        W_DRV["Windows Driver (WH_MOUSE_LL / SendInput / GDI / EnumWindows)"]
        W_CORE["inputinsync-core (Discovery, KVM, HTTP/WS)"]
        W_UI <--> W_CORE
        W_CORE <--> W_DRV
    end

    subgraph Mobile["Mobile / Browser Client (Zero Install)"]
        WEB["Embedded Web App (Trackpad / Mirror / Active Apps)"]
    end

    M_CORE <-->|"Authenticated TCP (KVM + Clipboard)"| W_CORE
    M_CORE <-->|"HTTPS/WSS (LAN or Tailscale)"| WEB
    W_CORE <-->|"HTTPS/WSS (LAN or Tailscale)"| WEB
```

---

## 2. Technology Stack

| Layer | Choice | Rationale |
| :--- | :--- | :--- |
| **Core Engine** | **Rust** (`inputinsync-core`) | Memory-safe, single native binary, low-latency async I/O (`tokio`), shared across macOS and Windows. |
| **Desktop UI** | **Tauri 2 + React + TypeScript** | Guarantees **100% visually unified UI** across macOS and Windows without Electron's 100+ MB footprint, while providing native `NSStatusItem` (macOS) and `Shell_NotifyIcon` (Windows) tray/menu bar APIs. |
| **Mobile Web Client** | **React + TypeScript (Vite)** | Embedded directly into the host binary via `rust-embed` / Tauri assets. Served over local HTTPS/HTTP or Tailscale Serve. |
| **KVM Transport** | **Authenticated TCP (`:7445`) + UDP Discovery (`:7446`)** | Length-prefixed binary `WireMessage` stream for mouse, keyboard, clipboard, and app handoff, paired with LAN UDP beacons. Paired TCP streams authenticate with HMAC; traffic is not encrypted. |

The persisted Clipboard Sync preference gates both local clipboard polling and incoming remote clipboard writes.
| **Mobile Transport** | **Authenticated WebSocket (`:7444`, binary)** | Trackpad and Apps use binary messages; Mirror streams changed `SCREEN_FRAME` (`0x40`) JPEGs and separate `POINTER` (`0x45`) positions over `/ws`. `FRAME_ACK` (`0x47`) bounds frames awaiting display. |
| **Discovery** | **UDP LAN Broadcast (`:7446`) + Tailscale CLI/LocalAPI** | Zero-config LAN discovery + automatic Tailscale DNS (`*.ts.net`) detection. |

---

## 3. Repository & Module Structure

```text
inputinsync/
├── README.md
├── AGENTS.md
├── docs/
│   ├── ARCHITECTURE.md
│   ├── DESIGN_SYSTEM.md
│   ├── DEVELOPER_INSTRUCTIONS.md
│   ├── DEVELOPMENT.md
│   ├── PLATFORM_MACOS.md
│   ├── PLATFORM_WINDOWS.md
│   ├── MOBILE_SCREEN_MIRRORING.md
│   ├── PROTOCOL.md
│   ├── STANDARDS.md
│   └── assets/
├── brand/symbol/                # Symbol used in the app headers
├── crates/
│   ├── inputinsync-core/        # Discovery, pairing, TriggerMatcher, KVM state machine, WS server
│   ├── inputinsync-protocol/    # Binary wire codec (0x01–0x56) + SwitchTrigger presets
│   └── inputinsync-platform/    # PlatformDriver trait + macOS & Windows driver implementations
├── src-tauri/                   # Tauri 2 shell, Menu Bar / Tray, Settings & Permission Guide windows
├── src/                         # Unified Desktop UI (App.tsx, Settings.tsx, PermissionGuide.tsx)
├── web-mobile/                  # Embedded Mobile Web Controller (Trackpad, Mirror, Active Apps)
└── scripts/                     # Pre-build verification gate (verify-prebuild.mjs)
```

---

## 4. Core Subsystems

### 4.1 KVM State Machine & Live Discovery (Desktop ↔ Desktop)
- **Zero-Mock Peer Discovery**:
  - `CoreEngine` starts with an empty peer list (`Searching for nearby devices...`) plus any previously paired entries persisted in `config.json` (which start disconnected until a live TCP handshake succeeds).
  - **Multi-Method Discovery**: Broadcasts UDP beacons (`:7446`) across global (`255.255.255.255`) and per-interface `/24` subnet broadcasts, sends unicast UDP/TCP (`:7445`) probes to online Tailscale peers discovered via `tailscale status --json`, and supports manual IP/hostname probing (`add_manual_peer`).
  - **Expiry & Health Monitoring**: Unpaired beacons expire after `15 s` without a refresh; connected peers exchange `HEARTBEAT` (`0x12`) / `HEARTBEAT_ACK` (`0x14`) every `3 s` to measure real RTT and drop offline peers after consecutive misses.
- **Capture, Cursor Lock & Handoff**:
  1. The primary machine (with physical mouse/keyboard) monitors cursor coordinates via OS low-level hooks (`CGEventTap` on macOS, `WH_MOUSE_LL`/`WH_KEYBOARD_LL` on Windows).
  2. All switching logic lives in the Rust core (`crates/inputinsync-core/src/kvm.rs`); drivers report input (`KvmHookEvent`), list monitors and move the pointer. A deliberate push past the outer edge (inner monitor borders do not count; held mouse buttons block it) sends `EDGE_ENTER`, locks the local cursor and streams input over TCP `:7445`.
  3. The edge failsafe requires both distance and hold time: Off `0 px / 0 ms`, Light `40 px / 80 ms`, Medium `120 px / 180 ms`, or Firm `300 px / 400 ms`. It applies to outbound and return crossings; a gap longer than `200 ms` or moving away starts a push over. Shortcuts and explicit jumps bypass it.
  4. The target places the pointer at the matching height or width and injects the streamed input. Modifier keys are forwarded as keys, Ctrl and Cmd/Win are swapped between macOS and Windows, and injected events are marked so neither hook captures them again. macOS scales relative deltas by its display pixel-to-point ratio.
  5. With **Shared keyboard and mouse** on (default), deliberate local input at the computer the pointer left sends `CLAIM` (`0x17`); the other computer replies with `ATTACH` (`0x18`) without moving its pointer. A click or key press is deliberate immediately; mouse movement is deliberate after `40 px` within `300 ms`. Input used in the last second, active control, or an existing controlled session blocks the claim. The sender rate-limits claims to one per second. With sharing off, claims are not sent or accepted and the controlled device's local mouse takes control back. A labeled warp animation identifies where the input moved.
  6. Pushing back past the entry edge returns control (`EDGE_LEAVE`). The Fast Switch Keybind or emergency hotkey (`⌃⌥⌘H` / `Ctrl+Alt+Win+H`) sends `RELEASE_ALL`. Losing the connection frees the cursor and releases every held key and button.
  7. Switching with the shortcut or tray instead keeps the pointer at the same relative position: `POINTER_ENTER` places it where the target's pointer was, and jumping back uses the `POINTER_AT` reply. No edge effect plays. Border crossings show the warp animation; when **Border warp sound** (`warp_sound`) is enabled, the departing device plays the synthesized cue at persisted `warp_volume` (`0`–`100`).

The controlled computer applies its per-peer pointer and scroll preferences to incoming movement before the driver injects it (`set_pointer_speed` and `set_scroll_settings` IPC commands).

The controlling computer applies its per-peer key mappings to outgoing keys (`set_key_map` and `set_keyboard_options` IPC commands): held and tapped modifiers, translated shortcuts, whether shortcuts run on this computer, and then forwarding what Mac apps type.

### 4.2 Sending a tab to a chosen device

A shortcut opens a picker of paired devices with how each is reached (LAN, Tailscale or offline), and sends the front browser tab to the chosen one, or straight to a default device. It does not need a keyboard and mouse connection. The warp effect and wind sound play on both ends. See `docs/DEVELOPER_INSTRUCTIONS.md`, "Send a tab".

Text goes the same way with its own shortcut. A pairing may be **share only**: such a device takes tabs and text but can never control this one or be controlled.

### Updates

`src-tauri/src/update.rs` uses the Tauri updater with signed artifacts from GitHub Releases; see [`RELEASING.md`](RELEASING.md).

### 4.3 Cross-Device App & Website Drag Handoff
When dragging a window across a paired screen edge (or triggering **"Send App to Peer"**):
1. **Source Extraction**: The source OS driver checks if the dragged window belongs to a supported application (e.g., Chrome, Edge, Firefox, Brave, Arc, Safari). For browsers, it extracts the active tab's URL (`https://google.com`).
  2. **Handoff Request**: The source sends an `APP_HANDOFF_REQ` (`0x34`) frame containing the normalized `app_key` (e.g., `chrome`), display name, and `url` over the authenticated TCP peer stream.
3. **Destination Resolution**:
   - **App Found**: The destination OS driver launches a **new window** of the matching application directly to that URL (e.g., `chrome --new-window https://google.com`).
   - **App Not Found**: The destination returns `APP_HANDOFF_RES` (`AppNotFound`) and displays a non-blocking **Warning Notification / Toast** (e.g., *"Google Chrome is not installed on this device"*), offering a one-click **"Open in Default Browser"** fallback.

### 4.3 Mobile Remote Engine (Phone → Desktop)
- **Shareable Link & QR Code**:
  - Host generates an ephemeral or persistent session URL:
    - **Tailscale mode**: `https://<machine>.ts.net:<port>/?t=<token>`
    - **LAN mode**: `https://<lan-ip>:<port>/?t=<token>` (with interface selector, e.g., `LAN · 192.168.x.x`)
  - Rotate/Refresh button invalidates the active token and regenerates the QR code immediately.
- **Three Integrated Mobile Modes**:
  1. **Trackpad-Only Mode (Default)**: Captures relative touch deltas, two-finger scroll, tap-to-click, hold-and-slide drag, soft keyboard text, and OS-aware modifier toggles (`⌘ ⌃ ⌥ ⇧` on macOS, `Ctrl Win Alt` on Windows). Zero video encoding CPU/battery cost.
  2. **Live Screen Mirroring**: On-demand JPEG frames at up to 30 fps with a separate pointer stream. macOS captures with ScreenCaptureKit; Windows captures with GDI. The mobile view requests a normalized screen region and output width as zoom/pan changes. `FRAME_ACK` bounds frames awaiting display. Direct Touch maps to absolute pointer coordinates; Trackpad mode sends relative deltas.
  3. **Active Apps & Instant Switcher**: Queries the host's running GUI applications (`lsappinfo` on macOS, `EnumWindows` on Windows), and lets the mobile user tap an app to bring it forward (`APP_ACTIVATE`).

---

## 5. Security Model

- **Desktop-to-Desktop Pairing**: no PINs. **Connect** sends a request over TCP (`PAIR_HELLO` `0x50`), the initiator shows that it is waiting (with Cancel), and the destination user clicks **Approve** before both sides store the shared key and persist the peer. Only paired peers are persisted. Online Tailscale computers that do not answer are listed separately, so an empty list always has a visible reason.
- **Mobile QR / Shareable Link**:
  - High-entropy 128-bit URL token (`?t=<base64url>`) required for the authenticated WebSocket session.
  - **One-Click Revoke / Rotate**: Refreshing the QR token immediately terminates all active mobile sessions.
- **Screen Mirror**: Screen frames and pointer updates travel inside the authenticated mobile session; frame acknowledgements bound queued image data. See [`MOBILE_SCREEN_MIRRORING.md`](MOBILE_SCREEN_MIRRORING.md).
- **Network Isolation**: Strict toggle between **Tailscale** (bound to Tailscale interface) and **LAN** (bound to selected local interface). Zero third-party cloud relays.

---

## 6. Profiling, Diagnostics & Engineering References

- **Browser & Transport Diagnostics**: Inspect the mobile controller DOM and binary WebSocket frames in `web-mobile/`; mirror capture uses the WebSocket protocol rather than WebRTC signaling.
- **Memory Leak Audits**: Use the `memory-leak-debugging` skill to capture and compare heap snapshots during long-running **Live Screen Mirroring** and **Trackpad** sessions.
- **Load & Interaction Performance**: Use the `web-perf` skill to verify fast initial load and low input-to-paint latency for `web-mobile/`.
- **Recommended Engineering Plugins**: **Context7** (`antigravity-plugins-partners/plugin/context7`) for current `tauri`, `quinn`, and `webrtc-rs` API references; **Superpowers** (`antigravity-plugins-partners/plugin/superpowers`) for structured TDD and architecture review.


## Statistics

**Statistics**: switches and related actions started on a computer are counted there (`stats.json`) and shown in its `Statistics` view. Paired computers exchange their own counts and each shows the sum.