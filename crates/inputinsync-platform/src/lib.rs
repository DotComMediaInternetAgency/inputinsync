//! Cross-platform OS driver trait for InputInSync.
//!
//! Abstracts input injection, global KVM hooks, clipboard sync, permissions,
//! launch-at-login, screen capture, network discovery, and browser URL handoff.

use std::sync::{Arc, OnceLock};

use inputinsync_protocol::{ActiveAppInfo, AppHandoffRequest, HandoffStatus, ScreenRegion};
use serde::{Deserialize, Serialize};
use thiserror::Error;

mod awake;
mod games;
#[cfg(any(target_os = "windows", test))]
mod hook_watch;
#[cfg(target_os = "macos")]
mod login_mac;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
mod notify_mac;
#[cfg(target_os = "windows")]
mod notify_win;
#[cfg(target_os = "macos")]
mod screen_mac;
#[cfg(target_os = "windows")]
mod windows;

pub use games::{Game, GameChoice, GameChoiceHandler, GameNotice};

#[derive(Debug, Error)]
pub enum PlatformError {
    #[error("platform operation failed: {0}")]
    Failed(String),
    #[error("permission required: {0}")]
    PermissionDenied(String),
}

#[derive(Debug, Clone)]
pub struct HandoffOutcome {
    pub status: HandoffStatus,
    pub message: String,
}

/// Whether the system starts InputInSync at login.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LoginItemStatus {
    On,
    Off,
    /// Asked for, but switched off in the system's own settings.
    NeedsApproval,
}

/// What to do about launch at login when the app starts on macOS 13 or later.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum LoginStartup {
    /// The user's choice stands, whatever it is.
    Leave,
    Register,
    /// Replace the old LaunchAgent, with a login item if it was in use.
    Migrate {
        register: bool,
    },
}

/// `old_agent` is whether the system still allows the LaunchAgent of an earlier
/// version, if there is one.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn login_startup(
    first_run: bool,
    wanted: bool,
    old_agent: Option<bool>,
) -> LoginStartup {
    match old_agent {
        Some(allowed) => LoginStartup::Migrate {
            register: wanted && allowed,
        },
        None if first_run && wanted => LoginStartup::Register,
        None => LoginStartup::Leave,
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PermissionsStatus {
    pub accessibility: bool,
    pub screen_recording: bool,
    /// Without it macOS can keep keystrokes from the input hook.
    pub input_monitoring: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PermissionGuideContext {
    pub accessibility: bool,
    pub screen_recording: bool,
    pub input_monitoring: bool,
    pub system_settings_open: bool,
    pub auth_prompt_visible: bool,
    pub settings_x: Option<i32>,
    pub settings_y: Option<i32>,
}

/// One monitor, in the OS desktop coordinates used by the pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    /// The last column inside the rectangle.
    pub fn right(&self) -> i32 {
        self.x + self.w - 1
    }

    /// The last row inside the rectangle.
    pub fn bottom(&self) -> i32 {
        self.y + self.h - 1
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x <= self.right() && y >= self.y && y <= self.bottom()
    }
}

/// Local input reported by the hook. Input injected by InputInSync itself is
/// never reported. Modifier keys are ordinary keys (HID `0xE0`..=`0xE7`).
#[derive(Debug, Clone, Copy)]
pub enum KvmHookEvent {
    PointerMove {
        x: i32,
        y: i32,
        /// Movement requested by the user, even when the pointer cannot move.
        dx: i32,
        dy: i32,
    },
    Button {
        button: u8,
        modifiers: u8,
        down: bool,
    },
    Key {
        hid_usage: u16,
        modifiers: u8,
        down: bool,
    },
    Wheel {
        dx: i16,
        dy: i16,
    },
}

/// Callback invoked by the native low-level hook.
/// Returns `true` when the event should be swallowed locally (controlling remote peer
/// or triggering a switch binding).
pub type KvmHookCallback = Arc<dyn Fn(KvmHookEvent) -> bool + Send + Sync>;

/// Keyboard input that another app on this device generated.
#[derive(Debug, Clone, PartialEq)]
pub enum AppInput {
    /// Characters typed.
    Text(String),
    /// A shortcut, or a key that types nothing.
    Key {
        hid_usage: u16,
        modifiers: u8,
        down: bool,
    },
}

/// Returns `true` when the input should be swallowed locally.
pub type AppInputCallback = Arc<dyn Fn(AppInput) -> bool + Send + Sync>;

/// A JPEG picture of part of the main screen.
pub struct ScreenShot {
    /// Equal for two shots that look the same.
    pub id: u64,
    /// Size of the whole screen.
    pub screen: (u16, u16),
    pub region: ScreenRegion,
    pub jpeg: Vec<u8>,
}

/// Encodes top-down BGRA rows. Colour is kept at full resolution so that small
/// coloured text stays sharp.
pub(crate) fn encode_jpeg(bgra: &[u8], width: u16, height: u16) -> Result<Vec<u8>, PlatformError> {
    let mut jpeg = Vec::new();
    let mut encoder = jpeg_encoder::Encoder::new(&mut jpeg, 75);
    encoder.set_sampling_factor(jpeg_encoder::SamplingFactor::F_1_1);
    encoder
        .encode(bgra, width, height, jpeg_encoder::ColorType::Bgra)
        .map_err(|e| PlatformError::Failed(e.to_string()))?;
    Ok(jpeg)
}

/// Cuts `(x, y, w, h)` out of a BGRA picture and shrinks it to at most
/// `max_width`, averaging the area each new pixel covers.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn scale_bgra(
    source: &[u8],
    stride: usize,
    (x, y, w, h): (usize, usize, usize, usize),
    max_width: u16,
) -> (u16, u16, Vec<u8>) {
    let out_w = usize::from(max_width.max(320)).min(w);
    let out_h = (h * out_w / w).max(1);
    let row = |line: usize| &source[line * stride + x * 4..line * stride + (x + w) * 4];
    let mut out = Vec::with_capacity(out_w * out_h * 4);
    if out_w == w && out_h == h {
        for line in y..y + h {
            out.extend_from_slice(row(line));
        }
        return (out_w as u16, out_h as u16, out);
    }
    // Positions are in units of 1/256 of a source pixel.
    let spans = |from: usize, to: usize| -> Vec<Vec<(usize, u32)>> {
        (0..to)
            .map(|i| {
                let (start, end) = (i * from * 256 / to, (i + 1) * from * 256 / to);
                (start / 256..=(end - 1) / 256)
                    .map(|p| (p, (end.min((p + 1) * 256) - start.max(p * 256)) as u32))
                    .collect()
            })
            .collect()
    };
    let columns = spans(w, out_w);
    let rows = spans(h, out_h);
    let mut sums = vec![0u32; out_w * 4];
    for lines in &rows {
        sums.fill(0);
        let mut row_weight = 0;
        for &(line, weight_y) in lines {
            let pixels = row(y + line);
            row_weight += weight_y;
            for (column, sum) in columns.iter().zip(sums.as_chunks_mut::<4>().0.iter_mut()) {
                let mut mix = [0u32; 4];
                let mut total = 0;
                for &(p, weight) in column {
                    for c in 0..4 {
                        mix[c] += u32::from(pixels[p * 4 + c]) * weight;
                    }
                    total += weight;
                }
                for c in 0..4 {
                    sum[c] += mix[c] / total * weight_y;
                }
            }
        }
        out.extend(sums.iter().map(|sum| (sum / row_weight) as u8));
    }
    (out_w as u16, out_h as u16, out)
}

#[cfg(test)]
mod scale_tests {
    use super::*;
    use inputinsync_protocol::ScreenRegion;

    #[test]
    fn crops_a_region_and_averages_when_shrinking() {
        // 640×2: black and white columns, then a row of padding per line.
        let line: Vec<u8> = (0..640)
            .flat_map(|x| [if x % 2 == 0 { 0 } else { 200 }; 4])
            .chain([9; 4])
            .collect();
        let source = [line.clone(), line].concat();
        let (w, h, out) = scale_bgra(&source, 641 * 4, (0, 0, 640, 2), 320);
        assert_eq!((w, h), (320, 1));
        assert!(out.iter().all(|&v| v == 100));

        let right = ScreenRegion {
            x: u16::MAX / 2 + 1,
            y: 0,
            w: u16::MAX / 2,
            h: u16::MAX,
        };
        assert_eq!(right.pixels(640, 2), (320, 0, 320, 2));
        let (w, h, out) = scale_bgra(&source, 641 * 4, right.pixels(640, 2), 1920);
        assert_eq!((w, h, out.len()), (320, 2, 320 * 2 * 4));
        assert_eq!(out[..8], [0, 0, 0, 0, 200, 200, 200, 200]);
    }
}

/// The web address in the text of an address bar, which may omit the scheme.
/// `None` for searches and the browser's own pages.
pub fn url_from_address_bar(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() || text.contains(char::is_whitespace) {
        return None;
    }
    if is_web_url(text) {
        return Some(text.into());
    }
    let host = text.split(['/', '?', '#']).next()?;
    let (name, port) = host.split_once(':').unwrap_or((host, ""));
    let is_host = (name.contains('.') || name == "localhost")
        && port.chars().all(|c| c.is_ascii_digit())
        && !text.contains("://");
    is_host.then(|| format!("https://{text}"))
}

#[cfg(test)]
mod address_bar_tests {
    use super::url_from_address_bar as url;

    #[test]
    fn address_bar_text_becomes_a_web_address_or_nothing() {
        assert_eq!(url("github.com/a?b=1").unwrap(), "https://github.com/a?b=1");
        assert_eq!(url("http://example.com").unwrap(), "http://example.com");
        assert_eq!(url("localhost:5173/x").unwrap(), "https://localhost:5173/x");
        for other in [
            "",
            "cats",
            "how to cook",
            "chrome://settings",
            "about:blank",
            "file:///a.b",
        ] {
            assert_eq!(url(other), None, "{other}");
        }
    }
}

pub trait PlatformDriver: Send + Sync {
    fn host_os(&self) -> &'static str;
    fn hostname(&self) -> String;
    fn display_resolution(&self) -> String;
    /// Whether this computer scrolls "naturally": content follows the fingers,
    /// the reverse of the traditional mouse wheel.
    fn natural_scrolling(&self) -> bool {
        false
    }
    fn list_lan_ips(&self) -> Vec<String>;
    fn tailscale_address(&self) -> Option<String>;
    fn tailscale_peers(&self) -> Vec<TailnetPeer>;
    fn permissions_status(&self) -> PermissionsStatus;
    fn open_accessibility_settings(&self) -> Result<(), PlatformError>;
    fn request_permissions(&self, kind: &str) -> Result<(), PlatformError>;
    fn permission_guide_context(&self) -> PermissionGuideContext;
    fn set_launch_at_login(&self, enabled: bool) -> Result<(), PlatformError>;
    /// What the system reports, or `None` where only the saved choice is known.
    fn login_item_status(&self) -> Option<LoginItemStatus> {
        None
    }
    /// Runs once per start, before the login item is shown. `first_run` is a new
    /// installation and `wanted` the saved choice.
    fn prepare_login_item(&self, _first_run: bool, wanted: bool) -> Result<(), PlatformError> {
        if wanted {
            self.set_launch_at_login(true)?;
        }
        Ok(())
    }
    /// Opens the system's list of login items.
    fn open_login_items(&self) -> Result<(), PlatformError> {
        Ok(())
    }
    /// Whether the system started the app at login and it should stay in the
    /// background. Call it on the main thread while the app starts.
    fn launched_at_login(&self) -> bool {
        false
    }
    /// Holds off sleep and the idle lock while `active`; call it repeatedly.
    fn keep_awake(&self, active: bool) {
        awake::set(active);
    }
    /// Keeps the system from slowing the app down while it is in the background.
    fn stay_responsive(&self) {}
    fn get_clipboard_text(&self) -> Option<String>;
    fn set_clipboard_text(&self, text: &str) -> Result<(), PlatformError>;
    /// Reports what other apps type. Only macOS does so.
    fn start_app_input_hook(&self, _callback: AppInputCallback) -> Result<(), PlatformError> {
        Ok(())
    }

    fn start_kvm_hook(&self, callback: KvmHookCallback) -> Result<(), PlatformError>;
    /// Takes the input hooks out while paused, and puts them back afterwards.
    fn set_input_hooks_paused(&self, _paused: bool) {}
    /// The installed games that are running now.
    fn running_games(&self) -> Vec<Game> {
        Vec::new()
    }
    /// Receives the buttons pressed on game notifications.
    fn set_game_choice_handler(&self, _handler: GameChoiceHandler) {}
    fn show_game_notice(&self, _notice: &GameNotice) {}
    /// Every active monitor.
    fn screens(&self) -> Vec<Rect>;
    fn cursor_position(&self) -> (i32, i32);
    fn set_cursor_position(&self, x: i32, y: i32) -> Result<(), PlatformError>;
    fn set_cursor_locked(&self, locked: bool) -> Result<(), PlatformError>;
    fn list_active_apps(&self) -> Result<Vec<ActiveAppInfo>, PlatformError>;
    fn activate_app(&self, pid: u32) -> Result<(), PlatformError>;
    fn app_action(&self, pid: u32, action: u8) -> Result<(), PlatformError>;
    fn inject_mouse_rel(&self, dx: i16, dy: i16) -> Result<(), PlatformError>;
    fn inject_mouse_abs(&self, x_norm: u16, y_norm: u16) -> Result<(), PlatformError>;
    fn inject_mouse_button(&self, button: u8, down: bool) -> Result<(), PlatformError>;
    fn inject_wheel(&self, dx: i16, dy: i16) -> Result<(), PlatformError>;
    fn inject_key(&self, hid_usage: u16, modifiers: u8, down: bool) -> Result<(), PlatformError>;
    fn inject_text(&self, text: &str) -> Result<(), PlatformError>;
    /// The main screen, or `None` if it looks the same as the shot `after`.
    fn capture_screen(
        &self,
        max_width: u16,
        region: ScreenRegion,
        after: u64,
    ) -> Result<Option<ScreenShot>, PlatformError>;
    /// Size of the main screen in the units of `cursor_position`.
    fn main_screen_size(&self) -> (i32, i32);
    fn extract_active_browser_handoff(&self) -> Option<AppHandoffRequest>;
    fn handoff_open_url(&self, req: &AppHandoffRequest) -> HandoffOutcome;
    fn open_in_default_browser(&self, url: &str) -> Result<(), PlatformError>;
    /// `volume` is `0..=100`.
    fn play_warp_sound(&self, volume: u8);
}

/// Loudness for the next warp sound, `0..=100`.
pub(crate) static WARP_VOLUME: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(100);

pub(crate) const WARP_WIND_SAMPLE_RATE: u32 = 44_100;

/// Synthesizes a soft, airy wind whoosh as 16-bit mono PCM samples (`44.1 kHz`).
///
/// The sound uses filtered noise with a gentle rising-and-falling cutoff sweep
/// and an asymmetric raised-sine envelope so border warps feel subtle.
pub(crate) fn warp_wind_pcm_i16() -> &'static [i16] {
    static PCM: OnceLock<Vec<i16>> = OnceLock::new();
    PCM.get_or_init(|| {
        const DURATION_SAMPLES: usize = (WARP_WIND_SAMPLE_RATE as usize * 42) / 100;
        let sample_rate = WARP_WIND_SAMPLE_RATE as f32;
        let dt = 1.0 / sample_rate;
        let mut state: u32 = 0x9E37_79B9;
        let mut lp1 = 0.0f32;
        let mut lp2 = 0.0f32;
        let mut prev_lp2 = 0.0f32;
        let mut hp = 0.0f32;
        let mut raw = Vec::with_capacity(DURATION_SAMPLES);
        let mut max_abs = 0.0f32;

        for i in 0..DURATION_SAMPLES {
            let t = i as f32 / (DURATION_SAMPLES - 1) as f32;
            // Deterministic white noise in [-1.0, 1.0].
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            let noise = (state as f32 / u32::MAX as f32) * 2.0 - 1.0;

            // Gentle breeze cutoff sweep: 220 Hz -> 680 Hz -> 200 Hz.
            let arc = (std::f32::consts::PI * t).sin();
            let cutoff_hz = 220.0 + 460.0 * arc;
            let rc = 1.0 / (2.0 * std::f32::consts::PI * cutoff_hz);
            let alpha = dt / (rc + dt);

            lp1 += alpha * (noise - lp1);
            lp2 += alpha * (lp1 - lp2);
            // DC-blocking high-pass (~90 Hz) removes low-end thump.
            hp = 0.987 * (hp + lp2 - prev_lp2);
            prev_lp2 = lp2;

            let env = arc.powf(1.4) * (1.0 - 0.35 * t);
            let sample = hp * env;
            max_abs = max_abs.max(sample.abs());
            raw.push(sample);
        }

        let scale = if max_abs > 0.0 {
            (0.24 * i16::MAX as f32) / max_abs
        } else {
            0.0
        };
        raw.into_iter()
            .map(|s| {
                (s * scale)
                    .round()
                    .clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16
            })
            .collect()
    })
}

/// Returns the synthesized soft wind cue encoded as an in-memory RIFF/WAVE file.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(crate) fn warp_wind_wav_bytes() -> &'static [u8] {
    static WAV: OnceLock<Vec<u8>> = OnceLock::new();
    WAV.get_or_init(|| {
        let pcm = warp_wind_pcm_i16();
        let data_bytes = std::mem::size_of_val(pcm) as u32;
        let channels: u16 = 1;
        let bits_per_sample: u16 = 16;
        let byte_rate =
            WARP_WIND_SAMPLE_RATE * u32::from(channels) * u32::from(bits_per_sample / 8);
        let block_align = channels * (bits_per_sample / 8);

        let mut buf = Vec::with_capacity(44 + data_bytes as usize);
        buf.extend_from_slice(b"RIFF");
        buf.extend_from_slice(&(36 + data_bytes).to_le_bytes());
        buf.extend_from_slice(b"WAVE");
        buf.extend_from_slice(b"fmt ");
        buf.extend_from_slice(&16u32.to_le_bytes());
        buf.extend_from_slice(&1u16.to_le_bytes()); // PCM
        buf.extend_from_slice(&channels.to_le_bytes());
        buf.extend_from_slice(&WARP_WIND_SAMPLE_RATE.to_le_bytes());
        buf.extend_from_slice(&byte_rate.to_le_bytes());
        buf.extend_from_slice(&block_align.to_le_bytes());
        buf.extend_from_slice(&bits_per_sample.to_le_bytes());
        buf.extend_from_slice(b"data");
        buf.extend_from_slice(&data_bytes.to_le_bytes());
        for sample in pcm {
            buf.extend_from_slice(&sample.to_le_bytes());
        }
        buf
    })
}

/// Dispatches warp audio playback to a single coalescing worker thread so
/// low-level input hooks never block waiting on the OS audio stack.
pub(crate) fn trigger_warp_sound_async(play_fn: fn()) {
    static TX: OnceLock<std::sync::mpsc::SyncSender<()>> = OnceLock::new();
    let tx = TX.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::sync_channel::<()>(1);
        let _ = std::thread::Builder::new()
            .name("inputinsync-warp-audio".into())
            .spawn(move || {
                while rx.recv().is_ok() {
                    play_fn();
                }
            });
        tx
    });
    let _ = tx.try_send(());
}

/// Whether `url` is a plain `http` or `https` link. Links can arrive from other
/// devices, so nothing else is ever handed to the OS to open.
pub fn is_web_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    let rest = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"));
    rest.is_some_and(|r| !r.is_empty() && !r.starts_with('/'))
        && !url
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '"')
}

/// Another online device in the user's tailnet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TailnetPeer {
    pub ip: String,
    pub name: String,
    /// As Tailscale reports it: `windows`, `macOS`, `linux`, `android`, `iOS`.
    pub os: String,
}

fn default_route_ip() -> Option<String> {
    let sock = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("8.8.8.8:80").ok()?;
    Some(sock.local_addr().ok()?.ip().to_string())
}

/// Every IPv4 address another device on a LAN or VPN could use, with the
/// default route first. Tailscale addresses are listed separately.
pub(crate) fn lan_ipv4_addresses() -> Vec<String> {
    let preferred = default_route_ip();
    let mut ips: Vec<String> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|i| match i.ip() {
            std::net::IpAddr::V4(v4)
                if !v4.is_loopback()
                    && !v4.is_link_local()
                    && !(v4.octets()[0] == 100 && (64..128).contains(&v4.octets()[1])) =>
            {
                Some(v4.to_string())
            }
            _ => None,
        })
        .collect();
    ips.sort_by_key(|ip| (Some(ip) != preferred.as_ref(), ip.clone()));
    ips.dedup();
    if ips.is_empty() {
        ips.push("127.0.0.1".into());
    }
    ips
}

/// This device's own Tailscale IPv4 addresses.
pub fn tailscale_ipv4_addresses() -> Vec<String> {
    if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|i| match i.ip() {
            std::net::IpAddr::V4(v4)
                if v4.octets()[0] == 100 && (64..128).contains(&v4.octets()[1]) =>
            {
                Some(v4.to_string())
            }
            _ => None,
        })
        .collect()
}

pub(crate) fn parse_tailscale_peers_json(stdout: &[u8]) -> Vec<TailnetPeer> {
    let mut peers = Vec::new();
    let Ok(val) = serde_json::from_slice::<serde_json::Value>(stdout) else {
        return peers;
    };
    let Some(map) = val.get("Peer").and_then(|p| p.as_object()) else {
        return peers;
    };
    for peer in map.values() {
        if !peer
            .get("Online")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            continue;
        }
        let ip = peer
            .get("TailscaleIPs")
            .and_then(|v| v.as_array())
            .and_then(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str())
                    .find(|s| s.contains('.'))
                    .or_else(|| arr.first().and_then(|v| v.as_str()))
            })
            .map(|s| s.to_string());
        let name = peer
            .get("HostName")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .or_else(|| peer.get("DNSName").and_then(|v| v.as_str()))
            .unwrap_or("Tailscale Peer")
            .trim_end_matches('.')
            .to_string();
        let os = peer
            .get("OS")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        if let Some(ip) = ip {
            peers.push(TailnetPeer { ip, name, os });
        }
    }
    peers
}

/// Returns the native driver for the current operating system.
pub fn native_driver() -> Box<dyn PlatformDriver> {
    #[cfg(target_os = "macos")]
    {
        Box::new(macos::MacOsDriver)
    }
    #[cfg(target_os = "windows")]
    {
        Box::new(windows::WindowsDriver)
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        compile_error!("InputInSync supports macOS and Windows");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_at_login_is_never_turned_back_on() {
        // An update from a version with a LaunchAgent moves it once.
        let migrate = |register| LoginStartup::Migrate { register };
        assert_eq!(login_startup(false, true, Some(true)), migrate(true));
        // Off in the app, or off in System Settings, stays off.
        assert_eq!(login_startup(false, false, Some(true)), migrate(false));
        assert_eq!(login_startup(false, true, Some(false)), migrate(false));
        // Later starts change nothing, even if the login item was removed.
        assert_eq!(login_startup(false, true, None), LoginStartup::Leave);
        assert_eq!(login_startup(false, false, None), LoginStartup::Leave);
        // On by default for a new installation.
        assert_eq!(login_startup(true, true, None), LoginStartup::Register);
    }

    #[test]
    fn warp_wind_audio_is_soft_bounded_and_valid_wav() {
        let pcm = warp_wind_pcm_i16();
        assert_eq!(pcm.len(), (WARP_WIND_SAMPLE_RATE as usize * 42) / 100);
        assert_eq!(pcm[0], 0);
        assert_eq!(pcm[pcm.len() - 1], 0);

        let peak = pcm.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
        assert!(peak > 1_000 && peak <= 9_000, "unexpected peak: {peak}");

        let wav = warp_wind_wav_bytes();
        assert_eq!(wav.len(), 44 + pcm.len() * 2);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[12..16], b"fmt ");
        assert_eq!(&wav[36..40], b"data");
    }
}
