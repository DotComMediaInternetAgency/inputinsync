# Wire Protocol Specification

InputInSync uses a **compact little-endian binary framing protocol** shared across:
- **Desktop KVM** (authenticated, length-prefixed TCP streams)
- **Mobile Web Controller** (authenticated WebSocket binary frames)

Compact binary opcodes for input, **KVM Edge Handoff** and **Active Apps Switching**.

---

## 1. Frame Format

Every binary message begins with a 1-byte `opcode`:

```text
+----------+---------------------------------------+
| Op (1 B) | Payload (variable, little-endian)     |
+----------+---------------------------------------+
```

---

## 2. Opcode Table

### 2.1 Input Events (Client / Primary → Controlled Host)

| Opcode | Name | Payload Layout | Notes |
| :--- | :--- | :--- | :--- |
| `0x01` | `MOUSE_MOVE_REL` | `dx: i16`, `dy: i16` | Relative delta (KVM & Mobile Trackpad). |
| `0x02` | `MOUSE_MOVE_ABS` | `x_norm: u16`, `y_norm: u16` | Normalized `0..65535` across the target's main display, the one mirrored (Live Mirror direct touch). |
| `0x03` | `MOUSE_DOWN` | `button: u8` | `0=Left, 1=Right, 2=Middle, 3=Back, 4=Forward`. |
| `0x04` | `MOUSE_UP` | `button: u8` | Matches `MOUSE_DOWN`. |
| `0x05` | `WHEEL` | `dx: i16`, `dy: i16`, `flags: u8` | `flags & 1` = high-precision pixel scroll vs line notch; `flags & 2` = the sender scrolls naturally. Builds without the second flag never set it. |
| `0x06` | `KEY_DOWN` | `hid_usage: u16`, `modifiers: u8` | USB HID usage code + bitmask (`Ctrl=1, Shift=2, Alt=4, Meta/Cmd=8`). |
| `0x07` | `KEY_UP` | `hid_usage: u16`, `modifiers: u8` | Matches `KEY_DOWN`. |
| `0x08` | `TEXT_INPUT` | `len: u16`, `utf8: [u8; len]` | Direct Unicode text injection (mobile soft keyboard / IME). |
| `0x09` | `MAGNIFY` | `delta: i16` | Pinch-to-zoom gesture (`delta` in `1/1000` scale units). |

### 2.2 KVM Edge Handoff & Session Control

| Opcode | Name | Payload Layout | Notes |
| :--- | :--- | :--- | :--- |
| `0x10` | `EDGE_ENTER` | `edge: u8`, `pos_norm: u16`, `seq: u32` | `edge`: `0=Left, 1=Right, 2=Top, 3=Bottom`. `pos_norm` (`0..65535`) maps entry coordinate. |
| `0x11` | `EDGE_LEAVE` | `seq: u32`, `pos_norm: u16` | Controlled host → controller: the pointer crossed back. `seq` echoes the `EDGE_ENTER` it ends; `pos_norm` is the position along the edge. |
| `0x15` | `POINTER_ENTER` | `edge: u8`, `x_norm: u16`, `y_norm: u16`, `seq: u32` | Jump (switch shortcut or tray) without crossing an edge. `edge` leads back to the controller; `x_norm`/`y_norm` are the position within the current screen. No warp effect. |
| `0x16` | `POINTER_AT` | `seq: u32`, `x_norm: u16`, `y_norm: u16` | Controlled host → controller, in reply to `RELEASE_ALL`: where the pointer was, so a jump back lands in the same place. |
| `0x17` | `CLAIM` | Peer → Peer | *(empty)* | The sender's own input was used after the pointer left it; the receiver should send its input there. Ignored if the receiver is busy, already in a session, or sharing is off. |
| `0x18` | `ATTACH` | Controller → Controlled | `edge: u8`, `seq: u32` | Answer to `CLAIM`: starts control without moving the pointer. `edge` leads back. Ignored if the receiver has meanwhile taken control the other way. |
| `0x12` | `HEARTBEAT` | `ts_ms: u64` | Keepalive & RTT probe request (every `3000 ms` on connected peers). |
| `0x13` | `RELEASE_ALL` | *(empty)* | Safety reset: releases all held keys/mouse buttons and unlocks local cursor. |
| `0x14` | `HEARTBEAT_ACK` | `ts_ms: u64` | Echoes `ts_ms` back from peer for real-time TCP RTT calculation. |

`EDGE_ENTER.edge` is the edge of the *receiving* device that the pointer arrives through, and `pos_norm` is measured along the bounding box of all its monitors. `EDGE_LEAVE` is sent back on the same authenticated connection when the controller pushes past that edge again. With shared input enabled, the controlled device's own keyboard and mouse can be used without ending the session; with sharing disabled, its local mouse can send `EDGE_LEAVE` to take control back.

Protocol version `5` adds `CLAIM` and `ATTACH` for input-follow handovers. Both paired devices must support version `5` to follow local input between computers.

### 2.3 Clipboard Sync

The local Clipboard Sync preference gates sending and applying clipboard messages. Disabled peers neither poll/send local clipboard changes nor write incoming clipboard text to the local clipboard.

| Opcode | Name | Payload Layout | Notes |
| :--- | :--- | :--- | :--- |
| `0x20` | `CLIPBOARD_TEXT` | `flags: u8`, `len: u32`, `utf8: [u8; len]` | `flags & 1` = request/fetch current clipboard. |
| `0x21` | `CLIPBOARD_IMAGE` | `mime_len: u8`, `mime: [u8]`, `len: u32`, `bytes: [u8]` | PNG/JPEG clipboard transfer (capped at configurable limit, e.g., 16 MiB). |

### 2.4 Active Apps & Window Switching (Mobile ↔ Host)

| Opcode | Name | Direction | Payload Layout | Notes |
| :--- | :--- | :--- | :--- | :--- |
| `0x30` | `APPS_LIST_REQ` | Mobile → Host | *(empty)* | Requests current running GUI applications. |
| `0x31` | `APPS_LIST_RES` | Host → Mobile | `json_len: u32`, `json: [u8; json_len]` | UTF-8 JSON array of active apps (see schema below). |
| `0x32` | `APP_ACTIVATE` | Mobile → Host | `pid: u32`, `window_id: u64` | Focuses/unminimizes the target app (or specific window if `window_id != 0`). |
| `0x33` | `APP_ACTION` | Mobile → Host | `pid: u32`, `action: u8` | `0=Minimize, 1=Hide, 2=Quit` (optional quick actions). |
| `0x34` | `APP_HANDOFF_REQ` | Source → Target | `json_len: u32`, `json: [u8; json_len]` | Cross-device drag handoff: requests Target to open `url` in matching `appKey`. |
| `0x35` | `APP_HANDOFF_RES` | Target → Source | `status: u8`, `msg_len: u16`, `msg: [u8]` | `status`: `0=Opened, 1=AppNotFound, 2=UrlUnavailable, 3=Error, 4=Pending` (waiting for the receiving user). |
| `0x36` | `STATS_REQ` | Peer → Peer | *(empty)* | Asks for the receiver's own usage counts, on an authenticated connection. |
| `0x37` | `STATS_RES` | Peer → Peer | `json_len: u32`, `json` | `device`, `total`, `buckets`, `values`, `values_ms`, `reset_ms`: numbers only. Older builds close the connection instead. |
| `0x38` | `TAB_PICKER` | Controller → Target | *(empty)* | The send-a-tab shortcut was pressed while controlling: the target opens its own picker. |
| `0x39` | `ROLE` | Peer → Peer | `share_only: u8` | The pairing now covers tabs and text only. Only narrowing is honoured; widening takes a new, approved pairing. |
| `0x3A` | `TEXT_SHARE` | Source → Target | `len: u32`, `text` (UTF-8, 16 KB at most) | Text to show the receiving user. Answered with `APP_HANDOFF_RES`. |
| `0x3B` | `TEXT_PICKER` | Controller → Target | *(empty)* | The send-text shortcut was pressed while controlling. |
| `0x3C` | `TAB_ANSWER` | Target → Source | `id: u64`, `opened: u8` | The user opened or ignored a tab that was answered with `Pending`. `id` matches `APP_HANDOFF_REQ`. Sent as its own authenticated connection and echoed back. |
| `0x3D` | `GAME_STATE` | Peer → Peer | `on: u8`, `rev: u64`, `len: u32`, `game: UTF-8` | The Game mode switch, its change count, and the game the sender is paused for (`len` 0 if none). Sent as its own authenticated connection and answered with the receiver's state. Ignored from devices that are not connected; handled while paused. Older builds close the connection and keep their own setting. |

### Controlled Device (Mobile ↔ Host)

| Opcode | Name | Direction | Payload Layout | Notes |
| :--- | :--- | :--- | :--- | :--- |
| `0x42` | `HOST_STATE` | Host → Mobile | `json_len: u32`, `json` (`name`, `os`, `remote`, `switchTo`) | Sent when the pointer moves to another device. |
| `0x43` | `SWITCH_DEVICE` | Mobile → Host | *(empty)* | Same as the switch shortcut. |

To mirror a peer, the mobile host uses separate authenticated peer connections for frame capture and pointer queries so image transfer does not delay control input. It sends `0x41` with the requested region and width; the peer answers with `0x40`. An empty frame (`len = 0`) means unchanged when it has a size, and unavailable when `width = 0`. Pointer requests use `0x46`, answered with `0x45` at up to 30 Hz.

While the host is controlling a peer, it forwards the phone's input and `0x30`–`0x33` app messages to that peer, which answers `APPS_LIST_REQ` on the same connection.

### 2.5 Live Screen Mirroring (Mobile ↔ Host)

| Opcode | Name | Direction | Payload Layout | Notes |
| :--- | :--- | :--- | :--- | :--- |
| `0x40` | `SCREEN_FRAME` | Host → Mobile | `width: u16`, `height: u16`, `len: u32`, `jpeg: [u8; len]`, `region` | JPEG for the requested `region`; `width`/`height` are the full screen dimensions. Empty JPEG means unchanged or unavailable when `width = 0`. |
| `0x41` | `MIRROR_STREAM_TOGGLE` | Mobile → Host | `enabled: u8`, `max_fps: u8`, `max_width: u16`, `region` | Starts/stops mirroring and requests the normalized screen crop and maximum output width. Current stream pacing is capped at 30 fps. |
| `0x45` | `POINTER` | Host → Mobile | `x: u16`, `y: u16`, `visible: u8` | Pointer position on the mirrored screen, sent apart from the frames, which omit it. |
| `0x46` | `POINTER_REQ` | Host → Peer | *(empty)* | Answered with `0x45`. |
| `0x47` | `FRAME_ACK` | Mobile → Host | *(empty)* | Sent after a frame is displayed or fails to decode. It releases a frame slot; the host normally waits for one of two slots, then resumes after a two-second timeout if acknowledgements stop. |

`region` is `x`, `y`, `w`, `h`, each `u16` in `0..65535` of the screen. The JPEG contains that crop scaled to `max_width` or less; `width` and `height` remain the full screen size so the client can place and map the crop. The pointer is not baked into the JPEG. Protocol version `4` added this region and `0x45`–`0x47`.

### 2.6 Peer Discovery & Pairing by Approval

| Opcode | Name | Direction | Payload Layout | Notes |
| :--- | :--- | :--- | :--- | :--- |
| `0x50` | `PAIR_HELLO` | Initiator → Host | `json_len: u32`, `json: [u8; json_len]` | `{ deviceName, hostOs, resolution, pin, requestApproval, shareOnly, remote }` over TCP `:7445`. `remote: true` asks to be a phone remote. With `requestApproval: false` it is only a probe. `pin` is unused (always empty), kept so older builds can answer probes. |
| `0x51` | `PAIR_ACK` | Host → Initiator | `json_len: u32`, `json: [u8; json_len]` | `{ accepted, deviceName, hostOs, resolution, message, secret?, protocol, shareOnly, remote }`. `remote` echoes the request; a phone does not ask for approval unless a probe echoed it. `secret` (256-bit key, hex) is present only when `accepted` is true. `protocol` is `2`; a lower or missing value is shown as "Update InputInSync". |

**There are no PINs.** With `requestApproval: true` the host shows its user **Approve / Deny** and holds the connection open for up to `60 s` before answering with `PAIR_ACK`. Requests are accepted only from private addresses (RFC 1918, link-local, loopback, Tailscale `100.64.0.0/10` and IPv6 unique-local); public addresses are refused without a prompt. One request can wait at a time, and closing the connection cancels it. The initiator prefers the device's Tailscale address. The key travels in `PAIR_ACK` unencrypted, so only Tailscale or a VPN protects it from someone on the same network.

### 2.7 Link State

| Opcode | Name | Payload Layout | Notes |
| :--- | :--- | :--- | :--- |
| `0x56` | `LINK_STATE` | `state: u8`, `edge: u8` | `state`: `0=Disconnected, 1=Connected, 2=Unpaired`. `edge` is where the receiver should place the sender (`0xFF` = unchanged). |

Connect, disconnect, edge flips and removal are sent as `LINK_STATE` over an authenticated connection; the receiver applies it and answers with `LINK_STATE`. A change made while the other device is offline is delivered when it returns (removal is only attempted once). A disconnected device answers `HEARTBEAT` with `LINK_STATE` and ignores control and clipboard messages. Connected links reconnect automatically.

### 2.8 Phone Remote Session (Android ↔ Host)

| Opcode | Name | Payload | Description |
| :--- | :--- | :--- | :--- |
| `0x57` | `REMOTE_SESSION` | *(empty)* | Sent after authentication with a phone's key. The connection then carries the messages of the Mobile Web Controller, framed as peer messages. Any other use of a phone's key closes the connection. |
| `0x58` | `HOST_ADDRESSES` | `json_len: u32`, `json: [u8; json_len]` | Host → phone: `["host:port", …]`, the selected network mode's addresses first. Sent at the start and when they change. |

The phone sends `HEARTBEAT` every 2 s and the host answers `HEARTBEAT_ACK`; 8 s of silence ends
the session and releases held mouse buttons. In a controller session `CLIPBOARD_TEXT` with
`fetch` set asks for the host's clipboard, without it writes it, both only with Clipboard Sync on.
`APP_HANDOFF_REQ` with `appKey: "default"` opens the link in the host's default browser.

### 2.9 Peer Stream Authentication

| Opcode | Name | Direction | Payload Layout | Notes |
| :--- | :--- | :--- | :--- | :--- |
| `0x52` | `AUTH_HELLO` | Initiator → Host | *none* | Asks for a challenge. |
| `0x53` | `AUTH_CHALLENGE` | Host → Initiator | `nonce: [u8; 32]` | Random per connection. |
| `0x54` | `AUTH_PROOF` | Initiator → Host | `nonce: [u8; 32]`, `mac: [u8; 32]` | `HMAC-SHA256(secret, "inputinsync-client" + host_nonce + initiator_nonce)`. |
| `0x55` | `AUTH_RESULT` | Host → Initiator | `accepted: u8`, `mac: [u8; 32]` | `HMAC-SHA256(secret, "inputinsync-server" + host_nonce + initiator_nonce)`, so the initiator also verifies the host. |

The HMAC key is the ASCII bytes of the hex `secret`. Only `PAIR_HELLO` is accepted without authentication; any other message from an unauthenticated connection closes it, as does a message sent after the peer has been removed. Frames are limited to 64 KiB until authentication succeeds. Traffic is authenticated at connection start but **not encrypted**: use a trusted LAN or Tailscale.

Peers paired by a build without authentication have no key and must be paired again. Both devices must run a build that supports these opcodes.

- **TCP KVM Peer Stream (`:7445`)**: Every `WireMessage` is framed with a `4-byte` little-endian `u32` payload length prefix before the `WireMessage` bytes.
- **UDP Discovery Beacon (`:7446`)**: Broadcasts JSON `{ device_name, host_os, resolution, kvm_port }` every `3 s` to `255.255.255.255:7446`, every active LAN IPv4 `/24` subnet broadcast (`a.b.c.255:7446`), and unicast to online Tailscale peers (`tailscale status --json`). Unpaired beacons expire after `15 s` of silence.
- **Network Search**: at launch, every `30 s`, on a transport tab switch and from **Search again** / **+ Add Device**, the app probes (`PAIR_HELLO`, `requestApproval: false`) every address in the `/24` of each LAN/VPN interface and every online Windows/macOS Tailscale device.
- **Two-way Discovery**: a device that probes this one from a private address is listed too, so one reachable direction is enough to see each other.
- **Manual Peer Probe**: Entering an IP or Tailscale hostname (`+ Add Device`) sends an identity `PAIR_HELLO` probe (empty `pin`) over TCP `:7445` (default port) and registers the peer only if a live `PAIR_ACK` returns.

#### `APP_HANDOFF_REQ` JSON Schema
```json
{
  "appKey": "chrome",
  "appName": "Google Chrome",
  "url": "https://www.google.com/",
  "openNewWindow": true,
  "id": 0
}
```
`APP_HANDOFF_REQ`, `TAB_ANSWER`, `TEXT_SHARE` and `ROLE` are accepted from a paired device that is **not** connected; the receiver's settings decide what happens to a tab or text. The receiver names the sender from its own pairing list.

A pairing is **control** or **share only**. `PAIR_HELLO` and `PAIR_ACK` carry `share_only` (default `false`). Before asking for a share-only pairing the requester probes and requires the flag to be echoed, because an older build would grant full control. A share-only peer is never connected, so every other message from it is refused.

`url` must be an `http` or `https` link without whitespace; the receiver rejects anything else with `APP_HANDOFF_RES(Error)`.

*Supported canonical `appKey` values: `chrome`, `edge`, `firefox`, `brave`, `arc`, `safari`, `opera`, `vivaldi` (extensible to non-browser deep-link apps).*

#### `APPS_LIST_RES` JSON Schema
```json
{
  "hostOs": "macos",
  "activePid": 4120,
  "apps": [
    {
      "pid": 4120,
      "name": "Visual Studio Code",
      "bundleOrExe": "com.microsoft.VSCode",
      "title": "ARCHITECTURE.md — inputinsync",
      "isActive": true,
      "isHidden": false,
      "iconPngBase64": "iVBORw0KGgo..."
    }
  ]
}
```
`isHidden` means hidden on macOS and minimised on Windows.

*Note: App icons (`32x32` or `48x48` PNG) are cached by `bundleOrExe` on the mobile client so subsequent focus updates only transmit lightweight metadata.*

---

## 3. Mobile Session & Pairing Flow

1. **Host** generates a 128-bit session token `T` and displays QR code encoding `https://<host>:<port>/?t=<T>`.
2. **Mobile Browser** loads the embedded SPA from `https://<host>:<port>/`.
3. **WebSocket Upgrade** at `wss://<host>:<port>/ws?t=<T>` establishes the control channel:
   - Host immediately pushes `APPS_LIST_RES` (`0x31`) and host metadata (`os`, `hostname`, `displaySize`).
   - Mobile starts in **Trackpad-Only Mode** (no video).
4. **Live Mirror Upgrade (Optional)**:
   - User taps **Mirror** in the mobile UI → sends `MIRROR_STREAM_TOGGLE` (`0x41`) over `/ws` → host captures and returns changed JPEG `SCREEN_FRAME` (`0x40`) messages, plus separate pointer updates (`0x45`).
   - The phone acknowledges a frame with `FRAME_ACK` (`0x47`) after display or decode failure. Leaving Mirror disables capture and releases the frame stream.
