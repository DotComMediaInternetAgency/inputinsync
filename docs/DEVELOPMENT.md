# Developer Guide

This guide covers project structure, contributor verification boundaries, and externally managed platform operations for **InputInSync**. Follow [`DEVELOPER_INSTRUCTIONS.md`](DEVELOPER_INSTRUCTIONS.md) for cross-layer ownership, parity, and documentation requirements.

---

## 1. Prerequisites

- **Node.js**: `22.21+` or `24+` (with `npm`)
- **Rust**: Stable toolchain (`rustfmt` + `clippy` components installed)
- **macOS**: Xcode Command Line Tools (`codesign`, `ditto`), optional signing identity (a self-signed certificate or `Developer ID Application`)
- **Windows**: Visual Studio 2022 C++ Build Tools + Windows 10/11 SDK

Windows clipboard sync uses the native clipboard API; recurring clipboard polling must not spawn shell subprocesses.

---

## 2. Project Layout

| Path | Purpose |
| :--- | :--- |
| `crates/inputinsync-protocol/` | Little-endian binary wire codec (`0x01`–`0x56`), including mobile screen frames and frame acknowledgements |
| `crates/inputinsync-platform/` | `PlatformDriver` trait + macOS (`CGEventTap`, ScreenCaptureKit, CoreGraphics) and Windows (`windows-sys` `SendInput`, GDI screen capture, `EnumWindows`) drivers |
| `crates/inputinsync-core/` | `CoreEngine`, `TriggerMatcher` (single/double mouse click & keybind switching), persistent `config.json`, live approval-based TCP pairing (`PAIR_HELLO`/`PAIR_ACK`), `3 s` RTT heartbeat monitoring, LAN subnet + Tailscale peer discovery (`:7446`), manual IP probing, KVM peer TCP (`:7445`), and embedded Mobile Web Controller (`:7444`) |
| `src-tauri/` | Tauri 2 shell, Menu Bar / System Tray (`TrayIconBuilder`), close-to-tray lifecycle, shared window restoration, and IPC commands |
| `src/` | Unified React + TypeScript + Tailwind CSS Desktop Hub UI (`App.tsx`), Settings window (`Settings.tsx` via `?view=settings`), and floating macOS Permission Guide (`PermissionGuide.tsx` via `?view=guide`) |
| `web-mobile/` | Zero-dependency embedded Mobile Web Controller (Trackpad, JPEG Screen Mirror, Active Apps) |
| `docs/MOBILE_SCREEN_MIRRORING.md` | Mobile mirror transport, frame flow control, crop contract, and platform capture requirements |
| `scripts/` | Repository install workflows and `verify-prebuild.mjs` static verification & unit test gate |

---

## 3. Contributor Verification and Managed Operations

Build, package, install, launch, release, and runtime work is externally managed by default. Do not run or recommend those operations from this guide. For InputInSync, an explicit user request authorizes only the operation it names; a build request does not authorize install, launch, or release. An authorized install must use the repository-owned platform installer, and its verified post-install launch is part of that workflow. See [`AGENTS.md`](../AGENTS.md) for the governing boundary.

Run applicable static checks after source edits when permitted by the active task. `npm run verify:prebuild` includes type checks, Rust formatting and linting, and tests; run tests or that full gate only when the user asks to test or verify implementation. For documentation-only edits, use available documentation/link checks; do not run the application gate solely for prose changes. Report exactly which checks ran and any that remain unverified.

The repository-owned workflows are `scripts/install-macos.sh` and `scripts/install-windows.ps1`. They work for a first install and an upgrade alike: stop running instances, including one running as administrator on Windows, stop with an error if one survives, replace and verify the installation, then launch the installed app. The canonical macOS destination is `/Applications/InputInSync.app`; Windows NSIS is per-machine under Program Files. These workflow facts do not grant authorization to execute them.

---

Versions, releases and the updater are described in [`RELEASING.md`](RELEASING.md).

---

## 4. Window Restore Diagnostics

Menu and tray actions that reveal a hidden or minimized window must call the shared `restore_window` helper in `src-tauri/src/lib.rs`. On macOS, it restores Dock visibility and unhides the application before attempting `unminimize`, `show`, then `set_focus`; Dock/app reopen and second-launch events use the same helper. When all primary windows are hidden, the Dock icon is hidden while the Menu Bar item and background services remain available. The native Hide command follows that behavior. The helper reports missing window labels or operation failures through stderr. Keep all main, Settings, and Permission Guide restore paths on this helper so platform-specific failures are observable.

---

## 5. No Hosted CI

Never run CI on GitHub. Verify with `npm run verify:prebuild` on your own computer and release locally; see [`RELEASING.md`](RELEASING.md).
