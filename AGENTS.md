# InputInSync Agent Guidelines

This repository follows these guidelines and the engineering contract in [`docs/DEVELOPER_INSTRUCTIONS.md`](docs/DEVELOPER_INSTRUCTIONS.md).

## Tauri Build, Install, and Runtime Operations

- Build, package, install, launch, release, and runtime operations are externally managed by default. An explicit user request in the active conversation authorizes only the named operation. A request to build does not authorize install, release, or publication.
- An explicitly authorized install uses the repository install script, whose post-verification launch is part of the install workflow. Do not separately launch the app outside that documented step unless launch is explicitly requested.
- Without that explicit request, keep edits limited to source, configuration, and documentation work, using read-only inspection and static checks when applicable.
- Use current repository-owned workflows for explicitly authorized operations. Do not invoke or recreate archived build/run helpers.
- Use `scripts/install-macos.sh` and `scripts/install-windows.ps1` for installs and upgrades; both stop running app processes before replacing the installed version, verify the install, then launch the installed app.
- On macOS, the canonical install destination is `/Applications/InputInSync.app`.
- Windows NSIS installs use per-machine mode and default to `%ProgramFiles%\InputInSync`.

## Versioning and Releases

- Never change the version without the owner's confirmation; keep the current one until they say to bump. A bump is `+0.0.1` unless they name another version.
- Add every user-visible change to `CHANGELOG.md` under `[Unreleased]`, and keep the docs in step with it.
- Never run CI on GitHub: no workflows in `.github/`. Verify, build and release on the owner's computers only.
- Release only on an explicit request, with `scripts/release.mjs`. The full rules, signing keys and updater behaviour are in [`docs/RELEASING.md`](docs/RELEASING.md).

## Documentation & Standardization Invariants

- Use [`docs/DEVELOPER_INSTRUCTIONS.md`](docs/DEVELOPER_INSTRUCTIONS.md) as the canonical cross-layer workflow and parity guide; keep platform exceptions explicit and documented.

- Keep `README.md`, `AGENTS.md`, and all `docs/*.md` specifications synchronized with any protocol opcode, Tauri IPC command, UI workflow, or `PlatformDriver` change.
- Keep `docs/assets/screenshots/` current with sample data only. Logos, concepts and other marketing art are kept outside the repository.
- Follow [`docs/STANDARDS.md`](docs/STANDARDS.md) for:
  - Cross-platform `PlatformDriver` parity (`crates/inputinsync-platform/src/macos.rs` & `windows.rs` symmetric HID keymaps, `set_cursor_locked`, and `tailscale_peers`). While another device controls the pointer, prevent local cursor movement from tracking remote motion; Windows parks it and consumes local events, while macOS hides and re-parks it when needed. Restore it in a balanced way on unlock.
  - One unit of relative movement is one macOS point; do not rescale it in the driver. Because macOS applies posted events late, the driver trusts the position it last set for 100 ms, until this device's own mouse moves.
  - Key mappings (`key_map`, `keyboard`) are per peer and applied by the controlling computer in `kvm.rs`, with no protocol change. A preset never changes anything until chosen. Follow "Keyboard mapping" in `docs/DEVELOPER_INSTRUCTIONS.md`.
  - Pointer and scroll preferences are per peer, applied by the controlled computer in `kvm.rs`, and never change system settings. See "Pointer and scrolling" in `docs/DEVELOPER_INSTRUCTIONS.md`.
  - Zero mock or hardcoded synthetic peers (`CoreEngine` and `src/App.tsx` must reflect only live discovered, manually probed, or persisted paired peers).
  - Backward-compatible serialization (`Option<T>` / `#[serde(default)]` on `PersistedConfig` and `PeerDevice`).
  - Windows clipboard polling and writes use the native clipboard API; do not add recurring shell subprocesses for clipboard access.
  - All tray/menu actions that restore a Tauri window must use the shared restore helper: unminimize, show, then focus. Do not silently discard restore errors; preserve actionable diagnostics for a missing window or failed operation.
  - The Clipboard Sync preference gates both outgoing clipboard polling and incoming clipboard writes.
  - The Border Warp Sound preference (`warp_sound`, default enabled) gates `PlatformDriver::play_warp_sound`, which synthesizes a soft wind cue in `crates/inputinsync-platform` and plays it asynchronously off the input hook only when leaving a screen border (`!effect.entering`).
  - The Shared keyboard and mouse preference (`shared_control`, default enabled) uses `CLAIM`/`ATTACH` so input follows the computer in use. Edge failsafe (`edge_resistance`, default `medium`) and warp volume (`warp_volume`, default `100`) are persisted too. Switching rules and thresholds are in `docs/DEVELOPER_INSTRUCTIONS.md` section 2; keep UI, state, protocol, KVM behavior, and platform docs aligned.
  - Game mode (`game_mode`) is one switch shared by connected computers, as are game pauses. Pausing must remove the input hooks, not only ignore input. See "Game mode" in `docs/DEVELOPER_INSTRUCTIONS.md`.
  - Phones (`android/`) are remotes, never peers: keep them out of `peers`, and run web and phone sessions through `controller.rs`. See "Phone remote" in `docs/DEVELOPER_INSTRUCTIONS.md` and `docs/ANDROID.md`.
  - Sending a tab (`tabs.rs`) needs a paired device, not a connected one; text (`TEXT_SHARE`) likewise. Never send private-window pages, or log addresses or text. Share-only pairings (`share_only`) must never gain control: keep new features behind the `accepts` guard. See "Send a tab" in `docs/DEVELOPER_INSTRUCTIONS.md`.
  - Statistics are counts only (`stats.json`, never contents), shared between paired devices. Follow the Statistics rules in `docs/DEVELOPER_INSTRUCTIONS.md` when adding or changing a counter.
  - Mobile screen mirroring uses changed JPEG frames and separate pointer messages over the authenticated WebSocket. Keep capture in `PlatformDriver`, with ScreenCaptureKit on macOS and GDI on Windows, and use frame acknowledgements to bound in-flight images. Do not describe WebRTC or hardware video encoding as implemented.
  - macOS permissions are tracked separately for Accessibility, Input Monitoring, and Screen Recording. Screen Recording gates capture; Input Monitoring is needed for global keyboard capture.
  - On macOS, restore flows must unhide the application before showing the target window; Dock/app reopen events must use the shared restore path.
  - On macOS, hide the Dock icon when all primary windows are hidden while keeping the Menu Bar item and background services active. Restore Dock visibility before any app window is restored; the native Hide command follows the same background behavior.
  - Launch at login uses `SMAppService` on macOS 13+ and a LaunchAgent before that. Show the status the system reports, and never register it again at startup or with another setting. Windows start hidden; `setup` shows the main window except for a macOS login launch with its permissions granted. See `docs/PLATFORM_MACOS.md` section 1.
  - Unified Stitch warm-charcoal & amber Tailwind tokens (`tailwind.config.js`), offline-first app icons (`brand/symbol/` & `src-tauri/icons/`), and protocol compatibility (`crates/inputinsync-protocol`).
  - Desktop network/statistics tabs and transport selectors use bundled `lucide-react` icons; labels must remain visible and icon/color must not be the only state cue. Peer Connect uses the success/plug treatment, Disconnect uses the danger/unplug treatment, and pairing wait state includes a spinner and text. The paired primary peer's disconnected Arrange Displays canvas is dimmed, desaturated, covered by a **Run app or connect device** overlay, and its controls are disabled until reconnect.

## Developer Verification Gate

- Run applicable static checks after source edits. The composed `npm run verify:prebuild` also runs lint and tests; run tests or that full gate only when the user asks to test or verify the implementation.
- For `android/` changes, `npm run verify:android` runs its unit tests and lint without producing an APK. It needs JDK 17 and the Android SDK.
- See [`docs/DEVELOPMENT.md`](docs/DEVELOPMENT.md) for toolchain prerequisites and external/authorized build & install commands.

## Recommended Skills & Engineering References

- **UI Design & Tokens (`src/`, `web-mobile/`)**: Use the `hallmark` skill when designing or building new views to enforce `:root` CSS tokens, `:focus-visible`, `prefers-reduced-motion`, and `sloplint` checks.
- **Accessibility & Tap Targets**: Use `a11y-debugging` (Chrome DevTools MCP) to audit semantic HTML, ARIA labels, contrast, keyboard navigation, and mobile touch targets.
- **Web Performance**: Use `web-perf` to audit QR-scan load latency and Core Web Vitals for the embedded `web-mobile/` controller.
- **Browser Diagnostics**: Use `chrome-devtools` for live DOM and WebSocket inspection in `web-mobile/`.
- **Workspace Customizations**: Use `agy-customizations` when authoring InputInSync-specific rules, skills, or hooks.
- **Optional Marketplace Plugins**:
  - **Stitch Design** (`antigravity-plugins-official/plugin/stitch`) — Live canvas UI exploration and iteration.
  - **Context7** (`antigravity-plugins-partners/plugin/context7`) — Up-to-date docs for Tauri 2, `objc2`, ScreenCaptureKit, and `windows-rs`.
  - **Superpowers** (`antigravity-plugins-partners/plugin/superpowers`) — Structured planning, TDD, and code review workflows.

