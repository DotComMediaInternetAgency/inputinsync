# Developer Instructions

This is the day-to-day engineering contract for keeping InputInSync standardized across macOS, Windows, and the mobile browser. Use it with [`STANDARDS.md`](STANDARDS.md) for technical invariants and [`DEVELOPMENT.md`](DEVELOPMENT.md) for tools and verification.

## 1. Keep ownership clear

- `crates/inputinsync-protocol/` owns wire types, opcodes, encoding, and decoding. It must not depend on UI or OS-specific behavior.
- `crates/inputinsync-core/` owns peer discovery, pairing, persisted state, transport/session lifecycle, and shared KVM behavior. Keep OS calls out of this crate.
- `crates/inputinsync-platform/` owns native input, permissions, clipboard, screen capture, app enumeration, warp audio playback, and platform startup behavior behind `PlatformDriver`. Screen capture stays behind `capture_screen`; macOS uses ScreenCaptureKit and Windows uses GDI.
- `src-tauri/` owns application startup, window lifecycle, tray/menu integration, and IPC glue. Keep business rules in the shared core.
- `src/` owns the shared desktop experience. `web-mobile/` owns the embedded, zero-install mobile controller.

When a feature crosses layers, keep the data contract in the lowest shared layer and pass it upward. Avoid parallel implementations of the same rule in React, Tauri, and platform drivers.

## 2. Preserve cross-platform behavior

- Implement shared behavior once and keep the user-visible flow consistent across macOS and Windows.
- Put unavoidable OS differences behind `PlatformDriver` methods or small, clearly scoped `#[cfg(target_os = "...")]` sections. Document the reason and preserve equivalent behavior on the other platform.
- Keep audio synthesis/DSP shared in `crates/inputinsync-platform/src/lib.rs` and dispatch `PlatformDriver::play_warp_sound` asynchronously off the low-level input hook; gate playback in `inputinsync-core` with the persisted `warp_sound` preference and departing edge warps (`!effect.entering`) so switching between side-by-side monitors does not double-play.
- While another device controls the pointer, local cursor movement must not track remote motion. Windows parks it and swallows local input in its low-level hook; macOS hides and parks it, then re-parks it with `keep_parked` if macOS moves it despite a swallowed event. Restore the local cursor on unlock.
- Keep HID key mappings symmetric, cursor lock/unlock balanced, and peer state based on live discovery, manual probes, or persisted paired devices. Never seed mock peers into production state.
- Keep mobile mirror behavior platform-neutral in `inputinsync-core`: send changed JPEG frames over the authenticated WebSocket, send pointer state separately, honor the requested normalized crop and width, and use `FRAME_ACK` to limit queued images. Native capture and JPEG conversion belong behind `PlatformDriver`.
- Keep the persisted `shared_control` (default on), `edge_resistance` (default `medium`) and `warp_volume` (default `100`) preferences backward compatible. Settings, `set_preferences` and the KVM state machine must agree on them.
- Input switching rules live in `inputinsync-core/src/kvm.rs`; drivers only report events. Keep these invariants, each covered by tests there:
  - Only real local input goes through `Kvm::on_hook`. Phone and injected input must not, so they can never claim input.
  - A claim needs a deliberate act (click, key press, or 40 px of travel within 300 ms) on the device the pointer left. Devices that never shared the pointer stay independent.
  - A device used in the last second, or already controlling or controlled, refuses a claim.
  - The sender rate-limits claims to one per second.
  - Every edge crossing, outward and back, passes the edge failsafe (`Resistance`: distance and hold time). Keyboard shortcuts and jumps do not.
  - A handover shows the destination's name on the screen that gives its input away.
  - Edge resistance presets are Off `0 px / 0 ms`, Light `40 px / 80 ms`, Medium `120 px / 180 ms`, and Firm `300 px / 400 ms`. A pause longer than `200 ms` or movement away restarts the push.
- Keep `warp_volume` in `0..=100`, default `100`; apply it only when the `warp_sound` preference is enabled. The Settings slider persists on pointer or keyboard release, uses 10-point steps, and is disabled when warp sound is off.
- Keep named input handovers accessible: `WarpEffect.label` is spoken as a status and identifies the destination. Unlabeled edge effects remain decorative.
- Track Accessibility, Input Monitoring, and Screen Recording independently on macOS. Input Monitoring is required for global keyboard capture; Screen Recording is required for screen capture. Windows reports these permissions as granted because its input and capture APIs do not use macOS TCC prompts.
- Keep tray menus and actions in parity. Platform-specific labels and native application-menu behavior are acceptable when required by the OS.

### Send a tab

- Logic lives in `crates/inputinsync-core/src/tabs.rs`; the window is `src-tauri/src/tab_window.rs` with `src/TabPicker.tsx`, its settings `src/TabSendSettings.tsx`.
- The shortcut (`tabSend.shortcut`, default Ctrl + Option/Alt + T) is matched in `kvm.rs` before the switching triggers. It must include Ctrl, Alt or Cmd/Win. It is recorded and saved through `set_shortcut` (see "Shortcuts"). While controlling another device it sends `TAB_PICKER`, so the tab is always that of the screen being looked at.
- The page is read **before** the picker takes focus, from the browser window closest to the front. A private window is never replaced by another browser's page. Private detection: macOS uses the browser's `mode` (Chromium only; Safari cannot report it), Windows matches English window titles.
- Delivery needs pairing, not a connection: the known address is tried first, then the Tailscale address of the peer with the same name. Offline devices get nothing queued.
- Receiving settings: `receive`, `ask` (`never` / `disconnected` / `always`), `fallback` to the default browser.
- Never log addresses of pages or any shared text, and never save the text.
- IPC: `set_tab_settings`, `get_tab_picker`, `send_tab`, `answer_tab`, `close_tab_picker`, `send_text`, `dismiss_text`.

**Text** uses its own shortcut (`tabSend.textShortcut`, default Ctrl + Option/Alt + X) and the same window: the box starts with the clipboard, `textDefaultPeer` is only preselected, and the receiver shows the text with Copy and Dismiss. It is never typed or pasted for them. The limit is 16 KB.

### Shortcuts

- Four slots: `switch`, `backup`, `tab`, `text`. Every screen records them with `src/ShortcutRecorder.tsx`; key names and USB HID codes are in `src/shortcuts.ts`.
- The rules are in `crates/inputinsync-core/src/shortcuts.rs`. Do not repeat them in the UI.
- Keyboard shortcuts match only their exact modifiers. Mouse bindings also accept extra modifiers. Order: emergency return, tab, text, then switching.
- Blocked: no Ctrl, Alt or Cmd/Win, and `H` with all of Ctrl, Alt and Cmd/Win. Mouse and double-tap bindings are for the switch slots only.
- A clash between InputInSync shortcuts is refused unless the user chooses **Move it here**, which clears the other. `switch` and `backup` may share keys.
- System and common app shortcuts are only warned about, from a fixed list per system. Other apps' shortcuts cannot be detected, so never call keys free.
- While recording, `set_shortcut_recording` turns all four off so that the keys reach the window. The core turns them back on after 15 s; the recorder stops after 10 s.
- A saved switch shortcut without Ctrl, Alt or Cmd/Win is cleared on load.
- IPC: `set_shortcut`, `check_shortcut`, `shortcut_suggestions`, `set_shortcut_recording`, `apply_switch_preset`.

### Control and share-only pairings

- `PeerDevice.share_only` marks a device for tabs and text only. It is chosen at pairing (`request_pairing` with `shareOnly`) or by narrowing an existing pairing (`make_share_only`, delivered as `ROLE`, kept pending while offline).
- Enforcement is on each side: a share-only peer keeps `auto_connect` and `connected` false, so the `accepts` guard refuses input, mirroring, clipboard, apps and statistics, and `LINK_STATE` cannot turn it on. Any new feature must stay behind that guard unless it is meant for share-only devices.
- Widening back to control is a new pairing request that the other user approves.
- The screen layout, edge switching and the tray use control devices only.

### Versions, changelog and updates

Follow [`RELEASING.md`](RELEASING.md): ask before any version bump (`+0.0.1`), note each user-visible change in `CHANGELOG.md`, and keep updater settings (`updates.check`, `updates.install`, both default on) persisted with `#[serde(default)]`. IPC: `set_update_settings`, `get_update_status`, `check_for_updates`, `install_update`. Never install while `input_idle()` is false, except on the user's **Restart now**.

A tab answered later is reported with `TAB_ANSWER`; only the device asked, for the id it was asked about, is believed.

### Statistics

- Count in the core: the state machine pushes a `Tally` into `Kvm::tallies` (never from a driver), and the engine files it after releasing the `kvm` lock. A new thing to count needs a `Tally` variant, a `Counts` field, a row in `src/Statistics.tsx` and a test.
- Store numbers only: no key codes, text, URLs or device names. They live in `stats.json` beside `config.json`, saved every 30 s when changed and on exit. An unreadable file is left alone.
- `Counts` is filed in 15-minute buckets kept for eight days, plus an all-time total. The UI passes local midnights to `get_stats`, so day boundaries follow the computer's time zone.
- Time saved is an estimate from `SavedSeconds` (defaults: 5 s per switch, 15 s per clipboard copy, 20 s per page) and must be labelled as one. Switches within 3 s of the last count once.
- IPC: `get_stats`, `set_saved_seconds`, `reset_stats`.
- Sync: every 30 s each device asks its connected, paired devices for their own counts (`STATS_REQ` / `STATS_RES`). A device shares only what it counted itself and keeps one copy per peer, keyed by the random `device` id in `stats.json`, so totals are never counted twice. The newest estimate values win. A reset carries a time (`reset_ms`): devices erase their counts when they learn of a newer one, and older copies are discarded.


### Pointer and scrolling

These preferences describe how one paired computer's input behaves on this one. They are stored on the controlled computer, on its `PeerDevice`, and applied in `inputinsync-core/src/kvm.rs`, so both platforms behave alike and the mobile controller is unaffected.

| Field | Default | Meaning |
| :--- | :--- | :--- |
| `match_pointer_speed` (global) | on | Off moves the pointer exactly as sent |
| `pointer_speed` | `None` | Percent, `25..=400`. `None` is Automatic: this main screen's width over the peer's, never below 100% |
| `scroll_local_direction` | off | Use this computer's scroll direction instead of the peer's |
| `scroll_speed` | `None` | Percent, `25..=400`. `None` scrolls as far as sent |

- Never change the operating system's mouse, trackpad or scroll settings.
- Keep fractions between events when scaling, so slow movement is not lost.
- The edge failsafe uses movement as sent, so pointer speed does not change how hard an edge is to cross.
- `WHEEL` flag `2` tells the receiver that the sender scrolls naturally. A sender without it is treated as traditional.
- `PlatformDriver::natural_scrolling` defaults to `false`. macOS reads `com.apple.swipescrolldirection`. Windows does not read its per-device direction setting yet.
- Add a new input preference in this order: `PeerDevice` with a serde default, `kvm.rs` with a test, the Tauri command, `PointerScrollSettings.tsx`, then these documents.

### Keyboard mapping

- `key_map` on `PeerDevice` maps a physical modifier (HID `0xE0`, `0xE2`–`0xE4`, `0xE6`, `0xE7`) to the one that peer receives. `None` keeps the automatic Ctrl and Cmd/Win swap.
- Unlike pointer preferences, it is applied by the **controlling** computer (`set_key_map`, `kvm.rs`): it sends the value the peer's swap turns into the wanted key. So the protocol is unchanged, older peers work and the mobile controller is unaffected.
- The map is fixed when control crosses over, so presses and releases always match.
- InputInSync shortcuts match the physical keys, not the mapped ones.
- A key that arrives flagged with a modifier that was never pressed (macro tools do this) gets that modifier pressed before it and released after it.

### Command tap and app input

`keyboard` on `PeerDevice` holds these, applied by the controlling Mac (`set_keyboard_options`).

- A Command tap is Command pressed with no other modifier and released within 500 ms, with no key, click or scroll in between.
- A shortcut kept on this Mac releases the modifiers held on the peer (tapping Ctrl first on Windows, so no menu opens) and is replayed locally with `inject_key`, because the peer's copies of the modifiers never reached macOS. `record_combo` reads it in the input hook, ahead of the app that registered it.
- App input is read by a second, session-level event tap that ignores hardware events (source process `0`) and InputInSync's own. Text goes as `TEXT_INPUT`; shortcuts go as keys with the automatic Ctrl/Cmd swap, not the key map, so that a paste stays a paste. Cmd + V sends the clipboard first when Clipboard Sync is on.
- A tapped event keeps only the plain character of its key, so `typed_text` asks the keyboard layout what the modifiers type. That call runs on the main thread.
- Never log typed text.

## 3. Treat persistence, protocol, and errors as contracts

- Keep wire formats little-endian and update `docs/PROTOCOL.md` in the same change as any opcode or framing change. Add round-trip coverage for new protocol types.
- Make persisted-structure additions backward compatible with serde defaults or optional fields. Do not rewrite or discard existing user configuration on parse or migration errors.
- Return actionable errors across Tauri IPC. Frontend and mobile callers should show failures in the relevant UI rather than silently swallowing them.
- Keep macOS permission requests and status on the shared `PlatformDriver` contract; update the Permission Guide, Settings status, IPC command registration, and platform guide together when a permission changes.
- Do not log tokens, pairing PINs, clipboard contents, URLs containing session tokens, or other user secrets.

## 4. Keep the UI unified and accessible

- Use the shared React desktop UI on both operating systems. Do not fork screens by platform; use OS-aware labels or small affordances where needed.
- Use design tokens from `tailwind.config.js` and `src/index.css`. Keep focus indicators visible, controls keyboard reachable, and mobile touch targets comfortable.
- Use bundled `lucide-react` icons for desktop controls and tabs; icons supplement visible labels and must have `aria-hidden="true"` when the adjacent label conveys their meaning. Do not rely on color or icon shape alone to explain an action or state.
- Keep connection actions aligned with their actual transition: `Connect` uses a plug icon and success tokens, `Disconnect` uses an unplug icon and danger tokens, and pending pairing shows a spinner and status text. Keep accessible names specific to the peer.
- When the paired primary peer is disconnected, keep the Arrange Displays layout visible but dimmed and desaturated, cover its controls with the **Run app or connect device** status overlay, and disable those controls. Remove the overlay and restore controls when the peer connects.
- Keep desktop and mobile assets local and offline-safe. Do not add remote fonts, icon CDNs, or runtime dependencies on a hosted asset service.

## 5. Preserve window and tray lifecycle

- Closing a desktop window hides it and leaves background KVM/mobile services running; the explicit Quit action exits the app.
- On macOS, hide the Dock icon when all primary windows (`main`, `settings`, and `permissions-guide`) are hidden. Keep the Menu Bar item available for controls and reopening; the native Hide command also hides the Dock icon. Restore Dock visibility before unhiding, unminimizing, showing, and focusing a window. Auxiliary tab and warp windows do not keep the Dock icon visible.
- Every action that restores a hidden or minimized window must use the shared `restore_window` helper in `src-tauri/src/lib.rs`. The order is restore Dock visibility, unhide the app on macOS, then `unminimize`, `show`, and `set_focus`; Dock/app reopen and second-launch events restore a window.
- Do not discard restore errors. Report a missing window label or failed platform operation to stderr with enough context to identify the action, without including secrets.
- Keep the macOS Permission Guide, Settings, and main hub restoration paths on the same lifecycle contract.

## 6. Update documentation with behavior

For any change to user-visible UI, platform behavior, permissions, IPC, persistence, protocol, tray menus, or installation workflow:

1. Update `README.md` for user-visible capabilities and documentation links.
2. Update the matching platform, design, architecture, protocol, or development document in `docs/`.
3. Update `STANDARDS.md` when a durable engineering invariant changes.
4. Update this file and `AGENTS.md` when the developer workflow or required invariant changes.
5. For mobile mirroring or capture changes, update [`MOBILE_SCREEN_MIRRORING.md`](MOBILE_SCREEN_MIRRORING.md), [`PROTOCOL.md`](PROTOCOL.md), [`ARCHITECTURE.md`](ARCHITECTURE.md), and the affected platform documents together.
6. Keep `docs/assets/screenshots/`, `brand/symbol/` and `src-tauri/icons/` intact unless the change explicitly replaces them.

Do not document planned behavior as implemented. Keep examples, dimensions, menu labels, file paths, and commands aligned with the current source.

## 7. Verify within the authorized boundary

- Run applicable static checks after source edits when permitted by the active task. Documentation-only changes should receive available documentation or link checks; do not run tests or `npm run verify:prebuild` unless the user asks to test or verify implementation.
- `npm run verify:prebuild` is the composed source verification gate and includes TypeScript checks, Rust formatting/linting, and tests. Report exactly what ran and what remains unverified.
- Build, package, install, launch, release, and runtime operations are externally managed by default. For InputInSync, an explicit user request authorizes only the named operation. A request to build does not also authorize installation or release.
- An explicit install request authorizes the repository install script's post-verification launch as part of that install workflow; it does not authorize unrelated runtime actions.
- Preserve the canonical macOS install path `/Applications/InputInSync.app`. Successful macOS installs must not retain hidden rollback bundles or duplicate app copies. Do not invoke archived build/install helpers.
- Repository install scripts launch the installed app only after install verification succeeds. Keep this post-install launch step in both supported platform workflows.
