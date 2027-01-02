//! Compact little-endian binary wire protocol for InputInSync.
//!
//! Shared across Desktop KVM (QUIC/TLS) and Mobile Web Controller (WebSocket/WebRTC).

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Screen edge where cursor handoff occurs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum ScreenEdge {
    Left = 0,
    Right = 1,
    Top = 2,
    Bottom = 3,
}

impl TryFrom<u8> for ScreenEdge {
    type Error = ProtocolError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::Left),
            1 => Ok(Self::Right),
            2 => Ok(Self::Top),
            3 => Ok(Self::Bottom),
            _ => Err(ProtocolError::InvalidEnumValue("ScreenEdge", value)),
        }
    }
}

/// Cross-device app handoff result status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum HandoffStatus {
    Opened = 0,
    AppNotFound = 1,
    UrlUnavailable = 2,
    Error = 3,
    /// Waiting for the receiving user to accept.
    Pending = 4,
}

impl TryFrom<u8> for HandoffStatus {
    type Error = ProtocolError;

    fn try_from(value: u8) -> Result<Self, ProtocolError> {
        match value {
            0 => Ok(Self::Opened),
            1 => Ok(Self::AppNotFound),
            2 => Ok(Self::UrlUnavailable),
            3 => Ok(Self::Error),
            4 => Ok(Self::Pending),
            _ => Err(ProtocolError::InvalidEnumValue("HandoffStatus", value)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveAppInfo {
    pub pid: u32,
    pub name: String,
    pub bundle_or_exe: String,
    pub title: String,
    pub is_active: bool,
    /// Hidden on macOS, minimised on Windows.
    #[serde(default)]
    pub is_hidden: bool,
    pub icon_png_base64: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppsListPayload {
    pub host_os: String,
    pub active_pid: u32,
    pub apps: Vec<ActiveAppInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SwitchTrigger {
    Disabled,
    MouseButton {
        button: u8,
        clicks: u8,
        modifiers: u8,
    },
    KeyCombo {
        hid_usage: u16,
        modifiers: u8,
        double_tap: bool,
    },
}

impl Default for SwitchTrigger {
    fn default() -> Self {
        Self::MouseButton {
            button: 2,
            clicks: 2,
            modifiers: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SwitchPreset {
    pub id: String,
    pub label: String,
    pub trigger: SwitchTrigger,
}

/// Curated cross-platform presets for fast screen switching.
pub fn default_switch_presets() -> Vec<SwitchPreset> {
    vec![
        SwitchPreset {
            id: "double_middle".into(),
            label: "Double Middle Click".into(),
            trigger: SwitchTrigger::MouseButton {
                button: 2,
                clicks: 2,
                modifiers: 0,
            },
        },
        SwitchPreset {
            id: "single_middle".into(),
            label: "Middle Click".into(),
            trigger: SwitchTrigger::MouseButton {
                button: 2,
                clicks: 1,
                modifiers: 0,
            },
        },
        SwitchPreset {
            id: "mod_middle".into(),
            label: "⌘ / Ctrl + Middle Click".into(),
            trigger: SwitchTrigger::MouseButton {
                button: 2,
                clicks: 1,
                modifiers: 8,
            },
        },
        SwitchPreset {
            id: "side_back".into(),
            label: "Side Button 4 (Back)".into(),
            trigger: SwitchTrigger::MouseButton {
                button: 3,
                clicks: 1,
                modifiers: 0,
            },
        },
        SwitchPreset {
            id: "side_forward".into(),
            label: "Side Button 5 (Forward)".into(),
            trigger: SwitchTrigger::MouseButton {
                button: 4,
                clicks: 1,
                modifiers: 0,
            },
        },
        SwitchPreset {
            id: "ctrl_alt_s".into(),
            label: "Ctrl + Alt + S".into(),
            trigger: SwitchTrigger::KeyCombo {
                hid_usage: 0x16,
                modifiers: 1 | 4,
                double_tap: false,
            },
        },
        SwitchPreset {
            id: "double_alt".into(),
            label: "Double-Tap Option / Alt".into(),
            trigger: SwitchTrigger::KeyCombo {
                hid_usage: 0,
                modifiers: 4,
                double_tap: true,
            },
        },
        SwitchPreset {
            id: "disabled".into(),
            label: "Disabled (Edge Only)".into(),
            trigger: SwitchTrigger::Disabled,
        },
    ]
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppHandoffRequest {
    pub app_key: String,
    pub app_name: String,
    pub url: String,
    pub open_new_window: bool,
    /// Lets the receiver report a later answer; `0` asks for none.
    #[serde(default)]
    pub id: u64,
}

#[derive(Debug, Error)]
pub enum ProtocolError {
    #[error("empty frame")]
    EmptyFrame,
    #[error("unknown opcode: 0x{0:02x}")]
    UnknownOpcode(u8),
    #[error("truncated frame for opcode 0x{0:02x}")]
    Truncated(u8),
    #[error("invalid {0} value: {1}")]
    InvalidEnumValue(&'static str, u8),
    #[error("invalid utf-8: {0}")]
    Utf8(#[from] std::string::FromUtf8Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairHelloPayload {
    pub device_name: String,
    pub host_os: String,
    pub resolution: String,
    /// Unused since protocol 2; kept so that older builds can read probes.
    #[serde(default)]
    pub pin: String,
    /// Ask the host's user to approve pairing. Without it this is only a probe.
    #[serde(default)]
    pub request_approval: bool,
    /// Pair for sending tabs and text only, never for control.
    #[serde(default)]
    pub share_only: bool,
    /// Pair as a phone remote: it drives this device and is never a KVM peer.
    #[serde(default)]
    pub remote: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairAckPayload {
    pub accepted: bool,
    pub device_name: String,
    pub host_os: String,
    pub resolution: String,
    pub message: String,
    /// Shared key for later authentication, sent only when pairing succeeds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<String>,
    /// The sender's [`PROTOCOL_VERSION`]; `0` for older builds.
    #[serde(default)]
    pub protocol: u16,
    /// Repeats `PairHelloPayload::share_only`; older builds leave it unset.
    #[serde(default)]
    pub share_only: bool,
    /// Repeats `PairHelloPayload::remote`; older builds leave it unset.
    #[serde(default)]
    pub remote: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostStatePayload {
    /// Name and system of the device that receives the input.
    pub name: String,
    pub os: String,
    /// True while that is not the device serving the mobile controller.
    pub remote: bool,
    /// The device a switch would move to, if one is connected.
    pub switch_to: Option<String>,
}

/// A part of a screen, in `0..=65535` of its width and height.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ScreenRegion {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
}

impl ScreenRegion {
    pub const FULL: Self = Self {
        x: 0,
        y: 0,
        w: u16::MAX,
        h: u16::MAX,
    };

    /// `(x, y, width, height)` within a picture of this size; never empty.
    pub fn pixels(&self, width: usize, height: usize) -> (usize, usize, usize, usize) {
        let along = |start: u16, size: u16, total: usize| {
            let max = usize::from(u16::MAX);
            let first = (usize::from(start) * total / max).min(total.saturating_sub(1));
            let length = (usize::from(size) * total).div_ceil(max);
            (first, length.clamp(1, total - first))
        };
        let (x, w) = along(self.x, self.w, width);
        let (y, h) = along(self.y, self.h, height);
        (x, y, w, h)
    }

    fn write(&self, buf: &mut Vec<u8>) {
        for value in [self.x, self.y, self.w, self.h] {
            buf.extend_from_slice(&value.to_le_bytes());
        }
    }

    /// Messages from older builds end before the region.
    fn read(bytes: &[u8]) -> Self {
        let Some(b) = bytes.get(..8) else {
            return Self::FULL;
        };
        let at = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
        Self {
            x: at(0),
            y: at(2),
            w: at(4),
            h: at(6),
        }
    }
}

/// Raised when devices of different builds can no longer work together.
pub const PROTOCOL_VERSION: u16 = 5;

/// Wire protocol message variants (`0x01`–`0x58`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WireMessage {
    MouseMoveRel {
        dx: i16,
        dy: i16,
    },
    MouseMoveAbs {
        x_norm: u16,
        y_norm: u16,
    },
    MouseDown {
        button: u8,
    },
    MouseUp {
        button: u8,
    },
    Wheel {
        dx: i16,
        dy: i16,
        flags: u8,
    },
    KeyDown {
        hid_usage: u16,
        modifiers: u8,
    },
    KeyUp {
        hid_usage: u16,
        modifiers: u8,
    },
    TextInput {
        text: String,
    },
    Magnify {
        delta: i16,
    },

    EdgeEnter {
        edge: ScreenEdge,
        pos_norm: u16,
        seq: u32,
    },
    EdgeLeave {
        seq: u32,
        /// Where along the edge the pointer crossed back.
        pos_norm: u16,
    },
    /// Jumps to the controlled device without crossing an edge.
    PointerEnter {
        /// The edge that leads back to the controller.
        edge: ScreenEdge,
        /// Position within the screen the pointer was on.
        x_norm: u16,
        y_norm: u16,
        seq: u32,
    },
    /// Where the pointer was when the controller released this device.
    PointerAt {
        seq: u32,
        x_norm: u16,
        y_norm: u16,
    },
    Heartbeat {
        ts_ms: u64,
    },
    ReleaseAll,
    HeartbeatAck {
        ts_ms: u64,
    },

    ClipboardText {
        fetch: bool,
        text: String,
    },
    ClipboardImage {
        mime: String,
        bytes: Vec<u8>,
    },

    AppsListReq,
    AppsListRes(AppsListPayload),
    AppActivate {
        pid: u32,
        window_id: u64,
    },
    AppAction {
        pid: u32,
        action: u8,
    },
    /// Which device the mobile controller is driving.
    HostState(HostStatePayload),
    /// The mobile controller asks to move to the other device, or back.
    SwitchDevice,
    /// Where the pointer is on the mirrored screen, in `0..=65535`.
    Pointer {
        x: u16,
        y: u16,
        visible: bool,
    },
    PointerReq,
    /// The viewer has drawn a frame and can take another.
    FrameAck,
    /// This device's own input was used while the pointer was on the receiver,
    /// which should now send its input here.
    Claim,
    /// Starts controlling a device that claimed input, leaving its pointer where
    /// it is. `edge` is the receiver's edge that leads back.
    Attach {
        edge: ScreenEdge,
        seq: u32,
    },
    /// Asks a paired device for its own usage counts.
    StatsReq,
    StatsRes {
        json: String,
    },
    AppHandoffReq(AppHandoffRequest),
    /// Keeps Game mode the same on paired computers. Answered in kind.
    GameState {
        /// The Game mode switch.
        on: bool,
        /// Counts changes to the switch, so that the newest one wins.
        rev: u64,
        /// The game the sender itself is paused for.
        game: Option<String>,
    },
    /// The controller pressed the send-a-tab shortcut: act on it here.
    TabPicker,
    /// What became of a tab that was answered with `Pending`.
    TabAnswer {
        id: u64,
        opened: bool,
    },
    /// The same, for the send-text shortcut.
    TextPicker,
    /// Text for the receiving user to read and copy. Answered by `AppHandoffRes`.
    TextShare {
        text: String,
    },
    /// A device changed what the pairing allows. Only narrowing is honoured.
    Role {
        share_only: bool,
    },
    AppHandoffRes {
        status: HandoffStatus,
        message: String,
    },
    ScreenFrame {
        width: u16,
        height: u16,
        jpeg_bytes: Vec<u8>,
        region: ScreenRegion,
    },
    MirrorStreamToggle {
        enabled: bool,
        max_fps: u8,
        max_width: u16,
        region: ScreenRegion,
    },
    PairHello(PairHelloPayload),
    PairAck(PairAckPayload),
    AuthHello,
    AuthChallenge {
        nonce: [u8; 32],
    },
    AuthProof {
        nonce: [u8; 32],
        mac: [u8; 32],
    },
    AuthResult {
        accepted: bool,
        mac: [u8; 32],
    },
    /// Turns an authenticated phone connection into a remote-control session.
    RemoteSession,
    /// Where a phone can reach this computer, best first, as `host:port`.
    HostAddresses {
        addresses: Vec<String>,
    },
    /// Keeps both ends of a pairing in the same state.
    LinkState {
        state: LinkStatus,
        /// Where the receiver should place the sender, if the layout changed.
        edge: Option<ScreenEdge>,
    },
}

/// What a paired device wants the link to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum LinkStatus {
    Disconnected = 0,
    Connected = 1,
    Unpaired = 2,
}

impl WireMessage {
    /// Encodes the message into a little-endian binary frame.
    pub fn encode(&self) -> Result<Vec<u8>, ProtocolError> {
        let mut buf = Vec::with_capacity(32);
        match self {
            Self::MouseMoveRel { dx, dy } => {
                buf.push(0x01);
                buf.extend_from_slice(&dx.to_le_bytes());
                buf.extend_from_slice(&dy.to_le_bytes());
            }
            Self::MouseMoveAbs { x_norm, y_norm } => {
                buf.push(0x02);
                buf.extend_from_slice(&x_norm.to_le_bytes());
                buf.extend_from_slice(&y_norm.to_le_bytes());
            }
            Self::MouseDown { button } => buf.extend_from_slice(&[0x03, *button]),
            Self::MouseUp { button } => buf.extend_from_slice(&[0x04, *button]),
            Self::Wheel { dx, dy, flags } => {
                buf.push(0x05);
                buf.extend_from_slice(&dx.to_le_bytes());
                buf.extend_from_slice(&dy.to_le_bytes());
                buf.push(*flags);
            }
            Self::KeyDown {
                hid_usage,
                modifiers,
            } => {
                buf.push(0x06);
                buf.extend_from_slice(&hid_usage.to_le_bytes());
                buf.push(*modifiers);
            }
            Self::KeyUp {
                hid_usage,
                modifiers,
            } => {
                buf.push(0x07);
                buf.extend_from_slice(&hid_usage.to_le_bytes());
                buf.push(*modifiers);
            }
            Self::TextInput { text } => {
                buf.push(0x08);
                let bytes = text.as_bytes();
                buf.extend_from_slice(&(bytes.len() as u16).to_le_bytes());
                buf.extend_from_slice(bytes);
            }
            Self::Magnify { delta } => {
                buf.push(0x09);
                buf.extend_from_slice(&delta.to_le_bytes());
            }
            Self::EdgeEnter {
                edge,
                pos_norm,
                seq,
            } => {
                buf.push(0x10);
                buf.push(*edge as u8);
                buf.extend_from_slice(&pos_norm.to_le_bytes());
                buf.extend_from_slice(&seq.to_le_bytes());
            }
            Self::EdgeLeave { seq, pos_norm } => {
                buf.push(0x11);
                buf.extend_from_slice(&seq.to_le_bytes());
                buf.extend_from_slice(&pos_norm.to_le_bytes());
            }
            Self::PointerEnter {
                edge,
                x_norm,
                y_norm,
                seq,
            } => {
                buf.push(0x15);
                buf.push(*edge as u8);
                buf.extend_from_slice(&x_norm.to_le_bytes());
                buf.extend_from_slice(&y_norm.to_le_bytes());
                buf.extend_from_slice(&seq.to_le_bytes());
            }
            Self::PointerAt {
                seq,
                x_norm,
                y_norm,
            } => {
                buf.push(0x16);
                buf.extend_from_slice(&seq.to_le_bytes());
                buf.extend_from_slice(&x_norm.to_le_bytes());
                buf.extend_from_slice(&y_norm.to_le_bytes());
            }
            Self::Heartbeat { ts_ms } => {
                buf.push(0x12);
                buf.extend_from_slice(&ts_ms.to_le_bytes());
            }
            Self::ReleaseAll => buf.push(0x13),
            Self::HeartbeatAck { ts_ms } => {
                buf.push(0x14);
                buf.extend_from_slice(&ts_ms.to_le_bytes());
            }
            Self::ClipboardText { fetch, text } => {
                buf.push(0x20);
                buf.push(u8::from(*fetch));
                let bytes = text.as_bytes();
                buf.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
                buf.extend_from_slice(bytes);
            }
            Self::ClipboardImage { mime, bytes } => {
                buf.push(0x21);
                let mime_b = mime.as_bytes();
                buf.push(mime_b.len() as u8);
                buf.extend_from_slice(mime_b);
                buf.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
                buf.extend_from_slice(bytes);
            }
            Self::AppsListReq => buf.push(0x30),
            Self::AppsListRes(payload) => {
                buf.push(0x31);
                let json = serde_json::to_vec(payload)?;
                buf.extend_from_slice(&(json.len() as u32).to_le_bytes());
                buf.extend_from_slice(&json);
            }
            Self::HostState(payload) => {
                buf.push(0x42);
                let json = serde_json::to_vec(payload)?;
                buf.extend_from_slice(&(json.len() as u32).to_le_bytes());
                buf.extend_from_slice(&json);
            }
            Self::StatsReq => buf.push(0x36),
            Self::StatsRes { json } => {
                buf.push(0x37);
                buf.extend_from_slice(&(json.len() as u32).to_le_bytes());
                buf.extend_from_slice(json.as_bytes());
            }
            Self::Claim => buf.push(0x17),
            Self::Attach { edge, seq } => {
                buf.push(0x18);
                buf.push(*edge as u8);
                buf.extend_from_slice(&seq.to_le_bytes());
            }
            Self::SwitchDevice => buf.push(0x43),
            Self::Pointer { x, y, visible } => {
                buf.push(0x45);
                buf.extend_from_slice(&x.to_le_bytes());
                buf.extend_from_slice(&y.to_le_bytes());
                buf.push(u8::from(*visible));
            }
            Self::PointerReq => buf.push(0x46),
            Self::FrameAck => buf.push(0x47),
            Self::AppActivate { pid, window_id } => {
                buf.push(0x32);
                buf.extend_from_slice(&pid.to_le_bytes());
                buf.extend_from_slice(&window_id.to_le_bytes());
            }
            Self::AppAction { pid, action } => {
                buf.push(0x33);
                buf.extend_from_slice(&pid.to_le_bytes());
                buf.push(*action);
            }
            Self::TabPicker => buf.push(0x38),
            Self::GameState { on, rev, game } => {
                buf.extend_from_slice(&[0x3D, u8::from(*on)]);
                buf.extend_from_slice(&rev.to_le_bytes());
                let game = game.as_deref().unwrap_or_default();
                buf.extend_from_slice(&(game.len() as u32).to_le_bytes());
                buf.extend_from_slice(game.as_bytes());
            }
            Self::Role { share_only } => buf.extend_from_slice(&[0x39, u8::from(*share_only)]),
            Self::TextShare { text } => {
                buf.push(0x3A);
                buf.extend_from_slice(&(text.len() as u32).to_le_bytes());
                buf.extend_from_slice(text.as_bytes());
            }
            Self::TextPicker => buf.push(0x3B),
            Self::TabAnswer { id, opened } => {
                buf.push(0x3C);
                buf.extend_from_slice(&id.to_le_bytes());
                buf.push(u8::from(*opened));
            }
            Self::AppHandoffReq(req) => {
                buf.push(0x34);
                let json = serde_json::to_vec(req)?;
                buf.extend_from_slice(&(json.len() as u32).to_le_bytes());
                buf.extend_from_slice(&json);
            }
            Self::AppHandoffRes { status, message } => {
                buf.push(0x35);
                buf.push(*status as u8);
                let bytes = message.as_bytes();
                buf.extend_from_slice(&(bytes.len() as u16).to_le_bytes());
                buf.extend_from_slice(bytes);
            }
            Self::ScreenFrame {
                width,
                height,
                jpeg_bytes,
                region,
            } => {
                buf.push(0x40);
                buf.extend_from_slice(&width.to_le_bytes());
                buf.extend_from_slice(&height.to_le_bytes());
                buf.extend_from_slice(&(jpeg_bytes.len() as u32).to_le_bytes());
                buf.extend_from_slice(jpeg_bytes);
                region.write(&mut buf);
            }
            Self::MirrorStreamToggle {
                enabled,
                max_fps,
                max_width,
                region,
            } => {
                buf.push(0x41);
                buf.push(u8::from(*enabled));
                buf.push(*max_fps);
                buf.extend_from_slice(&max_width.to_le_bytes());
                region.write(&mut buf);
            }
            Self::PairHello(payload) => {
                buf.push(0x50);
                let json = serde_json::to_vec(payload)?;
                buf.extend_from_slice(&(json.len() as u32).to_le_bytes());
                buf.extend_from_slice(&json);
            }
            Self::PairAck(payload) => {
                buf.push(0x51);
                let json = serde_json::to_vec(payload)?;
                buf.extend_from_slice(&(json.len() as u32).to_le_bytes());
                buf.extend_from_slice(&json);
            }
            Self::AuthHello => buf.push(0x52),
            Self::RemoteSession => buf.push(0x57),
            Self::HostAddresses { addresses } => {
                buf.push(0x58);
                let json = serde_json::to_vec(addresses)?;
                buf.extend_from_slice(&(json.len() as u32).to_le_bytes());
                buf.extend_from_slice(&json);
            }
            Self::AuthChallenge { nonce } => {
                buf.push(0x53);
                buf.extend_from_slice(nonce);
            }
            Self::AuthProof { nonce, mac } => {
                buf.push(0x54);
                buf.extend_from_slice(nonce);
                buf.extend_from_slice(mac);
            }
            Self::AuthResult { accepted, mac } => {
                buf.push(0x55);
                buf.push(u8::from(*accepted));
                buf.extend_from_slice(mac);
            }
            Self::LinkState { state, edge } => {
                buf.extend_from_slice(&[0x56, *state as u8, edge.map_or(0xFF, |e| e as u8)]);
            }
        }
        Ok(buf)
    }

    /// Decodes a little-endian binary frame into a `WireMessage`.
    pub fn decode(data: &[u8]) -> Result<Self, ProtocolError> {
        let Some(&op) = data.first() else {
            return Err(ProtocolError::EmptyFrame);
        };
        let p = &data[1..];
        match op {
            0x01 => {
                if p.len() < 4 {
                    return Err(ProtocolError::Truncated(op));
                }
                Ok(Self::MouseMoveRel {
                    dx: i16::from_le_bytes([p[0], p[1]]),
                    dy: i16::from_le_bytes([p[2], p[3]]),
                })
            }
            0x02 => {
                if p.len() < 4 {
                    return Err(ProtocolError::Truncated(op));
                }
                Ok(Self::MouseMoveAbs {
                    x_norm: u16::from_le_bytes([p[0], p[1]]),
                    y_norm: u16::from_le_bytes([p[2], p[3]]),
                })
            }
            0x03 => {
                if p.is_empty() {
                    return Err(ProtocolError::Truncated(op));
                }
                Ok(Self::MouseDown { button: p[0] })
            }
            0x04 => {
                if p.is_empty() {
                    return Err(ProtocolError::Truncated(op));
                }
                Ok(Self::MouseUp { button: p[0] })
            }
            0x05 => {
                if p.len() < 5 {
                    return Err(ProtocolError::Truncated(op));
                }
                Ok(Self::Wheel {
                    dx: i16::from_le_bytes([p[0], p[1]]),
                    dy: i16::from_le_bytes([p[2], p[3]]),
                    flags: p[4],
                })
            }
            0x06 => {
                if p.len() < 3 {
                    return Err(ProtocolError::Truncated(op));
                }
                Ok(Self::KeyDown {
                    hid_usage: u16::from_le_bytes([p[0], p[1]]),
                    modifiers: p[2],
                })
            }
            0x07 => {
                if p.len() < 3 {
                    return Err(ProtocolError::Truncated(op));
                }
                Ok(Self::KeyUp {
                    hid_usage: u16::from_le_bytes([p[0], p[1]]),
                    modifiers: p[2],
                })
            }
            0x08 => {
                if p.len() < 2 {
                    return Err(ProtocolError::Truncated(op));
                }
                let len = u16::from_le_bytes([p[0], p[1]]) as usize;
                if p.len() < 2 + len {
                    return Err(ProtocolError::Truncated(op));
                }
                Ok(Self::TextInput {
                    text: String::from_utf8(p[2..2 + len].to_vec())?,
                })
            }
            0x09 => {
                if p.len() < 2 {
                    return Err(ProtocolError::Truncated(op));
                }
                Ok(Self::Magnify {
                    delta: i16::from_le_bytes([p[0], p[1]]),
                })
            }
            0x10 => {
                if p.len() < 7 {
                    return Err(ProtocolError::Truncated(op));
                }
                Ok(Self::EdgeEnter {
                    edge: ScreenEdge::try_from(p[0])?,
                    pos_norm: u16::from_le_bytes([p[1], p[2]]),
                    seq: u32::from_le_bytes([p[3], p[4], p[5], p[6]]),
                })
            }
            0x11 => {
                if p.len() < 6 {
                    return Err(ProtocolError::Truncated(op));
                }
                Ok(Self::EdgeLeave {
                    seq: u32::from_le_bytes([p[0], p[1], p[2], p[3]]),
                    pos_norm: u16::from_le_bytes([p[4], p[5]]),
                })
            }
            0x12 => {
                if p.len() < 8 {
                    return Err(ProtocolError::Truncated(op));
                }
                Ok(Self::Heartbeat {
                    ts_ms: u64::from_le_bytes(p[..8].try_into().unwrap()),
                })
            }
            0x13 => Ok(Self::ReleaseAll),
            0x14 => {
                if p.len() < 8 {
                    return Err(ProtocolError::Truncated(op));
                }
                Ok(Self::HeartbeatAck {
                    ts_ms: u64::from_le_bytes(p[..8].try_into().unwrap()),
                })
            }
            0x15 => {
                if p.len() < 9 {
                    return Err(ProtocolError::Truncated(op));
                }
                Ok(Self::PointerEnter {
                    edge: ScreenEdge::try_from(p[0])?,
                    x_norm: u16::from_le_bytes([p[1], p[2]]),
                    y_norm: u16::from_le_bytes([p[3], p[4]]),
                    seq: u32::from_le_bytes([p[5], p[6], p[7], p[8]]),
                })
            }
            0x16 => {
                if p.len() < 8 {
                    return Err(ProtocolError::Truncated(op));
                }
                Ok(Self::PointerAt {
                    seq: u32::from_le_bytes([p[0], p[1], p[2], p[3]]),
                    x_norm: u16::from_le_bytes([p[4], p[5]]),
                    y_norm: u16::from_le_bytes([p[6], p[7]]),
                })
            }
            0x20 => {
                if p.len() < 5 {
                    return Err(ProtocolError::Truncated(op));
                }
                let fetch = (p[0] & 1) != 0;
                let len = u32::from_le_bytes([p[1], p[2], p[3], p[4]]) as usize;
                if p.len() < 5 + len {
                    return Err(ProtocolError::Truncated(op));
                }
                Ok(Self::ClipboardText {
                    fetch,
                    text: String::from_utf8(p[5..5 + len].to_vec())?,
                })
            }
            0x21 => {
                if p.is_empty() {
                    return Err(ProtocolError::Truncated(op));
                }
                let mime_len = p[0] as usize;
                if p.len() < 1 + mime_len + 4 {
                    return Err(ProtocolError::Truncated(op));
                }
                let mime = String::from_utf8(p[1..1 + mime_len].to_vec())?;
                let len_off = 1 + mime_len;
                let len = u32::from_le_bytes(p[len_off..len_off + 4].try_into().unwrap()) as usize;
                let data_off = len_off + 4;
                if p.len() < data_off + len {
                    return Err(ProtocolError::Truncated(op));
                }
                Ok(Self::ClipboardImage {
                    mime,
                    bytes: p[data_off..data_off + len].to_vec(),
                })
            }
            0x30 => Ok(Self::AppsListReq),
            0x31 => {
                if p.len() < 4 {
                    return Err(ProtocolError::Truncated(op));
                }
                let len = u32::from_le_bytes([p[0], p[1], p[2], p[3]]) as usize;
                if p.len() < 4 + len {
                    return Err(ProtocolError::Truncated(op));
                }
                Ok(Self::AppsListRes(serde_json::from_slice(&p[4..4 + len])?))
            }
            0x42 => {
                let json = p
                    .get(..4)
                    .map(|len| u32::from_le_bytes(len.try_into().unwrap()) as usize)
                    .and_then(|len| p[4..].get(..len))
                    .ok_or(ProtocolError::Truncated(op))?;
                Ok(Self::HostState(serde_json::from_slice(json)?))
            }
            0x36 => Ok(Self::StatsReq),
            0x38 => Ok(Self::TabPicker),
            0x39 => Ok(Self::Role {
                share_only: *p.first().ok_or(ProtocolError::Truncated(op))? != 0,
            }),
            0x3A => {
                let text = p
                    .get(..4)
                    .map(|len| u32::from_le_bytes([len[0], len[1], len[2], len[3]]) as usize)
                    .and_then(|len| p[4..].get(..len))
                    .ok_or(ProtocolError::Truncated(op))?;
                Ok(Self::TextShare {
                    text: String::from_utf8(text.to_vec())?,
                })
            }
            0x3B => Ok(Self::TextPicker),
            0x3D => {
                let head: [u8; 13] = p
                    .get(..13)
                    .and_then(|b| b.try_into().ok())
                    .ok_or(ProtocolError::Truncated(op))?;
                let mut rev = [0; 8];
                rev.copy_from_slice(&head[1..9]);
                let len = u32::from_le_bytes([head[9], head[10], head[11], head[12]]) as usize;
                let game = p[13..].get(..len).ok_or(ProtocolError::Truncated(op))?;
                let game = String::from_utf8(game.to_vec())?;
                Ok(Self::GameState {
                    on: head[0] != 0,
                    rev: u64::from_le_bytes(rev),
                    game: Some(game).filter(|g| !g.is_empty()),
                })
            }
            0x57 => Ok(Self::RemoteSession),
            0x58 => {
                let json = p
                    .get(..4)
                    .map(|len| u32::from_le_bytes([len[0], len[1], len[2], len[3]]) as usize)
                    .and_then(|len| p[4..].get(..len))
                    .ok_or(ProtocolError::Truncated(op))?;
                Ok(Self::HostAddresses {
                    addresses: serde_json::from_slice(json)?,
                })
            }
            0x3C => {
                let bytes: [u8; 9] = p
                    .get(..9)
                    .and_then(|b| b.try_into().ok())
                    .ok_or(ProtocolError::Truncated(op))?;
                let mut id = [0; 8];
                id.copy_from_slice(&bytes[..8]);
                Ok(Self::TabAnswer {
                    id: u64::from_le_bytes(id),
                    opened: bytes[8] != 0,
                })
            }
            0x37 => {
                let json = p
                    .get(..4)
                    .map(|len| u32::from_le_bytes([len[0], len[1], len[2], len[3]]) as usize)
                    .and_then(|len| p[4..].get(..len))
                    .ok_or(ProtocolError::Truncated(op))?;
                Ok(Self::StatsRes {
                    json: String::from_utf8_lossy(json).into_owned(),
                })
            }
            0x17 => Ok(Self::Claim),
            0x18 => {
                if p.len() < 5 {
                    return Err(ProtocolError::Truncated(op));
                }
                Ok(Self::Attach {
                    edge: ScreenEdge::try_from(p[0])?,
                    seq: u32::from_le_bytes([p[1], p[2], p[3], p[4]]),
                })
            }
            0x43 => Ok(Self::SwitchDevice),
            0x45 => {
                if p.len() < 5 {
                    return Err(ProtocolError::Truncated(op));
                }
                Ok(Self::Pointer {
                    x: u16::from_le_bytes([p[0], p[1]]),
                    y: u16::from_le_bytes([p[2], p[3]]),
                    visible: p[4] != 0,
                })
            }
            0x46 => Ok(Self::PointerReq),
            0x47 => Ok(Self::FrameAck),
            0x32 => {
                if p.len() < 12 {
                    return Err(ProtocolError::Truncated(op));
                }
                Ok(Self::AppActivate {
                    pid: u32::from_le_bytes([p[0], p[1], p[2], p[3]]),
                    window_id: u64::from_le_bytes(p[4..12].try_into().unwrap()),
                })
            }
            0x33 => {
                if p.len() < 5 {
                    return Err(ProtocolError::Truncated(op));
                }
                Ok(Self::AppAction {
                    pid: u32::from_le_bytes([p[0], p[1], p[2], p[3]]),
                    action: p[4],
                })
            }
            0x34 => {
                if p.len() < 4 {
                    return Err(ProtocolError::Truncated(op));
                }
                let len = u32::from_le_bytes([p[0], p[1], p[2], p[3]]) as usize;
                if p.len() < 4 + len {
                    return Err(ProtocolError::Truncated(op));
                }
                Ok(Self::AppHandoffReq(serde_json::from_slice(&p[4..4 + len])?))
            }
            0x35 => {
                if p.len() < 3 {
                    return Err(ProtocolError::Truncated(op));
                }
                let status = HandoffStatus::try_from(p[0])?;
                let len = u16::from_le_bytes([p[1], p[2]]) as usize;
                if p.len() < 3 + len {
                    return Err(ProtocolError::Truncated(op));
                }
                Ok(Self::AppHandoffRes {
                    status,
                    message: String::from_utf8(p[3..3 + len].to_vec())?,
                })
            }
            0x40 => {
                if p.len() < 8 {
                    return Err(ProtocolError::Truncated(op));
                }
                let width = u16::from_le_bytes([p[0], p[1]]);
                let height = u16::from_le_bytes([p[2], p[3]]);
                let len = u32::from_le_bytes([p[4], p[5], p[6], p[7]]) as usize;
                if p.len() < 8 + len {
                    return Err(ProtocolError::Truncated(op));
                }
                Ok(Self::ScreenFrame {
                    width,
                    height,
                    jpeg_bytes: p[8..8 + len].to_vec(),
                    region: ScreenRegion::read(&p[8 + len..]),
                })
            }
            0x41 => {
                if p.len() < 4 {
                    return Err(ProtocolError::Truncated(op));
                }
                Ok(Self::MirrorStreamToggle {
                    enabled: p[0] != 0,
                    max_fps: p[1],
                    max_width: u16::from_le_bytes([p[2], p[3]]),
                    region: ScreenRegion::read(&p[4..]),
                })
            }
            0x50 => {
                if p.len() < 4 {
                    return Err(ProtocolError::Truncated(op));
                }
                let len = u32::from_le_bytes([p[0], p[1], p[2], p[3]]) as usize;
                if p.len() < 4 + len {
                    return Err(ProtocolError::Truncated(op));
                }
                Ok(Self::PairHello(serde_json::from_slice(&p[4..4 + len])?))
            }
            0x51 => {
                if p.len() < 4 {
                    return Err(ProtocolError::Truncated(op));
                }
                let len = u32::from_le_bytes([p[0], p[1], p[2], p[3]]) as usize;
                if p.len() < 4 + len {
                    return Err(ProtocolError::Truncated(op));
                }
                Ok(Self::PairAck(serde_json::from_slice(&p[4..4 + len])?))
            }
            0x52 => Ok(Self::AuthHello),
            0x53 => Ok(Self::AuthChallenge {
                nonce: array32(p, 0, op)?,
            }),
            0x54 => Ok(Self::AuthProof {
                nonce: array32(p, 0, op)?,
                mac: array32(p, 32, op)?,
            }),
            0x55 => Ok(Self::AuthResult {
                mac: array32(p, 1, op)?,
                accepted: p[0] != 0,
            }),
            0x56 => {
                if p.len() < 2 {
                    return Err(ProtocolError::Truncated(op));
                }
                let state = match p[0] {
                    0 => LinkStatus::Disconnected,
                    1 => LinkStatus::Connected,
                    2 => LinkStatus::Unpaired,
                    other => return Err(ProtocolError::InvalidEnumValue("LinkStatus", other)),
                };
                let edge = match p[1] {
                    0xFF => None,
                    value => Some(ScreenEdge::try_from(value)?),
                };
                Ok(Self::LinkState { state, edge })
            }
            _ => Err(ProtocolError::UnknownOpcode(op)),
        }
    }
}

fn array32(payload: &[u8], offset: usize, op: u8) -> Result<[u8; 32], ProtocolError> {
    payload
        .get(offset..offset + 32)
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or(ProtocolError::Truncated(op))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switching_messages_round_trip() {
        for msg in [
            WireMessage::Claim,
            WireMessage::StatsReq,
            WireMessage::TabPicker,
            WireMessage::TextPicker,
            WireMessage::TabAnswer {
                id: 7,
                opened: true,
            },
            WireMessage::TextShare {
                text: "h\u{e9}llo".into(),
            },
            WireMessage::Role { share_only: true },
            WireMessage::GameState {
                on: true,
                rev: 3,
                game: None,
            },
            WireMessage::GameState {
                on: false,
                rev: u64::MAX,
                game: Some("Caf\u{e9} Racer".into()),
            },
            WireMessage::StatsRes { json: "{}".into() },
            WireMessage::Attach {
                edge: ScreenEdge::Right,
                seq: 9,
            },
        ] {
            assert_eq!(WireMessage::decode(&msg.encode().unwrap()).unwrap(), msg);
        }
    }

    #[test]
    fn mirror_messages_carry_a_region_and_accept_its_absence() {
        let region = ScreenRegion {
            x: 100,
            y: 200,
            w: 300,
            h: 400,
        };
        for msg in [
            WireMessage::ScreenFrame {
                width: 1470,
                height: 956,
                jpeg_bytes: vec![1, 2, 3],
                region,
            },
            WireMessage::MirrorStreamToggle {
                enabled: true,
                max_fps: 30,
                max_width: 960,
                region,
            },
            WireMessage::Pointer {
                x: 7,
                y: 9,
                visible: true,
            },
            WireMessage::PointerReq,
            WireMessage::FrameAck,
        ] {
            assert_eq!(WireMessage::decode(&msg.encode().unwrap()).unwrap(), msg);
        }
        let old = WireMessage::decode(&[0x41, 1, 15, 0xC0, 0x03]).unwrap();
        assert!(matches!(
            old,
            WireMessage::MirrorStreamToggle {
                region: ScreenRegion::FULL,
                ..
            }
        ));
    }

    #[test]
    fn roundtrip_mouse_and_edge() {
        let msgs = vec![
            WireMessage::MouseMoveRel { dx: -12, dy: 48 },
            WireMessage::EdgeEnter {
                edge: ScreenEdge::Right,
                pos_norm: 32768,
                seq: 99,
            },
            WireMessage::AppHandoffReq(AppHandoffRequest {
                app_key: "chrome".into(),
                app_name: "Google Chrome".into(),
                url: "https://www.google.com/".into(),
                open_new_window: true,
                id: 0,
            }),
            WireMessage::AppHandoffRes {
                status: HandoffStatus::AppNotFound,
                message: "Google Chrome was not found on this device".into(),
            },
            WireMessage::HeartbeatAck { ts_ms: 1734900000 },
            WireMessage::PairHello(PairHelloPayload {
                share_only: true,
                remote: false,
                request_approval: false,
                device_name: "MacBook-Air".into(),
                host_os: "macos".into(),
                resolution: "1710×1112".into(),
                pin: "482910".into(),
            }),
            WireMessage::PairAck(PairAckPayload {
                share_only: true,
                remote: false,
                accepted: true,
                device_name: "Office-PC".into(),
                host_os: "windows".into(),
                resolution: "2560×1440".into(),
                message: "Paired".into(),
                secret: Some("0f".repeat(32)),
                protocol: PROTOCOL_VERSION,
            }),
            WireMessage::AuthHello,
            WireMessage::EdgeLeave {
                seq: 4,
                pos_norm: 900,
            },
            WireMessage::HostState(HostStatePayload {
                name: "Office-PC".into(),
                os: "windows".into(),
                remote: true,
                switch_to: Some("MacBook".into()),
            }),
            WireMessage::SwitchDevice,
            WireMessage::PointerEnter {
                edge: ScreenEdge::Left,
                x_norm: 1,
                y_norm: 65535,
                seq: 5,
            },
            WireMessage::PointerAt {
                seq: 5,
                x_norm: 300,
                y_norm: 2,
            },
            WireMessage::LinkState {
                state: LinkStatus::Connected,
                edge: Some(ScreenEdge::Left),
            },
            WireMessage::AuthChallenge { nonce: [7; 32] },
            WireMessage::AuthProof {
                nonce: [8; 32],
                mac: [9; 32],
            },
            WireMessage::AuthResult {
                accepted: true,
                mac: [10; 32],
            },
        ];
        for msg in msgs {
            let encoded = msg.encode().unwrap();
            let decoded = WireMessage::decode(&encoded).unwrap();
            assert_eq!(msg, decoded);
        }
    }
}
