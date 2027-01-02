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

Everything under **Settings → Keys** is stored per peer on the **controlling** computer and applied in `kvm.rs`. The protocol does not change, so older peers work and the mobile controller is unaffected.

| Field on `PeerDevice` | Holds | Command |
| :--- | :--- | :--- |
| `key_map` | Held modifiers: physical HID (`0xE0`, `0xE2`–`0xE4`, `0xE6`, `0xE7`) to the one the peer receives. `None` is the automatic Ctrl and Cmd/Win swap | `set_key_map` |
| `keyboard.taps` | Physical modifier to the key tapped on a Windows peer | `set_keyboard_options` |
| `keyboard.shortcuts` | `{ from, to }`, written by the Mac style preset; `to` is in the peer's own keys | `set_keyboard_options` |
| `keyboard.shortcuts_here` | **Which computer runs your shortcuts?** set to **You type here** | `set_keyboard_options` |

Rules:

- **Order:** emergency return, then translated `shortcuts`, then InputInSync's own tab, text and switch shortcuts, then editing shortcuts, then `shortcuts_here`, then the modifier map.
- **Where shortcuts work** is this one switch per peer. Name both computers and their roles in the UI; "this computer" alone was unclear. Do not add per-shortcut lists: users keep their shortcuts in other apps, and macOS cannot report which ones those apps registered.
- **`shortcuts_here`:** a key pressed with Ctrl, Alt or Cmd/Win (not Shift alone) releases the peer's modifiers and is replayed on this computer with `inject_key`, because the OS never saw the swallowed modifiers. Translated shortcuts are off. A held key does not repeat.
- **Editing shortcuts:** with `shortcuts_here` on, A, C, V, X and Z with exactly Cmd (macOS) or Ctrl (Windows), and Shift with Z, still go to the peer (`is_editing_shortcut`): on the typing computer they have nothing to act on. Each press is a complete tap with the automatic swap, not the maps, and the peer's modifiers are then put back. The list is fixed; do not make it editable.
- **Matching** uses the physical keys and exactly those modifiers, on either side.
- **Wire keys:** the peer swaps Ctrl and Cmd/Win on arrival, so send the value that swaps back into the wanted key (`wire_keys`, `sent_as`).
- **Map stability:** maps are copied when control crosses over, so presses and releases always match. Two keys mapped to one stay down until both are up.
- **Translated shortcuts** put an overlay of modifiers on the peer (`hold_there`), pressing before releasing so that Windows opens no menu. The overlay lasts until a modifier of `from` other than Shift is released, or another key is pressed; arrows and Esc stay inside it for the window switcher. A `from` with no modifiers ends with its key.
- **Taps** need the modifier pressed with nothing else held and released within 500 ms, with no key, click or scroll in between. Nothing is added when holding the key already sends the tapped key.
- **Flagged modifiers:** a key flagged with a modifier that was never pressed gets it pressed around the key.
- **App input** is forwarded only while `shortcuts_here` is on (macOS only). A session-level event tap reads it, ignoring hardware events (source process `0`) and InputInSync's own. Text goes as `TEXT_INPUT`; shortcuts go with the automatic swap, not the maps, so a paste stays a paste. Cmd + V sends the clipboard first when Clipboard Sync is on. `typed_text` asks the keyboard layout on the main thread. Never log typed text.
- **Presets** live in `KeyboardSettings.tsx` and only write the fields above. They leave `shortcuts_here` alone. The default for a new pairing changes nothing.
- **Saved settings:** `StoredOptions` drops the per-shortcut "keep here" rows that earlier builds wrote. Keep new fields defaulted and convert there when a shape changes.

When adding a mapping feature, change `kvm.rs` with a test, then the Tauri command, `KeyboardSettings.tsx`, the changelog and these documents. A new key in the lists must exist in both drivers' HID keymaps.

### Game mode

One switch (`game_mode`, saved), shared by connected computers; there are no per-game choices. `paused_game` is runtime state.

- **Game mode on** pauses at once and until turned off, with no detection needed, including from startup (before the hooks are installed). **Resume now** turns it off. With it off, a detected game only asks, and pauses if told, until that game closes.

- **Sync** uses `GAME_STATE` (`send_game_state`, `apply_game_state`): sent on every change and repeated after each 3 s link check, each on its own authenticated connection and answered in kind. Change the switch only through `set_game_mode`, which raises `game_mode_rev` (saved). The higher count wins and on wins a tie (`game::supersedes`), so a computer that was away catches up.
- **A peer's game** is borrowed, never copied into the switch or passed on (`PeerGames`). It ends when the peer reports none, disconnects, or is quiet for 10 s. A report with an older count is ignored, so that **Resume now**, which turns the switch off on every computer, cannot be undone by a late message.
- **Only connected peers** count (`accepts`), so share-only and disconnected devices cannot pause this one. Handle `GAME_STATE` ahead of the paused checks in `dispatch_peer_message`, or a paused device could never be resumed.
- **Detection** is `PlatformDriver::running_games` (`games.rs` and each driver), polled every 4 s. A game is gone after three checks without it (`game.rs`).
- **Launchers:** add one in `games.rs` (rules and tests) and the driver that reads its record. Never count a launcher itself (`not_a_game`) or a broad folder (`too_broad`), since that would pause all the time. Amazon Games, EA and itch.io are found in their default folders.
- **Pausing** (`apply_pause`) first ends control in both directions (`Kvm::pause`), then removes the input hooks (`set_input_hooks_paused`), and stops clipboard sync, mobile input and screen capture. Tabs and text still work. Call `apply_pause` after any change to the switch or to either kind of game.
- **A paused device** sends an arriving pointer back with `EDGE_LEAVE`, so older peers need no change. It does not tell the peer why.
- **Notifications** are native (`notify_mac.rs`, `notify_win.rs`) because Tauri's plugin has no desktop buttons. The Windows identifier must match `tauri.conf.json`.
- Full-screen state is not used: videos and presentations look the same as games.

### Link health and the log

- The open control link sends `HEARTBEAT` every 500 ms (`forward_to_peers`). One left unanswered for 2.5 s, or a send stalled for 3 s, drops the link, releases the pointer and discards what was queued. The controlled side releases input when a controller that sends heartbeats is silent for 8 s. Older peers already answer heartbeats. The 3 s check on a separate connection cannot see a dead control link.
- `logfile.rs` writes `inputinsync.log` beside the settings, one old file kept past 1 MB. Only messages from InputInSync's own crates are written, without fields. Never log addresses, device names, typed or copied text, or keys.

## Phone remote (Android app)

- A phone pairs through the usual approval with `remote: true`. It is stored in `remotes` and
  `remote_keys`, never in `peers`, so it has no place in the display layout and cannot be crossed
  into. Its key opens only a `REMOTE_SESSION`.
- `controller.rs` runs both the web controller and the phone session. Add a controller feature
  there once, then to `web-mobile/` and `android/`, and keep `Wire.kt` in step with the protocol
  crate.
- The `phone_remote` preference (default on) refuses new phones and ends open sessions.
- The `keep_awake` preference (default on) holds off sleep and the idle lock through
  `PlatformDriver::keep_awake` only while a phone or web controller is connected, never for a
  computer peer, which stays connected all day. macOS runs `caffeinate`; Windows uses
  `SetThreadExecutionState`, which does not stop a policy-enforced screen saver lock.
- `HOST_ADDRESSES` lets the phone follow the computer between LAN and Tailscale. Ports are fixed
  at 7445.
- See [`ANDROID.md`](ANDROID.md).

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
