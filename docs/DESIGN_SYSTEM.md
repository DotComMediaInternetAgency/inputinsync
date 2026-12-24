# Unified Design System

InputInSync uses a **single, dark-first visual design** across **macOS**, **Windows**, and the **Mobile Web Controller**, while adapting window chrome, tray/menu bar behavior, and modifier labels to feel native on each OS.

---

## 1. Visual Reference

Our desktop hub layout uses a clean, compact card aesthetic:

- **Main window**: [`assets/screenshots/hub.jpg`](assets/screenshots/hub.jpg) (sample data)
- **LAN Mode**: [`assets/ref-tailremote-lan.jpg`](assets/ref-tailremote-lan.jpg)
- **Tailscale Mode**: [`assets/ref-tailremote-tailscale.jpg`](assets/ref-tailremote-tailscale.jpg)

### Production Tailwind Tokens (`tailwind.config.js` & `src/index.css`)

| Token | Value | Usage |
| :--- | :--- | :--- |
| `dark-surface` / `dark-background` | `#141312` | Primary warm-charcoal window & app canvas background |
| `dark-surface-container-lowest` | `#0F0E0D` | Recessed monitor canvas & inline input wells |
| `dark-surface-container-low` | `#1C1B1A` | Peer device rows & list surfaces |
| `dark-surface-container` | `#211F1E` | Elevated card containers (`Share This Device`, `My Devices & Screen Layout`) |
| `dark-surface-container-high` | `#2B2A28` | Secondary buttons, interface dropdowns, standby controls |
| `dark-outline-variant` | `#3B3734` | `1px` structural card & divider borders |
| `dark-primary` | `#FFC174` | Active Mac display outline, focus rings, amber highlights |
| `dark-primary-container` | `#F59E0B` | Primary CTAs (`Copy Link`, active toggle) |
| `dark-secondary` | `#7BD0FF` | Peer display outline & edge swap indicator (`ArrowLeftRight`) |
| `success` / `success-container` | `#34D399` / `#064E3B` | Connected device indicator, Connect action, & live status pill |
| `danger` / `danger-container` | `#F87171` / `#7F1D1D` | Disconnect actions and connection-off state |
| `on-success` / `on-success-container` | `#022C22` / `#A7F3D0` | Connect action hover and default label/icon |
| `on-danger` / `on-danger-container` | `#450A0A` / `#FECACA` | Disconnect action hover and default label/icon |
| `warning` | `#FBBF24` | App handoff & connection/pairing warning banners |
| `dark-on-surface` / `dark-on-surface-variant` | `#E6E1DF` / `#D8C3AD` | Primary & muted typography |
| `rounded-lg` / `rounded-full` | `16px` / `9999px` | Card containers & top mode/status pills |

---

## 2. Desktop Main Window Layout (macOS & Windows)

Both macOS and Windows render the exact same React/TypeScript layout inside a compact `460 × 620` window with native window decorations:

1. **Top Bar**:
   - **Left**: Native window controls (`macOS` traffic lights on left; `Windows` minimize/close on right).
   - **Tab bar** (full width, below the header on every screen): cloud-marked **`Tailscale`** | ethernet-marked **`LAN`** | chart-marked **`Statistics`**. The first two show the hub on that network; the active transport icon is green, also while Statistics is open. Settings uses the same cloud and ethernet marks for its transport selector.
   - **Right**: Live connection badge (e.g., **`● 1 connected`**).
2. **Share This Device Card** (Mobile QR & Link):
   - **Tailscale Mode**: Shows device name (e.g., *Emre's MacBook Air*), subtitle *"Scan with your phone, or copy the link"*, **`Copy Link`** button, and crisp high-contrast **QR Code**.
   - **LAN Mode**: Shows `Direct Network` with port badge (`:7444`), active toggle switch, interface selector (`LAN · 192.168.1.x`), **`Copy Link`** button, **Rotate Token (`↻`)** button, and **QR Code**.
3. **My Devices & Screen Layout Card**:
   - **Zero-Mock Discovery State**: When no peers are discovered or paired (`hub.peers.length === 0`), displays an honest empty state (*"Searching for nearby devices..."*) instead of hardcoded devices.
   - **Devices & Approval Pairing**: a search button and **`+ Add Device`** run a visible search with a progress bar, and the IP address or name field appears only when nothing new is found (or via **Not listed?**); each peer has a green plug **`Connect`** action or red unplug **`Disconnect`** action and **`×` Remove**. While waiting, the connect action shows a spinner and an inline banner says to click **Approve** on the other device and offers **Cancel**. The destination shows a modal dialog (focus on **Deny**) and keeps its window on top until answered. Online Tailscale computers that have not answered appear in a collapsible **"On your Tailscale, not replying"** list (Tailscale tab only), each with the reason.
   - **Arrange Displays** inline mini-canvas (rendered when a peer is paired): swap Left/Right edge handoff alignment (`ArrowLeftRight`) and trigger **Send Tab** handoff. When the peer is disconnected, dim and desaturate the canvas, cover its controls, and show **Run app or connect device**.
  - **Cross-Edge App Handoff Toast**:
    - When dragging a browser window across the screen edge onto the peer device, a subtle edge-glow indicator confirms the handoff.
    - If the matching app (e.g., *Google Chrome*) is **not installed** on the destination device, a non-blocking **Warning Toast** (using the warning color token) appears: *"Google Chrome was not found on this device"* with a secondary **"Open in Default Browser"** action button.
4. **Footer Bar**:
   - Version (`v0.1.1`), **`Remote unlock`**, and **`Launch at login`** controls. **`Launch at login`** shows the system's real status. If it needs approval or failed, the footer shows a warning icon that opens Settings, where a message explains it and, for approval, an **Open Login Items** button opens System Settings.
   - The Settings window has five tabs (lucide icons above their labels): **General** (start-up, clipboard, shared control, warp sound, edge failsafe), **Input** (pointer and scrolling per computer), **Keys** (key mappings per computer), **Shortcuts** (fast switch, sending tabs and text) and **System** (network, updates, permissions).
   - Settings also exposes **Shared keyboard and mouse** (default on): deliberate local use of the computer the pointer left moves control there. Off, claims are disabled and moving the controlled computer's mouse takes control back.
   - **Pointer and Scrolling**: a **Match pointer speed** switch, then one group per paired computer (**From _name_**) with selects for pointer speed, scroll direction and scroll speed. A 25–400% slider appears only for a value set here, and saves when released. Share-only pairings are not listed.
   - **Keys** tab: a **Computer** select when more than one is paired, a preset select, then cards for **Modifier keys** (a row per modifier, held and tapped, with **Set left and right separately**), **Which computer runs your shortcuts?** (first: a two-part switch showing each computer's name with **You type here** or **Being controlled**, and one line explaining the choice). Computers on the same system show only held modifiers.
   - **Edge failsafe** select (`Off`: `0 px / 0 ms`; `Light`: `40 px / 80 ms`; `Medium`: `120 px / 180 ms`; `Firm`: `300 px / 400 ms`). It affects edge pushes in both directions; explicit switches bypass it.
   - **Warp sound volume** slider (`0–100%`, steps of 10, disabled while the sound is off). The slider saves on pointer release or keyboard key release.
   - **Handover notice**: when a computer gives its input away, the edge animation carries an `Input → <device>` pill for about two seconds.
   - **Statistics** (third tab of the main window): range toggle (`Today`, `7 days`, `All time`), estimated time saved with a comparison, counts, a seven-day bar chart, editable estimate values, the devices included with their last sync, and a two-click reset that applies to all devices. A pairing request or handoff warning returns to the hub.
   - **Send Tab picker** (small always-on-top window): the page's address, one button per paired device with its number key and route (`LAN`, `Tailscale`, `Offline` in words), `Esc` to cancel. A received tab that needs approval shows sender, address, **Ignore** and **Open**.
   - **Send text** (same window): an editable box prefilled from the clipboard, the preselected device outlined, Ctrl/⌘ + Enter to send. Received text shows sender, the text, **Dismiss** and **Copy**.
   - **My Devices** lists control devices first, then a **Tabs and text only** group with **Allow control** and remove. Control cards offer **Share only**.
   - **Updates**: a banner under the tabs with **Later** and **Update** or **Restart now**; Settings has **Check for updates**, **Install automatically** and **Check now**.

---

## 3. Native Menu Bar (macOS) & System Tray (Windows) Parity

Both platforms expose an identical **quick-control surface** from the OS status area:

| Feature | macOS (`NSStatusItem`) | Windows (`Shell_NotifyIcon`) |
| :--- | :--- | :--- |
| **Icon State** | Monochrome `44×44` template icon (`tray-template.png` via `icon_templated`, derived from `brand/symbol/inputinsync-symbol-dark.png`) | Color `44×44` Device Bridge symbol (`tray-windows.png` derived from `brand/symbol/inputinsync-symbol-dark.png`) |
| **Menu Structure** | • `Bring pointer back from <device>` *(only while it is away)*<br>• One row per paired device: `DCM-ASUS · Connected` (click to move the pointer there; `Standby` is disabled)<br>• `Add device…`<br>• `Permission needed…` *(only while one is missing)* / `Update available…` *(only when there is one)*<br>• `Open InputInSync`<br>• `Quick Settings`: checkable `Shared keyboard and mouse`, `Clipboard sync`, `Border warp sound`, `Launch at login`<br>• `Mobile Remote`: `Copy share link`, `Rotate QR token`<br>• `Settings… ⌘,`<br>• `Help`: `Permission Guide…`, `Check for Updates…`, version<br>• `Quit InputInSync ⌘Q`<br>• *(Plus native macOS Application Menu `InputInSync → Settings… ⌘,`)* | • `Bring pointer back from <device>` *(only while it is away)*<br>• One row per paired device: `DCM-ASUS · Connected` (click to move the pointer there; `Standby` is disabled)<br>• `Add device…`<br>• `Permission needed…` *(only while one is missing; Windows needs none)* / `Update available…` *(only when there is one)*<br>• `Open InputInSync`<br>• `Quick Settings`: checkable `Shared keyboard and mouse`, `Clipboard sync`, `Border warp sound`, `Launch at login`<br>• `Mobile Remote`: `Copy share link`, `Rotate QR token`<br>• `Settings… Ctrl+,`<br>• `Help`: `Permission Guide…`, `Check for Updates…`, version<br>• `Quit InputInSync Ctrl+Q` |
| **Start at Login** | Stays in the Menu Bar with no window or Dock icon, unless a permission is missing; a manual start opens the main window | Opens the main window |
| **Close-to-Tray** | Closing the last primary window hides the Dock icon and leaves the Menu Bar item, KVM & Mobile servers active; restore brings the Dock icon back before unminimize → show → focus | Closing main window hides to System Tray while keeping KVM & Mobile servers active; restore runs unminimize → show → focus |

---

### Warp Effect

A 160 × 320 logical-pixel transparent, click-through window at the crossed edge shows three glowing amber rings for about `0.65 s`: spreading outwards where the pointer arrives, pulled into the edge where it leaves. With `prefers-reduced-motion`, the rings are hidden. When **Border warp sound** is enabled in **Settings → General** (default on), leaving a screen border also plays a soft, subtle wind cue on the departing machine.

## 4. Mobile Web Controller Design (3-Mode Interface)

When a user scans the QR code on a phone, the embedded web app opens with a **thumb-friendly bottom navigation bar** and **top quick-status strip**:

### Top Strip (Always Accessible)
- Host badge (`MacBook Air` or `Office-PC`) + latency indicator (`4 ms`).
- **Preferences**: on/off switches (`src/Toggle.tsx`) rather than checkboxes; all are on by default.
- **Controlled device**: the header shows the name and system of the device that has the pointer, and follows it when it moves by mouse, trackpad push or the `⇄` switch button. Trackpad, keys, typing, Apps and Mirror all act on that device, including Direct Touch. Mirroring shows its main display.
- **Key row** (Trackpad and Mirror): raised keycaps labelled for that device (`⌘ command`, `⌥ option` on macOS; `Win`, `Alt` on Windows). A held `Ctrl`, `Alt` or `⌘`/`Win` turns the next typed letter or digit into a shortcut.
- **Mode Switcher**: **`Trackpad`** | **`Mirror`** | **`Apps`** (with active app badge).
- **Keyboard Toggle** button + **Quick Actions** (Volume, Lock, Esc). The keyboard field types live: each change is sent at once, deleting on the phone sends Backspace, and `⏎ Enter` (or the phone's return key) presses Enter.

### Mode 1: Trackpad-Only (Default)
- **Full-screen multi-touch surface** with subtle grid/dot texture and tactile visual ripple on tap.
- **Gestures**:
  - 1-finger move → relative cursor delta (`0x01`)
  - 1-finger tap → Left Click; 2-finger tap → Right Click
  - 2-finger drag → smooth high-precision Scroll (`0x05`)
  - Hold-and-slide → drag & drop (lock left button while dragging)
- **OS-Aware Modifier Bar** above keyboard/bottom:
  - Controlling **macOS**: `⌘` `⌃` `⌥` `⇧` `Esc` `Tab`
  - Controlling **Windows**: `Ctrl` `Win` `Alt` `⇧` `Esc` `Tab`

### Mode 2: Live Screen Mirroring
- Changed JPEG frames of the controlled screen fill the viewport, with pointer position sent separately so it moves between frames. Frames travel over the authenticated WebSocket; platform capture uses ScreenCaptureKit on macOS and GDI on Windows.
- **Zoom**: pinch to zoom up to `5×` and drag two fingers to pan; in Direct Touch, one finger also pans. A `×` pill at the top right resets the zoom. A zoomed view asks only for the part in view, at the resolution the phone can show.
- **Follow** (on by default): a zoomed view pans to keep the pointer away from its edges. Dragging the view pauses it until the pointer moves again.
- Floating translucent **Trackpad / Direct Touch** toggle pill:
  - **Trackpad Cursor Mode**: move cursor anywhere accurately with a local smooth cursor (best for small phone screens).
  - **Direct Touch Mode**: tap directly on UI elements (`0x02` absolute coordinates, following the zoomed picture; the click is sent when the finger lifts).
- **Stream Quality Toggle**: `Smooth` vs `Data saver` (at most `640 px` wide). The host caps requested output at `1920 px` and mirror pacing at 30 fps.

Input-follow handovers display an **`Input → <device>`** edge label as a status announcement. Ordinary edge effects remain decorative.

### Mode 3: Active Apps & Instant Switcher
- Clean **card/grid list** of currently running GUI applications on the controlled Mac or Windows PC (fetched via `0x30`/`0x31`):
  - App Icon + App Name + Active Window Title + active highlight ring.
  - **Single Tap** → sends `APP_ACTIVATE` (`0x32`) to bring that app immediately to the foreground (and automatically switches back to Trackpad or Mirror if configured).
  - **Swipe left** → `End task` button (`0x33` action `2`). The app is stopped without a chance to save.
  - **Swipe right** → `Hide` on macOS or `Minimize` on Windows (`0x33` action `1`).
  - **Search / Filter** bar at top for machines with many open apps.

---

## 5. Design & Quality Standards

- **Token & Craft Enforcement (`hallmark` skill)**: All colors and fonts must flow through `:root` tokens (no hardcoded hex values past the token block). Avoid `transition: all`, enforce `:focus-visible` rings, provide `prefers-reduced-motion: reduce` fallbacks, and run `sloplint.mjs` on new UI pages.
- **Accessibility & Touch Targets (`a11y-debugging` skill)**: Audit both `src/` and `web-mobile/` with Chrome DevTools MCP. Ensure mobile controls (mode switcher, modifier bar, app cards) meet `>= 44×44 px` touch target guidelines and WCAG contrast ratios.
- **Mobile Load Performance (`web-perf` skill)**: Keep the embedded `web-mobile/` bundle lean so scanning the QR code renders the Trackpad controller near-instantaneously over LAN or Tailscale.
- **Interactive Prototyping (`generative_ui` skill & Stitch Design)**: Use `generative_ui` (or **Stitch Design**, `antigravity-plugins-official/plugin/stitch`) to prototype the Monitor Arrangement Canvas and 3-mode mobile controller before implementation.

---

## 6. App Icons

The mark is a device bridge: two device surfaces meeting at a shared connection point. The repository keeps only what the app needs: `brand/symbol/inputinsync-symbol-dark.png` for the headers and `src-tauri/icons/` for the bundle and tray. Logos and concept art are kept outside the repository.
