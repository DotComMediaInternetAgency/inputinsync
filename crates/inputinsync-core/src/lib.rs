//! InputInSync Core Engine: persistent config, customizable switch triggers
//! (mouse buttons, double-clicks, key combos), 6-digit pairing, clipboard sync,
//! LAN/Tailscale discovery, and embedded Mobile Web Controller.

use std::collections::{HashMap, VecDeque};
use std::net::{Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use axum::extract::{Query, State, WebSocketUpgrade};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse};
use axum::routing::get;
use axum::Router;
use futures_util::{SinkExt, StreamExt};
use inputinsync_platform::{
    is_web_url, native_driver, tailscale_ipv4_addresses, AppInputCallback, Game, GameChoice,
    KvmHookCallback, KvmHookEvent, LoginItemStatus, PermissionsStatus, PlatformDriver,
    PlatformError, Rect, TailnetPeer,
};
use inputinsync_protocol::{
    default_switch_presets, AppHandoffRequest, AppsListPayload, HandoffStatus, HostStatePayload,
    LinkStatus, PairAckPayload, PairHelloPayload, ScreenEdge, ScreenRegion, SwitchPreset,
    SwitchTrigger, WireMessage, PROTOCOL_VERSION,
};
use rand::Rng;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::tcp::OwnedWriteHalf;
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::runtime::Handle;
use tokio::sync::{broadcast, mpsc, oneshot, watch, Semaphore};

mod logfile;
pub use logfile::init as init_log;
mod auth;
mod controller;
mod game;
mod kvm;
mod mobile;
mod shortcuts;
mod stats;
mod tabs;

use game::{GameWatch, PeerGames};
use kvm::{
    clean_keys, opposite, translate_key, windows_keys, wire_keys, Action, Ctx, Kvm, PeerView,
};
pub use kvm::{Combo, KeyMap, KeyboardOptions, Shortcut, WarpEffect};
use mobile::{no_picture, stream_mirror, stream_pointer, MirrorView, FRAMES_IN_FLIGHT};
pub use shortcuts::{ShortcutCheck, ShortcutSlot};
pub use stats::{SavedSeconds, StatsSnapshot};
use stats::{Stats, Tally};
pub use tabs::{
    AskBeforeOpen, IncomingTab, IncomingText, PickerKind, Route, TabPicker, TabSettings, TabTarget,
};

/// How firmly the pointer must push against a shared edge to cross it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EdgeResistance {
    Off,
    Low,
    #[default]
    Medium,
    High,
}

impl EdgeResistance {
    fn resistance(self) -> kvm::Resistance {
        let (distance, ms) = match self {
            Self::Off => (0, 0),
            Self::Low => (40, 80),
            Self::Medium => (120, 180),
            Self::High => (300, 400),
        };
        kvm::Resistance {
            distance,
            hold: Duration::from_millis(ms),
        }
    }
}

type EffectHandler = Box<dyn Fn(WarpEffect) + Send + Sync>;

/// Modifier bit and the HID usage of the left-hand key for it.
const MODIFIER_KEYS: [(u8, u16); 4] = [(1, 0xE0), (2, 0xE1), (4, 0xE2), (8, 0xE3)];
const TAILSCALE_POLL_INTERVAL: Duration = Duration::from_secs(15);
/// How long the destination user has to approve a pairing request.
const APPROVAL_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransportMode {
    Tailscale,
    LanVpn,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerDevice {
    pub id: String,
    pub name: String,
    pub os: String,
    pub edge: ScreenEdge,
    pub connected: bool,
    pub paired: bool,
    pub address: String,
    pub latency_ms: u32,
    pub resolution: String,
    #[serde(default)]
    pub last_seen_epoch_ms: u64,
    /// The user wants this link up; it reconnects on its own.
    #[serde(default = "default_true")]
    pub auto_connect: bool,
    /// A connect, disconnect or layout change the other device has not seen yet.
    #[serde(default)]
    pub sync_pending: bool,
    /// The other device runs an incompatible build.
    #[serde(default)]
    pub needs_update: bool,
    /// Paired for tabs and text only: never controlled or controlling.
    #[serde(default)]
    pub share_only: bool,
    /// Pointer speed, in percent, while this peer controls this device.
    /// `None` chooses it from the two screen sizes.
    #[serde(default)]
    pub pointer_speed: Option<u16>,
    /// Scroll in this device's direction, not the controlling peer's.
    #[serde(default)]
    pub scroll_local_direction: bool,
    /// Scroll speed, in percent, set here; `None` scrolls as far as the peer sent.
    #[serde(default)]
    pub scroll_speed: Option<u16>,
    /// Modifier keys to send this peer while this device controls it. `None`
    /// keeps the automatic swap.
    #[serde(default)]
    pub key_map: Option<KeyMap>,
    #[serde(default)]
    pub keyboard: KeyboardOptions,
}

/// Limits of a pointer speed chosen by hand, in percent.
const POINTER_SPEED: std::ops::RangeInclusive<u16> = 25..=400;

/// The speed that lets a mouse cross this screen with no more travel than it
/// takes to cross its own. Never slows the pointer down.
fn automatic_pointer_speed(local: &str, peer: &str) -> u16 {
    let width = |resolution: &str| resolution.split('×').next()?.trim().parse::<u32>().ok();
    match (width(local), width(peer)) {
        (Some(local), Some(peer)) if peer > 0 => {
            (local.saturating_mul(100) / peer).clamp(100, u32::from(*POINTER_SPEED.end())) as u16
        }
        _ => 100,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TailnetDevice {
    pub name: String,
    pub os: String,
    pub address: String,
    /// No reply at all (a firewall), as opposed to a refused connection.
    #[serde(default)]
    pub blocked: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandoffWarning {
    pub app_name: String,
    pub url: String,
    pub message: String,
}

/// A device waiting for this user to approve pairing.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingRequest {
    /// A phone asking to be a remote.
    pub remote: bool,
    pub id: u64,
    pub device_name: String,
    pub host_os: String,
    pub address: String,
    pub share_only: bool,
}

/// A phone paired as a remote. It is not a KVM peer.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteDevice {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HubSnapshot {
    pub device_name: String,
    pub host_os: String,
    pub local_resolution: String,
    pub transport_mode: TransportMode,
    pub lan_interfaces: Vec<String>,
    pub selected_lan_ip: String,
    pub tailscale_address: String,
    pub port: u16,
    pub token: String,
    pub share_url: String,
    pub peers: Vec<PeerDevice>,
    /// Phones that may control this device.
    #[serde(default)]
    pub remotes: Vec<RemoteDevice>,
    /// Whether paired phones may connect and new ones may ask to.
    #[serde(default)]
    pub phone_remote: bool,
    /// Stay awake and unlocked while a phone or web controller is connected.
    #[serde(default)]
    pub keep_awake: bool,
    /// Ids of the phones connected right now.
    #[serde(default)]
    pub connected_remotes: Vec<String>,
    /// Where a phone can reach this device, best first.
    #[serde(default)]
    pub phone_addresses: Vec<String>,
    pub active_pointer_peer_id: Option<String>,
    pub remote_unlock: bool,
    pub launch_at_login: bool,
    pub switch_trigger: SwitchTrigger,
    pub secondary_hotkey: SwitchTrigger,
    pub double_click_window_ms: u16,
    pub switch_presets: Vec<SwitchPreset>,
    pub clipboard_sync: bool,
    pub warp_sound: bool,
    pub shared_control: bool,
    pub edge_resistance: EdgeResistance,
    /// Loudness of the warp sound, `0..=100`.
    pub warp_volume: u8,
    pub match_pointer_speed: bool,
    /// Paused for as long as this is on.
    #[serde(default)]
    pub game_mode: bool,
    /// Counts changes to `game_mode` across paired computers.
    #[serde(skip)]
    game_mode_rev: u64,
    /// The game InputInSync is paused for, naming the peer it runs on.
    #[serde(default)]
    pub paused_game: Option<String>,
    /// What Automatic currently means for each peer, in percent.
    pub automatic_pointer_speeds: HashMap<String, u16>,
    pub tab_send: TabSettings,
    pub updates: UpdateSettings,
    pub permissions: PermissionsStatus,
    pub handoff_warning: Option<HandoffWarning>,
    pub last_error: Option<String>,
    pub pairing_request: Option<PairingRequest>,
    /// The peer this device is waiting on to approve it.
    pub awaiting_peer_id: Option<String>,
    pub tailscale_running: bool,
    /// Online Tailscale computers where InputInSync has not answered.
    pub tailnet_devices: Vec<TailnetDevice>,
    /// A search the user can see is running.
    #[serde(default)]
    pub scanning: bool,
    #[serde(default)]
    pub scan_done: u32,
    #[serde(default)]
    pub scan_total: u32,
}

/// Launch at login as the system has it, and why the last change failed.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginItem {
    pub status: LoginItemStatus,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct PersistedConfig {
    transport_mode: Option<TransportMode>,
    selected_lan_ip: Option<String>,
    remote_unlock: Option<bool>,
    launch_at_login: Option<bool>,
    middle_button_switching: Option<bool>,
    switch_trigger: Option<SwitchTrigger>,
    secondary_hotkey: Option<SwitchTrigger>,
    double_click_window_ms: Option<u16>,
    game_mode: Option<bool>,
    #[serde(default)]
    game_mode_rev: Option<u64>,
    clipboard_sync: Option<bool>,
    warp_sound: Option<bool>,
    #[serde(default)]
    shared_control: Option<bool>,
    #[serde(default)]
    edge_resistance: Option<EdgeResistance>,
    #[serde(default)]
    warp_volume: Option<u8>,
    #[serde(default)]
    match_pointer_speed: Option<bool>,
    #[serde(default)]
    tab_send: TabSettings,
    #[serde(default)]
    updates: UpdateSettings,
    #[serde(default)]
    peers: Vec<PeerDevice>,
    /// Pairing keys by peer id. Kept out of `PeerDevice` so the UI never sees them.
    #[serde(default)]
    peer_keys: HashMap<String, String>,
    #[serde(default)]
    remotes: Vec<RemoteDevice>,
    #[serde(default)]
    phone_remote: Option<bool>,
    #[serde(default)]
    keep_awake: Option<bool>,
    /// Keys of paired phones by id, apart from the peer keys.
    #[serde(default)]
    remote_keys: HashMap<String, String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct UpdateSettings {
    /// Look for new releases.
    pub check: bool,
    /// Download and prepare them without asking first.
    pub install: bool,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self {
            check: true,
            install: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DiscoveryBeacon {
    device_name: String,
    host_os: String,
    resolution: String,
    kvm_port: u16,
}

/// Stateful, non-blocking evaluator for single mouse clicks, double clicks,
/// keyboard combinations, and modifier double-taps.
#[derive(Debug, Default)]
pub struct TriggerMatcher {
    last_click: Option<(u8, u8, Instant)>,
    last_mod_tap: Option<(u8, Instant)>,
}

impl TriggerMatcher {
    pub fn evaluate_mouse_down(
        &mut self,
        button: u8,
        modifiers: u8,
        now: Instant,
        window_ms: u16,
        primary: &SwitchTrigger,
        secondary: &SwitchTrigger,
    ) -> bool {
        let window = Duration::from_millis(u64::from(window_ms.clamp(150, 700)));
        for trig in [primary, secondary] {
            if let SwitchTrigger::MouseButton {
                button: tb,
                clicks,
                modifiers: tm,
            } = trig
            {
                if *tb == button && (modifiers & *tm) == *tm {
                    if *clicks <= 1 {
                        self.last_click = None;
                        return true;
                    }
                    if let Some((lb, lm, ts)) = self.last_click {
                        if lb == button && lm == *tm && now.duration_since(ts) <= window {
                            self.last_click = None;
                            return true;
                        }
                    }
                    self.last_click = Some((button, *tm, now));
                }
            }
        }
        false
    }

    pub fn evaluate_key_down(
        &self,
        hid_usage: u16,
        modifiers: u8,
        primary: &SwitchTrigger,
        secondary: &SwitchTrigger,
    ) -> bool {
        for trig in [primary, secondary] {
            if let SwitchTrigger::KeyCombo {
                hid_usage: th,
                modifiers: tm,
                double_tap: false,
            } = trig
            {
                if *th == hid_usage && *th != 0 && modifiers == *tm {
                    return true;
                }
            }
        }
        false
    }

    pub fn evaluate_modifier_tap(
        &mut self,
        modifier_bit: u8,
        now: Instant,
        window_ms: u16,
        primary: &SwitchTrigger,
        secondary: &SwitchTrigger,
    ) -> bool {
        let window = Duration::from_millis(u64::from(window_ms.clamp(150, 700)));
        for trig in [primary, secondary] {
            if let SwitchTrigger::KeyCombo {
                modifiers: tm,
                double_tap: true,
                ..
            } = trig
            {
                if *tm == modifier_bit {
                    if let Some((lm, ts)) = self.last_mod_tap {
                        if lm == modifier_bit && now.duration_since(ts) <= window {
                            self.last_mod_tap = None;
                            return true;
                        }
                    }
                    self.last_mod_tap = Some((modifier_bit, now));
                }
            }
        }
        false
    }
}

pub struct CoreEngine {
    pub driver: Box<dyn PlatformDriver>,
    state: RwLock<HubSnapshot>,
    /// Messages for devices that this one controls or syncs with.
    kvm_tx: RwLock<Option<mpsc::UnboundedSender<(String, WireMessage)>>>,
    /// The connection of the device currently controlling this one.
    controller_link: Mutex<Option<(String, mpsc::UnboundedSender<WireMessage>)>>,
    /// Lock order: `state` is never held while taking `kvm`.
    kvm: Mutex<Kvm>,
    games: Mutex<GameWatch>,
    peer_games: Mutex<PeerGames>,
    /// Keeps two changes from pausing and resuming at once.
    pause_lock: Mutex<()>,
    /// Set while a game has paused InputInSync.
    paused: AtomicBool,
    stats: Mutex<Stats>,
    screens: RwLock<Vec<Rect>>,
    effects: OnceLock<EffectHandler>,
    tabs: Mutex<tabs::TabState>,
    tab_window: OnceLock<Box<dyn Fn(bool) + Send + Sync>>,
    runtime: OnceLock<Handle>,
    last_clipboard: RwLock<Option<String>>,
    /// Lock order: `state` before `peer_keys`.
    peer_keys: RwLock<HashMap<String, String>>,
    /// Lock order: `state` before `remote_keys`.
    remote_keys: RwLock<HashMap<String, String>>,
    /// Address and name of online Tailscale peers, refreshed by a single poller.
    tailscale_peers: RwLock<Vec<TailnetPeer>>,
    /// Tailscale addresses that did not answer: true if the connection timed out
    /// (a firewall), false if it was refused (InputInSync is not open).
    unanswered: RwLock<HashMap<String, bool>>,
    kvm_port: OnceLock<u16>,
    /// App lists received from controlled peers, for mobile controllers.
    peer_apps: broadcast::Sender<(String, AppsListPayload)>,
    /// Web controllers connected right now.
    web_remotes: AtomicUsize,
    /// One search at a time.
    sweeping: AtomicBool,
    /// Ends the pairing request this device is waiting on.
    pair_cancel: Mutex<Option<oneshot::Sender<()>>>,
    /// Set while the UI records a shortcut.
    recording_until: Mutex<Option<Instant>>,
    /// The one pairing request currently waiting for the user.
    pending_approval: Mutex<Option<(u64, oneshot::Sender<bool>)>>,
    next_request_id: AtomicU64,
    /// No choice about launch at login was saved: a new installation.
    login_first_run: bool,
    login_error: Mutex<Option<String>>,
}

impl CoreEngine {
    pub fn new(port: u16) -> Arc<Self> {
        let driver = native_driver();
        let cfg = load_config();
        let device_name = driver.hostname();
        let host_os = driver.host_os().to_string();
        let local_resolution = driver.display_resolution();
        let lan_interfaces = driver.list_lan_ips();
        let selected_lan_ip = cfg
            .selected_lan_ip
            .filter(|ip| lan_interfaces.contains(ip))
            .unwrap_or_else(|| {
                lan_interfaces
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "127.0.0.1".into())
            });
        let tailscale_address = driver.tailscale_address().unwrap_or_default();
        let transport_mode = cfg.transport_mode.unwrap_or(TransportMode::LanVpn);
        let token = generate_token();
        let permissions = driver.permissions_status();

        let switch_trigger = cfg.switch_trigger.unwrap_or_else(|| {
            if cfg.middle_button_switching == Some(false) {
                SwitchTrigger::Disabled
            } else {
                SwitchTrigger::default()
            }
        });
        let secondary_hotkey = cfg.secondary_hotkey.unwrap_or(SwitchTrigger::KeyCombo {
            hid_usage: 0x16,
            modifiers: 1 | 4,
            double_tap: false,
        });
        // An earlier recorder accepted bare keys, which swallow ordinary typing.
        let [switch_trigger, secondary_hotkey] = [switch_trigger, secondary_hotkey].map(|t| {
            if shortcuts::swallows_typing(&t) {
                SwitchTrigger::Disabled
            } else {
                t
            }
        });
        let double_click_window_ms = cfg.double_click_window_ms.unwrap_or(320).clamp(150, 700);

        let peer_keys = cfg.peer_keys;
        let peers: Vec<PeerDevice> = cfg
            .peers
            .into_iter()
            // Only paired devices are remembered; others must answer again.
            .filter(|p| p.paired)
            .map(|mut p| {
                // Saved peers start disconnected until a live TCP handshake succeeds.
                p.connected = false;
                // Pairings made before authentication have no key and must be redone.
                if p.paired && !peer_keys.contains_key(&p.id) {
                    p.paired = false;
                    p.last_seen_epoch_ms = 0;
                }
                p
            })
            .collect();

        let login_first_run = cfg.launch_at_login.is_none();
        let mut snap = HubSnapshot {
            device_name,
            host_os,
            local_resolution,
            transport_mode,
            lan_interfaces,
            selected_lan_ip,
            tailscale_address,
            port,
            token,
            share_url: String::new(),
            peers,
            remotes: cfg.remotes,
            phone_remote: cfg.phone_remote.unwrap_or(true),
            keep_awake: cfg.keep_awake.unwrap_or(true),
            connected_remotes: Vec::new(),
            phone_addresses: Vec::new(),
            active_pointer_peer_id: None,
            remote_unlock: cfg.remote_unlock.unwrap_or(true),
            launch_at_login: cfg.launch_at_login.unwrap_or(true),
            switch_trigger,
            secondary_hotkey,
            double_click_window_ms,
            switch_presets: default_switch_presets(),
            clipboard_sync: cfg.clipboard_sync.unwrap_or(true),
            game_mode: cfg.game_mode.unwrap_or(false),
            game_mode_rev: cfg.game_mode_rev.unwrap_or(0),
            paused_game: None,
            warp_sound: cfg.warp_sound.unwrap_or(true),
            shared_control: cfg.shared_control.unwrap_or(true),
            edge_resistance: cfg.edge_resistance.unwrap_or_default(),
            warp_volume: cfg.warp_volume.unwrap_or(100).min(100),
            match_pointer_speed: cfg.match_pointer_speed.unwrap_or(true),
            automatic_pointer_speeds: HashMap::new(),
            tab_send: cfg.tab_send,
            updates: cfg.updates,
            permissions,
            handoff_warning: None,
            last_error: None,
            pairing_request: None,
            awaiting_peer_id: None,
            tailscale_running: false,
            tailnet_devices: Vec::new(),
            scanning: false,
            scan_done: 0,
            scan_total: 0,
        };
        Self::rebuild_share_url(&mut snap);

        Arc::new(Self {
            driver,
            state: RwLock::new(snap),
            kvm_tx: RwLock::new(None),
            last_clipboard: RwLock::new(None),
            controller_link: Mutex::new(None),
            kvm: Mutex::new(Kvm::default()),
            games: Default::default(),
            peer_games: Default::default(),
            pause_lock: Mutex::default(),
            paused: AtomicBool::new(false),
            stats: Mutex::new(Stats::load(
                config_path().map(|p| p.with_file_name("stats.json")),
            )),
            screens: RwLock::new(Vec::new()),
            effects: OnceLock::new(),
            tabs: Mutex::default(),
            tab_window: OnceLock::new(),
            runtime: OnceLock::new(),
            peer_keys: RwLock::new(peer_keys),
            remote_keys: RwLock::new(cfg.remote_keys),
            tailscale_peers: RwLock::new(Vec::new()),
            unanswered: RwLock::new(HashMap::new()),
            kvm_port: OnceLock::new(),
            peer_apps: broadcast::channel(4).0,
            web_remotes: AtomicUsize::new(0),
            sweeping: AtomicBool::new(false),
            pair_cancel: Mutex::new(None),
            recording_until: Mutex::new(None),
            pending_approval: Mutex::new(None),
            next_request_id: AtomicU64::new(1),
            login_first_run,
            login_error: Mutex::new(None),
        })
    }

    fn rebuild_share_url(s: &mut HubSnapshot) {
        s.phone_addresses = phone_addresses(s, &tailscale_ipv4_addresses());
        s.share_url = match s.transport_mode {
            TransportMode::LanVpn => {
                format!("http://{}:{}/?t={}", s.selected_lan_ip, s.port, s.token)
            }
            TransportMode::Tailscale if !s.tailscale_address.is_empty() => {
                format!("http://{}:{}/?t={}", s.tailscale_address, s.port, s.token)
            }
            TransportMode::Tailscale => {
                format!("http://{}:{}/?t={}", s.selected_lan_ip, s.port, s.token)
            }
        };
    }

    fn persist(&self, s: &HubSnapshot) {
        save_config(&PersistedConfig {
            transport_mode: Some(s.transport_mode),
            selected_lan_ip: Some(s.selected_lan_ip.clone()),
            remote_unlock: Some(s.remote_unlock),
            launch_at_login: Some(s.launch_at_login),
            middle_button_switching: Some(!matches!(s.switch_trigger, SwitchTrigger::Disabled)),
            switch_trigger: Some(s.switch_trigger.clone()),
            secondary_hotkey: Some(s.secondary_hotkey.clone()),
            double_click_window_ms: Some(s.double_click_window_ms),
            clipboard_sync: Some(s.clipboard_sync),
            game_mode: Some(s.game_mode),
            game_mode_rev: Some(s.game_mode_rev),
            warp_sound: Some(s.warp_sound),
            shared_control: Some(s.shared_control),
            edge_resistance: Some(s.edge_resistance),
            warp_volume: Some(s.warp_volume),
            match_pointer_speed: Some(s.match_pointer_speed),
            tab_send: s.tab_send.clone(),
            updates: s.updates,
            peers: s.peers.iter().filter(|p| p.paired).cloned().collect(),
            peer_keys: self.peer_keys.read().unwrap().clone(),
            remotes: s.remotes.clone(),
            phone_remote: Some(s.phone_remote),
            keep_awake: Some(s.keep_awake),
            remote_keys: self.remote_keys.read().unwrap().clone(),
        });
    }

    fn peer_key(&self, peer_id: &str) -> Option<String> {
        self.peer_keys.read().unwrap().get(peer_id).cloned()
    }

    pub fn snapshot(&self) -> HubSnapshot {
        let perms = self.driver.permissions_status();
        let mut s = self.state.write().unwrap();
        s.permissions = perms;
        s.tailscale_running = !s.tailscale_address.is_empty();
        s.automatic_pointer_speeds = s
            .peers
            .iter()
            .map(|p| {
                let speed = automatic_pointer_speed(&s.local_resolution, &p.resolution);
                (p.id.clone(), speed)
            })
            .collect();
        let unanswered = self.unanswered.read().unwrap();
        s.tailnet_devices = self
            .tailscale_peers
            .read()
            .unwrap()
            .iter()
            .filter(|t| is_computer(&t.os))
            .filter(|t| {
                !s.peers.iter().any(|p| {
                    p.address.rsplit_once(':').is_some_and(|(h, _)| h == t.ip)
                        || plain_name(&p.name) == plain_name(&t.name)
                })
            })
            .map(|t| TailnetDevice {
                name: t.name.clone(),
                os: t.os.clone(),
                address: t.ip.clone(),
                blocked: unanswered.get(&t.ip).copied().unwrap_or(true),
            })
            .collect();
        s.clone()
    }

    pub fn set_transport(&self, mode: TransportMode) -> HubSnapshot {
        let mut s = self.state.write().unwrap();
        s.transport_mode = mode;
        Self::rebuild_share_url(&mut s);
        self.persist(&s);
        s.clone()
    }

    pub fn select_lan_ip(&self, ip: &str) -> HubSnapshot {
        let mut s = self.state.write().unwrap();
        if s.lan_interfaces.iter().any(|x| x == ip) {
            s.selected_lan_ip = ip.to_string();
            Self::rebuild_share_url(&mut s);
            self.persist(&s);
        }
        s.clone()
    }

    pub fn rotate_token(&self) -> HubSnapshot {
        let mut s = self.state.write().unwrap();
        s.token = generate_token();
        Self::rebuild_share_url(&mut s);
        s.clone()
    }

    /// Connects or disconnects a peer, on both devices.
    pub async fn connect_peer(self: &Arc<Self>, peer_id: &str) -> Result<HubSnapshot, String> {
        let want = {
            let mut s = self.state.write().unwrap();
            let p = s
                .peers
                .iter_mut()
                .find(|p| p.id == peer_id)
                .ok_or_else(|| "Peer device not found".to_string())?;
            if !p.paired || self.peer_key(peer_id).is_none() {
                return Err("Pair this device before connecting".into());
            }
            if p.share_only {
                return Err("This device is paired for tabs and text only".into());
            }
            p.auto_connect = !p.auto_connect;
            p.sync_pending = true;
            if !p.auto_connect {
                p.connected = false;
            }
            let want = p.auto_connect;
            s.last_error = None;
            self.persist(&s);
            want
        };
        if !want {
            self.link_lost(peer_id);
        }
        if self.deliver_link_state(peer_id).await.is_err() && want {
            return Err(
                self.fail("The other device is not reachable; it connects as soon as it is".into())
            );
        }
        Ok(self.snapshot())
    }

    /// Tells a peer whether the link should be up and where this device sits.
    async fn deliver_link_state(&self, peer_id: &str) -> Result<(), String> {
        let (addr, want, edge, share_only) = {
            let s = self.state.read().unwrap();
            let p = s
                .peers
                .iter()
                .find(|p| p.id == peer_id)
                .ok_or_else(|| "Peer device not found".to_string())?;
            (p.address.clone(), p.auto_connect, p.edge, p.share_only)
        };
        let key = self
            .peer_key(peer_id)
            .ok_or_else(|| "Peer is not paired".to_string())?;
        let msg = if share_only {
            WireMessage::Role { share_only }
        } else {
            WireMessage::LinkState {
                state: if want {
                    LinkStatus::Connected
                } else {
                    LinkStatus::Disconnected
                },
                edge: Some(opposite(edge)),
            }
        };
        let (reply, rtt) = authenticated_roundtrip(&addr, &key, &msg, 2500).await?;
        if !matches!(
            reply,
            WireMessage::LinkState { .. } | WireMessage::Role { .. }
        ) {
            return Err("Update InputInSync on the other device".into());
        }
        let mut s = self.state.write().unwrap();
        if let Some(p) = s.peers.iter_mut().find(|p| p.id == peer_id) {
            // Skip if the user changed something while this was in flight.
            if p.auto_connect == want && p.edge == edge {
                p.sync_pending = false;
                p.connected = want;
                p.latency_ms = rtt;
                p.last_seen_epoch_ms = now_epoch_ms();
            }
        }
        self.persist(&s);
        Ok(())
    }

    /// Applies what a paired device reports about the link.
    fn apply_link_state(&self, peer_id: &str, status: LinkStatus, edge: Option<ScreenEdge>) {
        {
            let mut s = self.state.write().unwrap();
            let Some(p) = s.peers.iter_mut().find(|p| p.id == peer_id) else {
                return;
            };
            // Only a new, approved pairing widens what a device may do.
            let linked = status == LinkStatus::Connected && !p.share_only;
            p.auto_connect = linked;
            p.connected = linked;
            p.sync_pending = false;
            p.last_seen_epoch_ms = now_epoch_ms();
            if let Some(edge) = edge {
                p.edge = edge;
            }
            if status == LinkStatus::Unpaired {
                p.paired = false;
                self.peer_keys.write().unwrap().remove(peer_id);
            }
            self.persist(&s);
        }
        if status != LinkStatus::Connected {
            self.link_lost(peer_id);
        }
    }

    /// Narrows a pairing to tabs and text, here at once and then there.
    pub async fn make_share_only(&self, peer_id: &str) -> HubSnapshot {
        if self.apply_share_only(peer_id) {
            // Kept as pending if the device is away.
            let _ = self.deliver_link_state(peer_id).await;
        }
        self.snapshot()
    }

    fn apply_share_only(&self, peer_id: &str) -> bool {
        {
            let mut s = self.state.write().unwrap();
            let Some(p) = s.peers.iter_mut().find(|p| p.id == peer_id && p.paired) else {
                return false;
            };
            p.share_only = true;
            p.auto_connect = false;
            p.connected = false;
            p.sync_pending = true;
            self.persist(&s);
        }
        self.link_lost(peer_id);
        true
    }

    /// Asks a device to pair and waits until its user answers.
    pub async fn request_pairing_network(&self, peer_id: &str) -> Result<HubSnapshot, String> {
        self.request_pairing_as(peer_id, false).await
    }

    /// As `request_pairing_network`; `share_only` asks for tabs and text alone.
    pub async fn request_pairing_as(
        &self,
        peer_id: &str,
        share_only: bool,
    ) -> Result<HubSnapshot, String> {
        let (name, addr, hello) = {
            let s = self.state.read().unwrap();
            let peer = s
                .peers
                .iter()
                .find(|p| p.id == peer_id)
                .ok_or_else(|| "Peer device not found".to_string())?;
            // Tailscale is encrypted, so use it whenever the device is on it.
            let addr = self
                .tailnet_address(&peer.address, &peer.name)
                .unwrap_or_else(|| peer.address.clone());
            let hello = WireMessage::PairHello(PairHelloPayload {
                request_approval: true,
                share_only,
                remote: false,
                pin: String::new(),
                device_name: s.device_name.clone(),
                host_os: s.host_os.clone(),
                resolution: s.local_resolution.clone(),
            });
            (peer.name.clone(), addr, hello)
        };

        // An older build would grant full control instead, so ask it first.
        if share_only {
            let mut probe = self.probe_message();
            if let WireMessage::PairHello(hello) = &mut probe {
                hello.share_only = true;
            }
            match tcp_roundtrip(&addr, &probe, 2500).await {
                Ok((WireMessage::PairAck(ack), _)) if ack.share_only => {}
                Ok(_) => {
                    return Err(self.fail(format!("Update InputInSync on {name} first")));
                }
                Err(_) => {
                    return Err(self.fail(format!("InputInSync isn't answering on {name}")));
                }
            }
        }

        let (cancel, cancelled) = oneshot::channel();
        {
            let mut slot = self.pair_cancel.lock().unwrap();
            if slot.is_some() {
                drop(slot);
                return Err(self.fail("Another pairing request is already waiting".into()));
            }
            *slot = Some(cancel);
        }
        {
            let mut s = self.state.write().unwrap();
            s.awaiting_peer_id = Some(peer_id.to_string());
            s.last_error = None;
        }
        // Dropping the request closes its connection, which closes the prompt.
        let result = tokio::select! {
            result = self.ask_to_pair(peer_id, &name, addr, hello, share_only) => result,
            _ = cancelled => Ok(()),
        };
        *self.pair_cancel.lock().unwrap() = None;
        self.state.write().unwrap().awaiting_peer_id = None;
        result.map(|()| self.snapshot())
    }

    async fn ask_to_pair(
        &self,
        peer_id: &str,
        name: &str,
        addr: String,
        hello: WireMessage,
        share_only: bool,
    ) -> Result<(), String> {
        let t0 = Instant::now();
        let mut stream =
            match tokio::time::timeout(Duration::from_secs(4), TcpStream::connect(&addr)).await {
                Ok(Ok(stream)) => stream,
                _ => {
                    return Err(self.fail(format!(
                        "InputInSync isn't answering on {name}. Open it there and \
                         allow it through the firewall."
                    )))
                }
            };
        let rtt = t0.elapsed().as_millis().max(1) as u32;
        let reply = tokio::time::timeout(APPROVAL_TIMEOUT + Duration::from_secs(5), async {
            auth::write_frame(&mut stream, &hello).await?;
            auth::read_frame(&mut stream, 65536).await
        })
        .await;
        match reply {
            Ok(Ok(WireMessage::PairAck(ack))) if ack.accepted => {
                if share_only && !ack.share_only {
                    return Err(self.fail(format!("Update InputInSync on {name} first")));
                }
                self.complete_pairing(peer_id, addr, ack, rtt)
            }
            Ok(Ok(WireMessage::PairAck(ack))) => Err(self.fail(format!("{name}: {}", ack.message))),
            _ => Err(self.fail(format!("{name} did not answer. Try again."))),
        }
    }

    /// Stops waiting for the other device to approve.
    pub fn cancel_pairing(&self) -> HubSnapshot {
        if let Some(cancel) = self.pair_cancel.lock().unwrap().take() {
            let _ = cancel.send(());
            self.state.write().unwrap().awaiting_peer_id = None;
        }
        self.snapshot()
    }

    fn fail(&self, message: String) -> String {
        self.state.write().unwrap().last_error = Some(message.clone());
        message
    }

    /// Stores the result of a pairing that this device started.
    fn complete_pairing(
        &self,
        peer_id: &str,
        addr: String,
        ack: PairAckPayload,
        rtt: u32,
    ) -> Result<(), String> {
        let Some(secret) = ack.secret else {
            return Err(self.fail("Update InputInSync on the other device, then try again".into()));
        };
        let mut s = self.state.write().unwrap();
        let Some(p) = s.peers.iter_mut().find(|p| p.id == peer_id) else {
            drop(s);
            return Err(self.fail("The device was removed while waiting".into()));
        };
        self.peer_keys
            .write()
            .unwrap()
            .insert(peer_id.to_string(), secret);
        p.address = addr;
        p.paired = true;
        p.share_only = ack.share_only;
        p.connected = !ack.share_only;
        p.auto_connect = !ack.share_only;
        p.needs_update = false;
        // The health loop then mirrors this layout on the other device.
        p.sync_pending = !ack.share_only;
        p.name = ack.device_name;
        p.os = ack.host_os;
        p.resolution = ack.resolution;
        p.latency_ms = rtt;
        p.last_seen_epoch_ms = now_epoch_ms();
        s.last_error = None;
        self.persist(&s);
        let share_only = ack.share_only;
        drop(s);
        if share_only {
            self.link_lost(peer_id);
        }
        Ok(())
    }

    pub async fn add_manual_peer(&self, address: &str) -> Result<HubSnapshot, String> {
        let addr = normalize_kvm_addr(address, 7445).ok_or_else(|| {
            let err = "Enter a valid IP address or hostname (e.g. 192.168.1.50)".to_string();
            self.state.write().unwrap().last_error = Some(err.clone());
            err
        })?;

        match tcp_roundtrip(&addr, &self.probe_message(), 2500).await {
            Ok((WireMessage::PairAck(ack), rtt)) => {
                let own_name = self.state.read().unwrap().device_name.clone();
                if ack.device_name == own_name {
                    return Err(self.fail("That is this device".into()));
                }
                self.apply_probe(addr, ack, rtt);
                let mut s = self.state.write().unwrap();
                s.last_error = None;
                Ok(s.clone())
            }
            Ok(_) => Err(self.fail(format!("Unexpected response from {addr}"))),
            Err(e) => Err(self.fail(format!(
                "InputInSync isn't answering at {addr}. Open it on that device and \
                 allow it through the firewall ({e})."
            ))),
        }
    }

    /// Asks who is at an address, without requesting anything.
    fn probe_message(&self) -> WireMessage {
        let s = self.state.read().unwrap();
        WireMessage::PairHello(PairHelloPayload {
            request_approval: false,
            share_only: false,
            remote: false,
            pin: String::new(),
            device_name: s.device_name.clone(),
            host_os: s.host_os.clone(),
            resolution: s.local_resolution.clone(),
        })
    }

    fn apply_probe(&self, addr: String, ack: PairAckPayload, rtt: u32) {
        let name = ack.device_name.clone();
        self.upsert_discovered_peer_with_rtt(
            addr,
            ack.device_name,
            ack.host_os,
            ack.resolution,
            rtt,
        );
        let mut s = self.state.write().unwrap();
        if let Some(p) = s.peers.iter_mut().find(|p| p.name == name) {
            p.needs_update = ack.protocol < PROTOCOL_VERSION;
        }
    }

    pub async fn remove_peer(&self, peer_id: &str) -> HubSnapshot {
        let target = {
            let s = self.state.read().unwrap();
            s.peers
                .iter()
                .find(|p| p.id == peer_id)
                .and_then(|p| Some((p.address.clone(), self.peer_key(&p.id)?)))
        };
        // Tell the other device while the key still works; it may be offline.
        if let Some((addr, key)) = target {
            let msg = WireMessage::LinkState {
                state: LinkStatus::Unpaired,
                edge: None,
            };
            let _ = authenticated_roundtrip(&addr, &key, &msg, 1500).await;
        }
        self.link_lost(peer_id);
        let mut s = self.state.write().unwrap();
        s.peers.retain(|p| p.id != peer_id);
        self.peer_keys.write().unwrap().remove(peer_id);
        s.last_error = None;
        self.persist(&s);
        s.clone()
    }

    pub fn flip_peer_edge(&self, peer_id: &str) -> HubSnapshot {
        let mut s = self.state.write().unwrap();
        if let Some(p) = s.peers.iter_mut().find(|p| p.id == peer_id) {
            p.edge = match p.edge {
                ScreenEdge::Right => ScreenEdge::Left,
                ScreenEdge::Left => ScreenEdge::Right,
                ScreenEdge::Top => ScreenEdge::Bottom,
                ScreenEdge::Bottom => ScreenEdge::Top,
            };
            p.sync_pending = p.paired;
        }
        self.persist(&s);
        s.clone()
    }

    pub fn set_double_click_window(&self, ms: u16) -> HubSnapshot {
        let mut s = self.state.write().unwrap();
        s.double_click_window_ms = ms.clamp(150, 700);
        self.persist(&s);
        s.clone()
    }

    pub fn apply_switch_preset(&self, preset_id: &str) -> HubSnapshot {
        if let Some(preset) = default_switch_presets()
            .into_iter()
            .find(|p| p.id == preset_id)
        {
            let mut s = self.state.write().unwrap();
            s.switch_trigger = preset.trigger;
            self.persist(&s);
            return s.clone();
        }
        self.snapshot()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_preferences(
        &self,
        remote_unlock: bool,
        clipboard_sync: Option<bool>,
        warp_sound: Option<bool>,
        shared_control: Option<bool>,
        edge_resistance: Option<EdgeResistance>,
        warp_volume: Option<u8>,
        match_pointer_speed: Option<bool>,
    ) -> HubSnapshot {
        let mut s = self.state.write().unwrap();
        s.remote_unlock = remote_unlock;
        if let Some(c) = clipboard_sync {
            s.clipboard_sync = c;
        }
        if let Some(w) = warp_sound {
            s.warp_sound = w;
        }
        if let Some(shared) = shared_control {
            s.shared_control = shared;
        }
        if let Some(resistance) = edge_resistance {
            s.edge_resistance = resistance;
        }
        if let Some(volume) = warp_volume {
            s.warp_volume = volume.min(100);
        }
        if let Some(enabled) = match_pointer_speed {
            s.match_pointer_speed = enabled;
        }
        self.persist(&s);
        s.clone()
    }

    /// Sets how fast a peer moves this pointer; `None` is automatic.
    pub fn set_pointer_speed(&self, peer_id: &str, percent: Option<u16>) -> HubSnapshot {
        {
            let mut s = self.state.write().unwrap();
            if let Some(peer) = s.peers.iter_mut().find(|p| p.id == peer_id) {
                peer.pointer_speed =
                    percent.map(|v| v.clamp(*POINTER_SPEED.start(), *POINTER_SPEED.end()));
                self.persist(&s);
            }
        }
        self.snapshot()
    }

    /// Chooses whose scroll direction and speed apply while a peer controls
    /// this device.
    pub fn set_scroll_settings(
        &self,
        peer_id: &str,
        local_direction: bool,
        percent: Option<u16>,
    ) -> HubSnapshot {
        {
            let mut s = self.state.write().unwrap();
            if let Some(peer) = s.peers.iter_mut().find(|p| p.id == peer_id) {
                peer.scroll_local_direction = local_direction;
                peer.scroll_speed =
                    percent.map(|v| v.clamp(*POINTER_SPEED.start(), *POINTER_SPEED.end()));
                self.persist(&s);
            }
        }
        self.snapshot()
    }

    /// Chooses the modifier keys a peer receives while this device controls
    /// it, from the next switch on. `None` restores the automatic swap.
    pub fn set_key_map(&self, peer_id: &str, map: Option<KeyMap>) -> HubSnapshot {
        {
            let mut s = self.state.write().unwrap();
            if let Some(peer) = s.peers.iter_mut().find(|p| p.id == peer_id) {
                peer.key_map = map.and_then(clean_keys);
                self.persist(&s);
            }
        }
        self.snapshot()
    }

    pub fn set_keyboard_options(&self, peer_id: &str, options: KeyboardOptions) -> HubSnapshot {
        {
            let mut s = self.state.write().unwrap();
            if let Some(peer) = s.peers.iter_mut().find(|p| p.id == peer_id) {
                peer.keyboard = options.clean();
                self.persist(&s);
            }
        }
        self.snapshot()
    }

    pub fn update_settings(&self) -> UpdateSettings {
        self.state.read().unwrap().updates
    }

    pub fn set_update_settings(&self, settings: UpdateSettings) -> HubSnapshot {
        let mut s = self.state.write().unwrap();
        s.updates = settings;
        self.persist(&s);
        s.clone()
    }

    /// Whether no keyboard or mouse is being shared, either way.
    pub fn input_idle(&self) -> bool {
        self.kvm.lock().unwrap().idle()
    }

    /// Whether the system starts the app at login. Where the system cannot say,
    /// this is the saved choice.
    pub fn login_item(&self) -> LoginItem {
        // Tests must not depend on the real login item.
        let reported = if cfg!(test) {
            None
        } else {
            self.driver.login_item_status()
        };
        let saved = if self.state.read().unwrap().launch_at_login {
            LoginItemStatus::On
        } else {
            LoginItemStatus::Off
        };
        LoginItem {
            status: reported.unwrap_or(saved),
            error: self.login_error.lock().unwrap().clone(),
        }
    }

    pub fn set_launch_at_login(&self, enabled: bool) -> LoginItem {
        // Tests must not rewrite the real login item.
        let result = if cfg!(test) {
            Ok(())
        } else {
            self.driver.set_launch_at_login(enabled)
        };
        self.finish_login_change(result, enabled)
    }

    /// Moves an earlier version's login item over, or sets the default up.
    fn prepare_login_item(&self) {
        let wanted = self.state.read().unwrap().launch_at_login;
        let result = self.driver.prepare_login_item(self.login_first_run, wanted);
        self.finish_login_change(result, wanted);
    }

    /// Keeps the error for the UI and saves the choice that is now in effect.
    fn finish_login_change(&self, result: Result<(), PlatformError>, wanted: bool) -> LoginItem {
        let error = result.err().map(|e| e.to_string());
        if let Some(error) = &error {
            tracing::warn!("Launch at login: {error}");
        }
        let failed = error.is_some();
        *self.login_error.lock().unwrap() = error;
        {
            let mut s = self.state.write().unwrap();
            if !failed {
                s.launch_at_login = wanted;
            }
        }
        let item = self.login_item();
        let mut s = self.state.write().unwrap();
        // Blocked in System Settings is still wanted here.
        s.launch_at_login = item.status != LoginItemStatus::Off;
        self.persist(&s);
        item
    }

    /// Moves the pointer to a connected device, or back if it is away.
    pub fn jump_pointer_to_peer(self: &Arc<Self>, peer_id: &str) -> HubSnapshot {
        self.with_kvm(|kvm, ctx| {
            if ctx.peers.iter().any(|p| p.id == peer_id) {
                kvm.toggle(Some(peer_id), ctx)
            } else {
                Vec::new()
            }
        });
        self.snapshot()
    }

    /// Brings the pointer back to this device if it is on another one.
    pub fn bring_pointer_back(self: &Arc<Self>) -> HubSnapshot {
        self.with_kvm(|kvm, ctx| kvm.bring_back(ctx));
        self.snapshot()
    }

    pub fn upsert_discovered_peer(
        &self,
        addr: String,
        name: String,
        os: String,
        resolution: String,
    ) {
        self.upsert_discovered_peer_with_rtt(addr, name, os, resolution, 2);
    }

    fn upsert_discovered_peer_with_rtt(
        &self,
        addr: String,
        name: String,
        os: String,
        resolution: String,
        rtt_ms: u32,
    ) {
        let now = now_epoch_ms();
        let mut s = self.state.write().unwrap();
        if name == s.device_name {
            return;
        }
        let s_mode = s.transport_mode;
        if let Some(existing) = s
            .peers
            .iter_mut()
            .find(|p| p.address == addr || p.name == name)
        {
            // A live link keeps the address it is using.
            // Found on both networks, the one the user selected wins.
            let selected = s_mode == TransportMode::Tailscale;
            let keep = is_tailnet(host_of(&existing.address)) == selected
                && is_tailnet(host_of(&addr)) != selected;
            if !existing.connected && !keep {
                existing.address = addr;
            }
            existing.name = name;
            existing.os = os;
            existing.resolution = resolution;
            existing.latency_ms = rtt_ms;
            existing.last_seen_epoch_ms = now;
            return;
        }
        let id = next_peer_id(&s.peers);
        s.peers.push(PeerDevice {
            id,
            name,
            os,
            edge: ScreenEdge::Right,
            connected: false,
            paired: false,
            address: addr,
            latency_ms: rtt_ms,
            resolution,
            last_seen_epoch_ms: now,
            auto_connect: true,
            sync_pending: false,
            needs_update: false,
            share_only: false,
            pointer_speed: None,
            scroll_local_direction: false,
            scroll_speed: None,
            key_map: None,
            keyboard: KeyboardOptions::default(),
        });
    }

    pub fn expire_stale_peers(&self, now_ms: u64, ttl_ms: u64) {
        let mut s = self.state.write().unwrap();
        let awaiting = s.awaiting_peer_id.clone();
        s.peers.retain(|p| {
            p.paired
                || awaiting.as_deref() == Some(p.id.as_str())
                || p.last_seen_epoch_ms == 0
                || now_ms.saturating_sub(p.last_seen_epoch_ms) <= ttl_ms
        });
    }

    /// Answers a probe: says who this device is, and pairs nothing. The asker is
    /// listed too, so one reachable direction is enough to find each other.
    pub fn handle_pair_hello(&self, remote_ip: &str, req: &PairHelloPayload) -> WireMessage {
        let ip = remote_ip.parse::<std::net::IpAddr>();
        if let (true, false, Ok(ip)) = (is_private_network(remote_ip), req.remote, ip) {
            let listed = self
                .state
                .read()
                .unwrap()
                .peers
                .iter()
                .any(|p| p.paired && plain_name(&p.name) == plain_name(&req.device_name));
            if !listed && !req.device_name.is_empty() {
                self.upsert_discovered_peer(
                    SocketAddr::new(ip, self.kvm_port()).to_string(),
                    req.device_name.clone(),
                    req.host_os.clone(),
                    req.resolution.clone(),
                );
            }
        }
        match self.pair_ack(None, "") {
            WireMessage::PairAck(ack) => WireMessage::PairAck(PairAckPayload {
                share_only: req.share_only,
                remote: req.remote,
                ..ack
            }),
            other => other,
        }
    }

    fn kvm_port(&self) -> u16 {
        self.kvm_port.get().copied().unwrap_or(7445)
    }

    /// Searches the local network and Tailscale for InputInSync. A quiet search
    /// is not shown in the UI.
    pub fn start_scan(self: &Arc<Self>, quiet: bool) -> HubSnapshot {
        if !quiet {
            self.state.write().unwrap().scanning = true;
        }
        if let Some(runtime) = self.runtime.get() {
            if !self.sweeping.swap(true, Ordering::SeqCst) {
                let engine = Arc::clone(self);
                runtime.spawn(async move {
                    sweep(&engine).await;
                    engine.state.write().unwrap().scanning = false;
                    engine.sweeping.store(false, Ordering::SeqCst);
                });
            }
        }
        self.snapshot()
    }

    /// Asks one address who it is, and remembers the outcome.
    async fn probe(&self, addr: String, timeout_ms: u64) {
        let message = self.probe_message();
        let ip = addr.parse::<SocketAddr>().map(|a| a.ip().to_string());
        match tcp_roundtrip(&addr, &message, timeout_ms).await {
            Ok((WireMessage::PairAck(ack), rtt)) => {
                if let Ok(ip) = &ip {
                    self.unanswered.write().unwrap().remove(ip);
                }
                self.apply_probe(addr, ack, rtt);
            }
            result => {
                let timed_out = matches!(&result, Err(e) if e.contains("timed out"));
                if let Ok(ip) = ip {
                    if is_tailnet(&ip) {
                        self.unanswered.write().unwrap().insert(ip, timed_out);
                    }
                }
            }
        }
    }

    /// Records an incoming peer as paired and returns its new key.
    fn accept_peer(&self, s: &mut HubSnapshot, remote_ip: &str, req: PairHelloPayload) -> String {
        let addr = remote_ip
            .parse()
            .map(|ip| SocketAddr::new(ip, 7445).to_string())
            .unwrap_or_else(|_| format!("{remote_ip}:7445"));
        let now = now_epoch_ms();
        let id = if let Some(existing) = s
            .peers
            .iter_mut()
            .find(|p| p.address == addr || p.name == req.device_name)
        {
            existing.address = addr;
            existing.name = req.device_name;
            existing.os = req.host_os;
            existing.resolution = req.resolution;
            existing.paired = true;
            existing.share_only = req.share_only;
            existing.connected = !req.share_only;
            existing.auto_connect = !req.share_only;
            existing.sync_pending = false;
            existing.needs_update = false;
            // The requester places this device on one side; mirror it.
            existing.edge = ScreenEdge::Left;
            existing.last_seen_epoch_ms = now;
            existing.id.clone()
        } else {
            let id = next_peer_id(&s.peers);
            s.peers.push(PeerDevice {
                id: id.clone(),
                name: req.device_name,
                os: req.host_os,
                edge: ScreenEdge::Left,
                connected: !req.share_only,
                paired: true,
                share_only: req.share_only,
                address: addr,
                latency_ms: 2,
                resolution: req.resolution,
                last_seen_epoch_ms: now,
                auto_connect: !req.share_only,
                sync_pending: false,
                needs_update: false,
                pointer_speed: None,
                scroll_local_direction: false,
                scroll_speed: None,
                key_map: None,
                keyboard: KeyboardOptions::default(),
            });
            id
        };
        let key = auth::generate_key();
        self.peer_keys.write().unwrap().insert(id, key.clone());
        s.last_error = None;
        self.persist(s);
        key
    }

    /// Records a phone as a remote and returns its new key. Pairing the same
    /// phone again replaces its old key.
    fn accept_remote(&self, name: String) -> String {
        let mut s = self.state.write().unwrap();
        let key = auth::generate_key();
        let id = format!("remote-{}", &auth::generate_key()[..12]);
        let mut keys = self.remote_keys.write().unwrap();
        s.remotes.retain(|r| {
            let same = r.name == name;
            if same {
                keys.remove(&r.id);
            }
            !same
        });
        keys.insert(id.clone(), key.clone());
        drop(keys);
        s.remotes.push(RemoteDevice { id, name });
        s.last_error = None;
        self.persist(&s);
        key
    }

    /// Forgets a phone; its open session ends at once.
    pub fn remove_remote(&self, remote_id: &str) -> HubSnapshot {
        {
            let mut s = self.state.write().unwrap();
            s.remotes.retain(|r| r.id != remote_id);
            self.remote_keys.write().unwrap().remove(remote_id);
            self.persist(&s);
        }
        self.snapshot()
    }

    pub fn set_phone_remote(&self, on: bool) -> HubSnapshot {
        {
            let mut s = self.state.write().unwrap();
            s.phone_remote = on;
            self.persist(&s);
        }
        self.snapshot()
    }

    pub fn set_keep_awake(&self, on: bool) -> HubSnapshot {
        {
            let mut s = self.state.write().unwrap();
            s.keep_awake = on;
            self.persist(&s);
        }
        self.snapshot()
    }

    fn wants_awake(&self) -> bool {
        let s = self.state.read().unwrap();
        s.keep_awake
            && (!s.connected_remotes.is_empty() || self.web_remotes.load(Ordering::SeqCst) > 0)
    }

    /// The paired phone that holds `key`, while phones are allowed.
    fn remote_for_key(&self, key: &str) -> Option<String> {
        if !self.state.read().unwrap().phone_remote {
            return None;
        }
        let keys = self.remote_keys.read().unwrap();
        keys.iter()
            .find(|(_, k)| k.as_str() == key)
            .map(|(id, _)| id.clone())
    }

    /// The Tailscale address of a peer, matched by address or else by name.
    fn tailnet_address(&self, address: &str, name: &str) -> Option<String> {
        let (host, port) = address.rsplit_once(':')?;
        let peers = self.tailscale_peers.read().unwrap();
        if peers.iter().any(|t| t.ip == host) {
            return Some(address.to_string());
        }
        let name = plain_name(name);
        peers
            .iter()
            .find(|t| !name.is_empty() && plain_name(&t.name) == name)
            .and_then(|t| {
                let ip = t.ip.parse().ok()?;
                Some(SocketAddr::new(ip, port.parse().ok()?).to_string())
            })
    }

    /// Answers the pairing request shown to the user.
    pub fn respond_pairing(&self, request_id: u64, approve: bool) -> HubSnapshot {
        let sender = {
            let mut pending = self.pending_approval.lock().unwrap();
            match pending.take() {
                Some((id, sender)) if id == request_id => Some(sender),
                other => {
                    *pending = other;
                    None
                }
            }
        };
        if let Some(sender) = sender {
            let _ = sender.send(approve);
            self.state.write().unwrap().pairing_request = None;
        }
        self.snapshot()
    }

    fn pair_ack(&self, secret: Option<String>, message: &str) -> WireMessage {
        let s = self.state.read().unwrap();
        WireMessage::PairAck(PairAckPayload {
            accepted: secret.is_some(),
            device_name: s.device_name.clone(),
            host_os: s.host_os.clone(),
            resolution: s.local_resolution.clone(),
            message: message.into(),
            secret,
            protocol: PROTOCOL_VERSION,
            share_only: false,
            remote: false,
        })
    }

    pub fn handle_app_handoff(&self, req: AppHandoffRequest) -> WireMessage {
        if !is_web_url(&req.url) {
            return WireMessage::AppHandoffRes {
                status: HandoffStatus::Error,
                message: "Only http and https links can be opened".into(),
            };
        }
        let outcome = self.driver.handoff_open_url(&req);
        let mut s = self.state.write().unwrap();
        s.handoff_warning = if outcome.status == HandoffStatus::AppNotFound {
            Some(HandoffWarning {
                app_name: req.app_name,
                url: req.url,
                message: outcome.message.clone(),
            })
        } else {
            None
        };
        WireMessage::AppHandoffRes {
            status: outcome.status,
            message: outcome.message,
        }
    }

    /// The hub's button and a window dragged to the border: the front tab goes
    /// to the connected device.
    pub async fn send_active_browser_to_peer(self: &Arc<Self>) -> HubSnapshot {
        let worker = Arc::clone(self);
        let page =
            tokio::task::spawn_blocking(move || worker.driver.extract_active_browser_handoff())
                .await
                .ok()
                .flatten();
        let target = {
            let s = self.state.read().unwrap();
            s.peers
                .iter()
                .find(|p| p.connected && p.paired)
                .map(|p| p.id.clone())
        };
        let (Some(req), Some(target)) = (page, target) else {
            return self.snapshot();
        };
        match self.deliver_tab(&target, &req).await {
            Ok((HandoffStatus::AppNotFound, message)) => {
                self.state.write().unwrap().handoff_warning = Some(HandoffWarning {
                    app_name: req.app_name,
                    url: req.url,
                    message,
                });
            }
            Ok((HandoffStatus::Opened, _)) => self.state.write().unwrap().handoff_warning = None,
            Ok((_, message)) | Err(message) => {
                self.fail(message);
            }
        }
        self.snapshot()
    }

    pub fn dismiss_warning(&self) -> HubSnapshot {
        let mut s = self.state.write().unwrap();
        s.handoff_warning = None;
        s.clone()
    }

    pub fn dismiss_error(&self) -> HubSnapshot {
        let mut s = self.state.write().unwrap();
        s.last_error = None;
        s.clone()
    }

    /// Registers how warp animations are drawn.
    pub fn set_effect_handler(&self, handler: impl Fn(WarpEffect) + Send + Sync + 'static) {
        let _ = self.effects.set(Box::new(handler));
    }

    /// Runs one step of the KVM state machine, then performs what it asked for.
    /// No lock is held while acting, because moving the pointer can call back
    /// into the input hook.
    fn with_kvm<T: KvmStep>(self: &Arc<Self>, step: impl FnOnce(&mut Kvm, &Ctx) -> T) -> bool {
        if self.is_paused() {
            return false;
        }
        let (peers, primary, secondary, tab, text, window_ms, shared_control, resistance) = {
            let s = self.state.read().unwrap();
            let peers: Vec<PeerView> = s
                .peers
                .iter()
                .filter(|p| p.connected && p.paired)
                .map(|p| PeerView {
                    id: p.id.clone(),
                    edge: p.edge,
                    name: p.name.clone(),
                    keys: wire_keys(p.key_map.as_ref(), &s.host_os, &p.os),
                    options: p.keyboard.clone(),
                    windows_keys: windows_keys(&s.host_os, &p.os),
                })
                .collect();
            (
                peers,
                s.switch_trigger.clone(),
                s.secondary_hotkey.clone(),
                s.tab_send.shortcut.clone(),
                s.tab_send.text_shortcut.clone(),
                s.double_click_window_ms,
                s.shared_control,
                s.edge_resistance.resistance(),
            )
        };
        let [primary, secondary, tab, text] = if self.recording_shortcut() {
            std::array::from_fn(|_| SwitchTrigger::Disabled)
        } else {
            [primary, secondary, tab, text]
        };
        // Cmd on macOS, else Ctrl.
        let command = if self.driver.host_os() == "macos" {
            8
        } else {
            1
        };
        let screens = self.screens.read().unwrap().clone();
        let ctx = Ctx {
            screens: &screens,
            peers: &peers,
            primary: &primary,
            secondary: &secondary,
            tab: &tab,
            text: &text,
            window_ms,
            cursor: self.driver.cursor_position(),
            shared_control,
            command,
        };
        let natural = self.driver.natural_scrolling();
        let result = {
            let mut kvm = self.kvm.lock().unwrap();
            kvm.resistance = resistance;
            kvm.natural = natural;
            step(&mut kvm, &ctx)
        };
        let (swallow, actions) = result.into_parts();
        self.perform(actions);
        swallow
    }

    pub(crate) fn is_paused(&self) -> bool {
        self.paused.load(Ordering::SeqCst)
    }

    /// Game mode pauses at once and until it is turned off, here and on
    /// connected computers.
    pub fn set_game_mode(self: &Arc<Self>, on: bool) -> HubSnapshot {
        {
            let mut s = self.state.write().unwrap();
            s.game_mode = on;
            s.game_mode_rev = s.game_mode_rev.saturating_add(1);
            self.persist(&s);
        }
        if !on {
            self.games.lock().unwrap().resume();
            // Each peer says again if it is still playing.
            self.peer_games.lock().unwrap().clear();
        }
        self.apply_pause();
        self.send_game_state();
        self.snapshot()
    }

    /// Ends any pause, which turns game mode off.
    pub fn resume_from_game(self: &Arc<Self>) -> HubSnapshot {
        self.set_game_mode(false)
    }

    fn choose_game(self: &Arc<Self>, choice: GameChoice) {
        self.games.lock().unwrap().choose(choice);
        self.apply_pause();
        self.send_game_state();
    }

    fn observe_games(self: &Arc<Self>, running: &[Game]) {
        let (notice, changed) = {
            let mut games = self.games.lock().unwrap();
            let before = games.paused_for().map(str::to_string);
            let notice = games.observe(running);
            (notice, before.as_deref() != games.paused_for())
        };
        self.apply_pause();
        if changed {
            self.send_game_state();
        }
        // With game mode on it is paused already, so there is nothing to ask.
        if let Some(notice) = notice.filter(|_| !self.state.read().unwrap().game_mode) {
            self.driver.show_game_notice(&notice);
        }
    }

    /// This device's switch and game, as peers are told them.
    fn game_state(&self) -> WireMessage {
        let (on, rev) = {
            let s = self.state.read().unwrap();
            (s.game_mode, s.game_mode_rev)
        };
        let game = self.games.lock().unwrap().paused_for().map(str::to_string);
        WireMessage::GameState { on, rev, game }
    }

    /// Takes a connected peer's switch and game.
    fn apply_game_state(self: &Arc<Self>, peer_id: &str, on: bool, rev: u64, game: Option<String>) {
        if !self.accepts(peer_id) {
            return;
        }
        let (adopt, stale) = {
            let mut s = self.state.write().unwrap();
            let stale = rev < s.game_mode_rev;
            let adopt = game::supersedes((on, rev), (s.game_mode, s.game_mode_rev));
            if adopt {
                s.game_mode = on;
                s.game_mode_rev = rev;
                self.persist(&s);
            }
            (adopt, stale)
        };
        if adopt && !on {
            self.games.lock().unwrap().resume();
        }
        // A peer that has not seen the latest change may still report a game
        // that the change ended.
        if !stale {
            self.peer_games
                .lock()
                .unwrap()
                .report(peer_id, game, Instant::now());
        }
        self.apply_pause();
    }

    /// Tells every connected computer, and takes what each one answers.
    fn send_game_state(self: &Arc<Self>) {
        let Some(runtime) = self.runtime.get() else {
            return;
        };
        let peers: Vec<(String, String, String)> = {
            let s = self.state.read().unwrap();
            s.peers
                .iter()
                .filter(|p| p.paired && p.auto_connect && !p.share_only)
                .filter_map(|p| Some((p.id.clone(), p.address.clone(), self.peer_key(&p.id)?)))
                .collect()
        };
        let msg = self.game_state();
        for (id, addr, key) in peers {
            let eng = Arc::clone(self);
            let msg = msg.clone();
            runtime.spawn(async move {
                // Older builds and absent devices do not answer; the next
                // check tries again.
                if let Ok((WireMessage::GameState { on, rev, game }, _)) =
                    authenticated_roundtrip(&addr, &key, &msg, 1500).await
                {
                    eng.apply_game_state(&id, on, rev, game);
                }
            });
        }
    }

    /// Repeats the state, and ends a pause whose peer has gone.
    fn sync_game_state(self: &Arc<Self>) {
        self.peer_games
            .lock()
            .unwrap()
            .expire(Instant::now(), |id| self.accepts(id));
        self.apply_pause();
        self.send_game_state();
    }

    /// Brings everything in line with game mode and the games being played.
    fn apply_pause(self: &Arc<Self>) {
        let _one_at_a_time = self.pause_lock.lock().unwrap();
        let local = self.games.lock().unwrap().paused_for().map(str::to_string);
        let remote = self
            .peer_games
            .lock()
            .unwrap()
            .first()
            .map(|(id, game)| (id.to_string(), game.to_string()));
        let pause = {
            let mut s = self.state.write().unwrap();
            let game = local.or_else(|| {
                let (id, game) = remote?;
                let peer = s.peers.iter().find(|p| p.id == id)?;
                Some(format!("{game} on {}", peer.name))
            });
            let pause = s.game_mode || game.is_some();
            s.paused_game = game;
            pause
        };
        if pause == self.is_paused() {
            return;
        }
        if pause {
            // First hand the pointer and every held input back.
            self.with_kvm(|kvm, ctx| kvm.pause(ctx));
            self.paused.store(true, Ordering::SeqCst);
        } else {
            // What was copied during the pause stays here.
            *self.last_clipboard.write().unwrap() = self.driver.get_clipboard_text();
            self.paused.store(false, Ordering::SeqCst);
        }
        self.driver.set_input_hooks_paused(pause);
    }

    fn link_lost(&self, peer_id: &str) {
        let actions = self.kvm.lock().unwrap().on_link_lost(peer_id);
        self.perform_local(actions);
    }

    fn abandon(&self, peer_id: &str) {
        let actions = self.kvm.lock().unwrap().abandon(peer_id);
        self.perform_local(actions);
    }

    fn request_tab_picker(self: &Arc<Self>) {
        if let Some(runtime) = self.runtime.get() {
            let eng = Arc::clone(self);
            runtime.spawn(async move { eng.open_tab_picker().await });
        }
    }

    fn request_text_picker(self: &Arc<Self>) {
        if let Some(runtime) = self.runtime.get() {
            let eng = Arc::clone(self);
            runtime.spawn(async move { eng.open_text_picker().await });
        }
    }

    fn perform(self: &Arc<Self>, mut actions: Vec<Action>) {
        if actions.contains(&Action::SendText) {
            actions.retain(|a| *a != Action::SendText);
            self.request_text_picker();
        }
        if actions.contains(&Action::SendTab) {
            actions.retain(|a| *a != Action::SendTab);
            self.request_tab_picker();
        }
        if actions.contains(&Action::Handoff) {
            actions.retain(|a| *a != Action::Handoff);
            if let Some(runtime) = self.runtime.get() {
                let eng = Arc::clone(self);
                runtime.spawn(async move {
                    let _ = eng.send_active_browser_to_peer().await;
                });
            }
        }
        self.perform_local(actions);
    }

    /// Files what the state machine noted. Call without the `kvm` lock held.
    fn count(&self) {
        let tallies = std::mem::take(&mut self.kvm.lock().unwrap().tallies);
        for tally in tallies {
            self.tally(tally);
        }
    }

    fn tally(&self, tally: Tally) {
        self.stats.lock().unwrap().record(tally, now_epoch_ms());
    }

    pub fn stats(&self, day_starts: &[u64]) -> StatsSnapshot {
        self.stats
            .lock()
            .unwrap()
            .snapshot(day_starts, now_epoch_ms())
    }

    pub fn set_saved_seconds(&self, values: SavedSeconds) {
        let mut stats = self.stats.lock().unwrap();
        stats.set_values(values, now_epoch_ms());
        stats.flush();
    }

    pub fn reset_stats(&self) {
        let mut stats = self.stats.lock().unwrap();
        stats.reset(now_epoch_ms());
        stats.flush();
    }

    /// Fetches the counts of each connected device, so both show the sum.
    async fn sync_stats(&self) {
        let peers: Vec<(String, String, String)> = {
            let s = self.state.read().unwrap();
            s.peers
                .iter()
                .filter(|p| p.connected && p.paired)
                .filter_map(|p| Some((p.name.clone(), p.address.clone(), self.peer_key(&p.id)?)))
                .collect()
        };
        for (name, address, key) in peers {
            let reply = tokio::time::timeout(Duration::from_secs(5), async {
                let mut stream = auth::connect(&address, &key, Duration::from_secs(2))
                    .await
                    .ok()?;
                auth::write_frame(&mut stream, &WireMessage::StatsReq)
                    .await
                    .ok()?;
                auth::read_frame(&mut stream, 4 * 1024 * 1024).await.ok()
            })
            .await;
            // A device with an older build just hangs up.
            if let Ok(Some(WireMessage::StatsRes { json })) = reply {
                self.stats
                    .lock()
                    .unwrap()
                    .absorb(&json, &name, now_epoch_ms());
            }
        }
    }

    /// Saves counts not yet on disk.
    pub fn flush_stats(&self) {
        self.stats.lock().unwrap().flush();
    }

    fn perform_local(&self, actions: Vec<Action>) {
        self.count();
        for action in actions {
            match action {
                Action::ToTarget(peer_id, msg) => {
                    if let Some(tx) = self.kvm_tx.read().unwrap().as_ref() {
                        let _ = tx.send((peer_id, msg));
                    }
                }
                Action::ToController(peer_id, msg) => {
                    if let Some((id, tx)) = self.controller_link.lock().unwrap().as_ref() {
                        if *id == peer_id {
                            let _ = tx.send(msg);
                        }
                    }
                }
                Action::Lock(locked) => {
                    let _ = self.driver.set_cursor_locked(locked);
                }
                Action::SetCursor(x, y) => {
                    let _ = self.driver.set_cursor_position(x, y);
                }
                Action::Active(peer_id) => {
                    self.state.write().unwrap().active_pointer_peer_id = peer_id;
                }
                Action::Effect(effect) => {
                    let (sound, volume) = {
                        let s = self.state.read().unwrap();
                        (s.warp_sound, s.warp_volume)
                    };
                    if !effect.entering && sound && volume > 0 {
                        self.driver.play_warp_sound(volume);
                    }
                    if let Some(handler) = self.effects.get() {
                        handler(effect);
                    }
                }
                Action::Handoff | Action::SendTab | Action::SendText => {}
                Action::Move(dx, dy) => {
                    let _ = self.driver.inject_mouse_rel(dx, dy);
                }
                Action::Button(button, down) => {
                    let _ = self.driver.inject_mouse_button(button, down);
                }
                Action::Key(hid, modifiers, down) => {
                    let _ = self.driver.inject_key(hid, modifiers, down);
                }
                Action::Wheel(dx, dy) => {
                    let _ = self.driver.inject_wheel(dx, dy);
                }
                Action::MoveTo(x_norm, y_norm) => {
                    let _ = self.driver.inject_mouse_abs(x_norm, y_norm);
                }
                Action::Text(text) => {
                    let _ = self.driver.inject_text(&text);
                }
                Action::Replay(combo) => {
                    // The left-hand Ctrl, Shift, Alt and Cmd/Win, by bit.
                    let held: Vec<(u16, u8)> = (0..4)
                        .map(|i| (0xE0 + i, 1u8 << i))
                        .filter(|(_, bit)| combo.modifiers & bit != 0)
                        .collect();
                    let mut flags = 0;
                    for &(hid, bit) in &held {
                        flags |= bit;
                        let _ = self.driver.inject_key(hid, flags, true);
                    }
                    let _ = self.driver.inject_key(combo.hid_usage, flags, true);
                    let _ = self.driver.inject_key(combo.hid_usage, flags, false);
                    for &(hid, bit) in held.iter().rev() {
                        flags &= !bit;
                        let _ = self.driver.inject_key(hid, flags, false);
                    }
                }
                Action::SendClipboard(peer_id) => {
                    // Ahead of the poll, so that the paste that follows has it.
                    if !self.state.read().unwrap().clipboard_sync {
                        continue;
                    }
                    if let Some(text) = self.driver.get_clipboard_text() {
                        *self.last_clipboard.write().unwrap() = Some(text.clone());
                        if let Some(tx) = self.kvm_tx.read().unwrap().as_ref() {
                            let msg = WireMessage::ClipboardText { fetch: false, text };
                            let _ = tx.send((peer_id, msg));
                        }
                    }
                }
            }
        }
    }

    /// Input arriving from a device that controls this one.
    fn on_controller_message(&self, peer_id: &str, msg: WireMessage) {
        let natural = self.driver.natural_scrolling();
        let (from_os, to_os, speed, scroll_direction, scroll_speed) = {
            let s = self.state.read().unwrap();
            let peer = s.peers.iter().find(|p| p.id == peer_id);
            let from = peer.map(|p| p.os.clone()).unwrap_or_default();
            let speed = peer.filter(|_| s.match_pointer_speed).map(|p| {
                let percent = p
                    .pointer_speed
                    .unwrap_or_else(|| automatic_pointer_speed(&s.local_resolution, &p.resolution));
                f64::from(percent) / 100.0
            });
            let direction = peer.filter(|p| p.scroll_local_direction).map(|_| natural);
            let scroll = peer
                .and_then(|p| p.scroll_speed)
                .map(|percent| f64::from(percent) / 100.0);
            (from, s.host_os.clone(), speed, direction, scroll)
        };
        let screens = self.screens.read().unwrap().clone();
        let cursor = self.driver.cursor_position();
        let resistance = self.state.read().unwrap().edge_resistance.resistance();
        let actions = {
            let mut kvm = self.kvm.lock().unwrap();
            kvm.resistance = resistance;
            kvm.speed = speed;
            kvm.scroll_direction = scroll_direction;
            kvm.scroll_speed = scroll_speed;
            kvm.on_controller(peer_id, msg, (&from_os, &to_os), &screens, cursor)
        };
        self.perform_local(actions);
    }

    /// Delivers pending changes and keeps wanted links alive.
    async fn check_links(self: &Arc<Self>, misses: &mut HashMap<String, u8>) {
        let peers: Vec<(String, String, String, bool)> = {
            let s = self.state.read().unwrap();
            s.peers
                .iter()
                .filter(|p| p.paired && (p.auto_connect || p.sync_pending))
                .filter_map(|p| {
                    let key = self.peer_key(&p.id)?;
                    Some((p.id.clone(), p.address.clone(), key, p.sync_pending))
                })
                .collect()
        };
        let mut checks = tokio::task::JoinSet::new();
        for (id, addr, key, pending) in peers {
            let eng = Arc::clone(self);
            checks.spawn(async move {
                if pending {
                    let ok = eng.deliver_link_state(&id).await.is_ok();
                    return (id, ok);
                }
                let beat = WireMessage::Heartbeat {
                    ts_ms: now_epoch_ms(),
                };
                let ok = match authenticated_roundtrip(&addr, &key, &beat, 1500).await {
                    Err(e) if e == auth::REJECTED => {
                        eng.apply_link_state(&id, LinkStatus::Unpaired, None);
                        eng.fail(format!("A device {e}"));
                        true
                    }
                    Ok((WireMessage::HeartbeatAck { .. }, rtt)) => {
                        let mut s = eng.state.write().unwrap();
                        if let Some(p) = s.peers.iter_mut().find(|p| p.id == id && p.auto_connect) {
                            p.connected = true;
                            p.latency_ms = rtt;
                            p.last_seen_epoch_ms = now_epoch_ms();
                        }
                        true
                    }
                    // The other user disconnected.
                    Ok((WireMessage::LinkState { state, edge }, _)) => {
                        eng.apply_link_state(&id, state, edge);
                        true
                    }
                    _ => false,
                };
                (id, ok)
            });
        }
        while let Some(Ok((id, ok))) = checks.join_next().await {
            if ok {
                misses.remove(&id);
                continue;
            }
            let count = misses.entry(id.clone()).or_insert(0);
            *count = count.saturating_add(1);
            if *count >= 2 {
                if let Some(p) = self
                    .state
                    .write()
                    .unwrap()
                    .peers
                    .iter_mut()
                    .find(|p| p.id == id)
                {
                    p.connected = false;
                }
                self.link_lost(&id);
            }
        }
    }

    fn id_for_key(&self, key: &str) -> Option<String> {
        self.peer_keys
            .read()
            .unwrap()
            .iter()
            .find(|(_, k)| *k == key)
            .map(|(id, _)| id.clone())
    }
}

/// What a state machine step returns: whether to swallow, and what to do.
trait KvmStep {
    fn into_parts(self) -> (bool, Vec<Action>);
}

impl KvmStep for Vec<Action> {
    fn into_parts(self) -> (bool, Vec<Action>) {
        (false, self)
    }
}

impl KvmStep for (bool, Vec<Action>) {
    fn into_parts(self) -> (bool, Vec<Action>) {
        self
    }
}

fn next_peer_id(peers: &[PeerDevice]) -> String {
    let next = peers
        .iter()
        .filter_map(|p| p.id.strip_prefix("peer-")?.parse::<u32>().ok())
        .max()
        .unwrap_or(0)
        + 1;
    format!("peer-{next}")
}

pub fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub fn normalize_kvm_addr(input: &str, default_port: u16) -> Option<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.parse::<SocketAddr>().is_ok() {
        return Some(trimmed.to_string());
    }
    if let Ok(ip) = trimmed.parse::<std::net::IpAddr>() {
        return Some(match ip {
            std::net::IpAddr::V4(v4) => format!("{v4}:{default_port}"),
            std::net::IpAddr::V6(v6) => format!("[{v6}]:{default_port}"),
        });
    }
    if let Some((host, port)) = trimmed.rsplit_once(':') {
        if !host.is_empty() && !host.contains(':') && port.parse::<u16>().is_ok() {
            return Some(trimmed.to_string());
        }
    }
    Some(format!("{trimmed}:{default_port}"))
}

pub fn subnet_broadcasts(ips: &[String], discovery_port: u16) -> Vec<SocketAddr> {
    let mut out = vec![SocketAddr::from(([255, 255, 255, 255], discovery_port))];
    for ip_str in ips {
        if let Ok(ip) = ip_str.parse::<Ipv4Addr>() {
            let [a, b, c, _] = ip.octets();
            let bcast = SocketAddr::from(([a, b, c, 255], discovery_port));
            if !out.contains(&bcast) {
                out.push(bcast);
            }
        }
    }
    out
}

async fn tcp_roundtrip(
    addr: &str,
    msg: &WireMessage,
    timeout_ms: u64,
) -> Result<(WireMessage, u32), String> {
    let timeout = Duration::from_millis(timeout_ms);
    let frame = msg.encode().map_err(|e| e.to_string())?;
    let mut stream = tokio::time::timeout(timeout, TcpStream::connect(addr))
        .await
        .map_err(|_| "connection timed out".to_string())?
        .map_err(|e| e.to_string())?;

    let t0 = Instant::now();
    let len = (frame.len() as u32).to_le_bytes();
    tokio::time::timeout(timeout, async {
        stream.write_all(&len).await?;
        stream.write_all(&frame).await?;
        let mut rlen = [0u8; 4];
        stream.read_exact(&mut rlen).await?;
        let sz = u32::from_le_bytes(rlen) as usize;
        if sz == 0 || sz > 65536 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "invalid response length",
            ));
        }
        let mut rbuf = vec![0u8; sz];
        stream.read_exact(&mut rbuf).await?;
        Ok::<Vec<u8>, std::io::Error>(rbuf)
    })
    .await
    .map_err(|_| "response timed out".to_string())?
    .map_err(|e| e.to_string())
    .and_then(|rbuf| WireMessage::decode(&rbuf).map_err(|e| e.to_string()))
    .map(|reply| (reply, t0.elapsed().as_millis().max(1) as u32))
}

/// Sends one control message over a freshly authenticated connection and waits
/// for the reply. The returned time excludes the handshake.
async fn authenticated_roundtrip(
    addr: &str,
    key: &str,
    msg: &WireMessage,
    timeout_ms: u64,
) -> Result<(WireMessage, u32), String> {
    let timeout = Duration::from_millis(timeout_ms);
    let mut stream = auth::connect(addr, key, timeout).await?;
    let t0 = Instant::now();
    let reply = tokio::time::timeout(timeout, async {
        auth::write_frame(&mut stream, msg).await?;
        auth::read_frame(&mut stream, 65536).await
    })
    .await
    .map_err(|_| "response timed out".to_string())??;
    Ok((reply, t0.elapsed().as_millis().max(1) as u32))
}

/// Whether `ip` belongs to a LAN, VPN or Tailscale network. Pairing requests
/// from the public internet are never shown to the user.
fn is_private_network(ip: &str) -> bool {
    match ip.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(v4)) => {
            v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || (v4.octets()[0] == 100 && (64..128).contains(&v4.octets()[1]))
        }
        Ok(std::net::IpAddr::V6(v6)) => {
            v6.is_loopback() || matches!(v6.segments()[0] & 0xffc0, 0xfc00..=0xfdc0 | 0xfe80)
        }
        Err(_) => false,
    }
}

/// LAN and Tailscale addresses for phones, in the order the selected network
/// mode prefers. Tailscale's name stays the same when networks change.
fn phone_addresses(s: &HubSnapshot, tailnet_ips: &[String]) -> Vec<String> {
    let mut lan: Vec<String> = vec![s.selected_lan_ip.clone()];
    lan.extend(s.lan_interfaces.iter().cloned());
    let mut tailnet = Vec::new();
    if !tailnet_ips.is_empty() {
        tailnet.push(s.tailscale_address.clone());
        tailnet.extend(tailnet_ips.iter().cloned());
    }
    let (first, second) = match s.transport_mode {
        TransportMode::Tailscale => (tailnet, lan),
        TransportMode::LanVpn => (lan, tailnet),
    };
    let mut all = Vec::new();
    for host in first.into_iter().chain(second) {
        let address = format!("{host}:7445");
        if !host.is_empty() && host != "127.0.0.1" && !all.contains(&address) {
            all.push(address);
        }
    }
    all
}

fn is_tailnet(host: &str) -> bool {
    host.ends_with(".ts.net")
        || host
            .parse::<Ipv4Addr>()
            .is_ok_and(|ip| ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1]))
}

fn host_of(address: &str) -> &str {
    address.rsplit_once(':').map_or(address, |(host, _)| host)
}

/// Every other address in the /24 around each local address.
fn lan_targets(own: &[String], port: u16) -> Vec<String> {
    let mut targets = Vec::new();
    for ip in own.iter().filter_map(|ip| ip.parse::<Ipv4Addr>().ok()) {
        if ip.is_loopback() || ip.is_link_local() {
            continue;
        }
        let [a, b, c, mine] = ip.octets();
        targets.extend(
            (1..=254u8)
                .filter(|n| *n != mine)
                .map(|n| format!("{a}.{b}.{c}.{n}:{port}")),
        );
    }
    targets.sort();
    targets.dedup();
    targets
}

async fn sweep(eng: &Arc<CoreEngine>) {
    refresh_lan_addresses(eng).await;
    refresh_tailscale_peers(eng).await;
    let port = eng.kvm_port();
    let interfaces = eng.state.read().unwrap().lan_interfaces.clone();
    // Windows takes about two seconds to report a refused connection.
    let mut targets: Vec<(String, u64)> = lan_targets(&interfaces, port)
        .into_iter()
        .map(|addr| (addr, 900))
        .collect();
    targets.extend(tailnet_targets(eng, port).into_iter().map(|a| (a, 3000)));
    {
        let mut s = eng.state.write().unwrap();
        s.scan_done = 0;
        s.scan_total = targets.len() as u32;
    }
    let limit = Arc::new(tokio::sync::Semaphore::new(64));
    let mut tasks = tokio::task::JoinSet::new();
    for (addr, timeout_ms) in targets {
        let eng = Arc::clone(eng);
        let limit = Arc::clone(&limit);
        tasks.spawn(async move {
            let _permit = limit.acquire_owned().await;
            eng.probe(addr, timeout_ms).await;
        });
    }
    while tasks.join_next().await.is_some() {
        eng.state.write().unwrap().scan_done += 1;
    }
}

fn tailnet_targets(eng: &CoreEngine, port: u16) -> Vec<String> {
    eng.tailscale_peers
        .read()
        .unwrap()
        .iter()
        .filter(|t| is_computer(&t.os))
        .filter_map(|t| Some(SocketAddr::new(t.ip.parse().ok()?, port).to_string()))
        .collect()
}

fn is_computer(os: &str) -> bool {
    os.eq_ignore_ascii_case("windows") || os.eq_ignore_ascii_case("macos")
}

/// Device names differ slightly between sources ("Emre’s MacBook Air" and
/// "Emres-MacBook-Air.local").
fn plain_name(name: &str) -> String {
    name.trim_end_matches(".local")
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect::<String>()
        .to_lowercase()
}

async fn refresh_tailscale_peers(eng: &Arc<CoreEngine>) {
    let worker = Arc::clone(eng);
    let found = tokio::task::spawn_blocking(move || {
        (
            worker.driver.tailscale_address().unwrap_or_default(),
            worker.driver.tailscale_peers(),
        )
    })
    .await;
    if let Ok((address, peers)) = found {
        *eng.tailscale_peers.write().unwrap() = peers;
        let mut s = eng.state.write().unwrap();
        s.tailscale_address = address;
        CoreEngine::rebuild_share_url(&mut s);
    }
}

/// Follows network changes such as joining a VPN or another Wi-Fi.
async fn refresh_lan_addresses(eng: &Arc<CoreEngine>) {
    let worker = Arc::clone(eng);
    let Ok(ips) = tokio::task::spawn_blocking(move || worker.driver.list_lan_ips()).await else {
        return;
    };
    let mut s = eng.state.write().unwrap();
    if s.lan_interfaces != ips {
        if !ips.contains(&s.selected_lan_ip) {
            s.selected_lan_ip = ips.first().cloned().unwrap_or_else(|| "127.0.0.1".into());
        }
        s.lan_interfaces = ips;
        CoreEngine::rebuild_share_url(&mut s);
    }
}

/// Holds an approval-pairing request open until the user answers it, the time
/// runs out, or the requesting device disconnects.
async fn await_approval(
    eng: &Arc<CoreEngine>,
    stream: &TcpStream,
    remote_ip: &str,
    req: PairHelloPayload,
) -> WireMessage {
    let refusal = if req.remote && !eng.state.read().unwrap().phone_remote {
        Some("Phone connections are turned off on that computer")
    } else if !is_private_network(remote_ip) {
        Some("Pairing is only allowed from your local network, VPN or Tailscale")
    } else if req.device_name == eng.state.read().unwrap().device_name {
        Some("Both devices have the same name; rename one and pair again")
    } else {
        None
    };
    if let Some(message) = refusal {
        return eng.pair_ack(None, message);
    }

    let (sender, receiver) = oneshot::channel();
    let id = eng.next_request_id.fetch_add(1, Ordering::Relaxed);
    {
        let mut pending = eng.pending_approval.lock().unwrap();
        if pending.is_some() {
            return eng.pair_ack(None, "Another pairing request is waiting on that device");
        }
        *pending = Some((id, sender));
    }
    eng.state.write().unwrap().pairing_request = Some(PairingRequest {
        id,
        device_name: req.device_name.clone(),
        host_os: req.host_os.clone(),
        address: remote_ip.to_string(),
        share_only: req.share_only && !req.remote,
        remote: req.remote,
    });

    let mut probe = [0u8; 1];
    let answer = tokio::select! {
        answer = tokio::time::timeout(APPROVAL_TIMEOUT, receiver) => answer.ok().and_then(Result::ok),
        // The requester sends nothing while waiting, so this means it left.
        _ = stream.peek(&mut probe) => Some(false),
    };

    {
        let mut pending = eng.pending_approval.lock().unwrap();
        if pending
            .as_ref()
            .is_some_and(|(pending_id, _)| *pending_id == id)
        {
            *pending = None;
        }
    }
    {
        let mut s = eng.state.write().unwrap();
        if s.pairing_request.as_ref().is_some_and(|r| r.id == id) {
            s.pairing_request = None;
        }
    }

    match answer {
        Some(true) if req.remote => {
            let secret = eng.accept_remote(req.device_name);
            match eng.pair_ack(Some(secret), "Paired") {
                WireMessage::PairAck(ack) => WireMessage::PairAck(PairAckPayload {
                    remote: true,
                    ..ack
                }),
                other => other,
            }
        }
        Some(true) => {
            let share_only = req.share_only;
            let secret = {
                let mut s = eng.state.write().unwrap();
                eng.accept_peer(&mut s, remote_ip, req)
            };
            if share_only {
                eng.link_lost(&eng.id_for_key(&secret).unwrap_or_default());
            }
            match eng.pair_ack(Some(secret), "Paired") {
                WireMessage::PairAck(ack) => {
                    WireMessage::PairAck(PairAckPayload { share_only, ..ack })
                }
                other => other,
            }
        }
        Some(false) => eng.pair_ack(None, "The request was declined"),
        None => eng.pair_ack(None, "Nobody answered the request in time"),
    }
}

/// Serves one inbound KVM connection. Only pairing is open to anyone; every other
/// message requires the sender to have proven that it holds a pairing key.
async fn handle_peer_connection(eng: Arc<CoreEngine>, stream: TcpStream, remote_ip: String) {
    let _ = stream.set_nodelay(true);
    let (mut reader, mut writer) = stream.into_split();
    // Replies and return-to-controller notices share one writer.
    let (tx, mut rx) = mpsc::unbounded_channel::<WireMessage>();
    tokio::spawn(async move {
        while let Some(msg) = rx.recv().await {
            if auth::write_frame(&mut writer, &msg).await.is_err() {
                break;
            }
        }
    });

    // The frame this connection last received.
    let mut last_shot = 0;
    let mut challenge: Option<auth::Nonce> = None;
    let mut session_key: Option<String> = None;
    // Set once the other side sends heartbeats here, after which silence means it is gone.
    let mut beating = false;
    loop {
        let max_len = if session_key.is_some() {
            16 * 1024 * 1024
        } else {
            64 * 1024
        };
        let read = auth::read_frame(&mut reader, max_len);
        let read = if beating {
            tokio::time::timeout(CONTROLLER_SILENCE, read)
                .await
                .unwrap_or_else(|_| {
                    tracing::warn!("The controlling device went silent; releasing its input");
                    Err("silent".into())
                })
        } else {
            read.await
        };
        let Ok(msg) = read else {
            break;
        };
        beating |= session_key.is_some() && matches!(msg, WireMessage::Heartbeat { .. });
        let reply = match msg {
            WireMessage::PairHello(hello) if hello.request_approval => {
                Some(await_approval(&eng, reader.as_ref(), &remote_ip, hello).await)
            }
            WireMessage::PairHello(hello) => Some(eng.handle_pair_hello(&remote_ip, &hello)),
            WireMessage::AuthHello => {
                let nonce = auth::random_bytes();
                challenge = Some(nonce);
                Some(WireMessage::AuthChallenge { nonce })
            }
            WireMessage::AuthProof { nonce, mac } => {
                let Some(server_nonce) = challenge.take() else {
                    break;
                };
                session_key = eng
                    .peer_keys
                    .read()
                    .unwrap()
                    .values()
                    .chain(eng.remote_keys.read().unwrap().values())
                    .find(|key| auth::verify_client(key, &server_nonce, &nonce, &mac))
                    .cloned();
                Some(match &session_key {
                    Some(key) => WireMessage::AuthResult {
                        accepted: true,
                        mac: auth::server_proof(key, &server_nonce, &nonce),
                    },
                    None => WireMessage::AuthResult {
                        accepted: false,
                        mac: [0; 32],
                    },
                })
            }
            // Only a phone's own key opens a remote session.
            WireMessage::RemoteSession => {
                let key = session_key.clone().unwrap_or_default();
                let Some(remote_id) = eng.remote_for_key(&key) else {
                    break;
                };
                controller::serve_phone(Arc::clone(&eng), reader, tx, remote_id).await;
                return;
            }
            // A viewer pulls frames one at a time, so none can pile up.
            WireMessage::MirrorStreamToggle {
                enabled: true,
                max_width,
                region,
                ..
            } => match session_key.as_deref().and_then(|k| eng.id_for_key(k)) {
                Some(peer_id) if eng.accepts(&peer_id) => {
                    match eng.screen_frame(max_width, region, last_shot).await {
                        Some((id, frame)) => {
                            last_shot = id;
                            Some(frame)
                        }
                        None => {
                            let (w, h) = eng.driver.main_screen_size();
                            Some(no_picture(w as u16, h as u16))
                        }
                    }
                }
                _ => break,
            },
            WireMessage::PointerReq => {
                match session_key.as_deref().and_then(|k| eng.id_for_key(k)) {
                    Some(peer_id) if eng.accepts(&peer_id) => Some(eng.pointer()),
                    _ => break,
                }
            }
            control => {
                // Looked up per message so that removing a peer cuts it off at once.
                let Some(peer_id) = session_key.as_deref().and_then(|k| eng.id_for_key(k)) else {
                    break;
                };
                if matches!(
                    control,
                    WireMessage::EdgeEnter { .. }
                        | WireMessage::PointerEnter { .. }
                        | WireMessage::Attach { .. }
                ) {
                    *eng.controller_link.lock().unwrap() = Some((peer_id.clone(), tx.clone()));
                }
                dispatch_peer_message(&eng, &peer_id, &remote_ip, control)
            }
        };
        if let Some(reply) = reply {
            if tx.send(reply).is_err() {
                break;
            }
        }
    }

    // If this was the controlling connection, release whatever it was holding.
    let lost = {
        let mut link = eng.controller_link.lock().unwrap();
        match link.as_ref() {
            Some((_, sender)) if sender.same_channel(&tx) => link.take().map(|(id, _)| id),
            _ => None,
        }
    };
    if let Some(peer_id) = lost {
        eng.link_lost(&peer_id);
    }
}

/// Applies a control message from an authenticated peer.
fn dispatch_peer_message(
    eng: &Arc<CoreEngine>,
    peer_id: &str,
    remote_ip: &str,
    msg: WireMessage,
) -> Option<WireMessage> {
    let wanted = eng.accepts(peer_id);
    let off = WireMessage::LinkState {
        state: LinkStatus::Disconnected,
        edge: None,
    };
    match msg {
        WireMessage::LinkState { state, edge } => {
            eng.apply_link_state(peer_id, state, edge);
            let narrowed = eng
                .state
                .read()
                .unwrap()
                .peers
                .iter()
                .any(|p| p.id == peer_id && p.share_only);
            if narrowed && state == LinkStatus::Connected {
                return Some(WireMessage::Role { share_only: true });
            }
            return Some(WireMessage::LinkState { state, edge: None });
        }
        WireMessage::Heartbeat { ts_ms } => {
            if !wanted {
                return Some(off);
            }
            let mut s = eng.state.write().unwrap();
            if let Some(p) = s.peers.iter_mut().find(|p| p.id == peer_id) {
                p.connected = true;
                p.last_seen_epoch_ms = now_epoch_ms();
                // Follow the peer if its address changed.
                if let Some((_, port)) = p.address.rsplit_once(':') {
                    if let (Ok(ip), Ok(port)) = (remote_ip.parse(), port.parse()) {
                        p.address = SocketAddr::new(ip, port).to_string();
                    }
                }
            }
            return Some(WireMessage::HeartbeatAck { ts_ms });
        }
        // Widening takes a new pairing, which this user approves.
        WireMessage::Role { share_only } => {
            if share_only {
                eng.apply_share_only(peer_id);
                if let Some(p) = eng
                    .state
                    .write()
                    .unwrap()
                    .peers
                    .iter_mut()
                    .find(|p| p.id == peer_id)
                {
                    p.sync_pending = false;
                }
            }
            return Some(WireMessage::Role { share_only });
        }
        WireMessage::TextShare { text } => return Some(eng.receive_text(peer_id, text)),
        // Honoured only for a tab this device asked that peer about.
        WireMessage::TabAnswer { id, opened } => {
            eng.tab_answered(peer_id, id, opened);
            return Some(WireMessage::TabAnswer { id, opened });
        }
        // A tab needs only a paired device; the receiver's settings decide.
        WireMessage::AppHandoffReq(req) => return Some(eng.receive_tab(peer_id, req)),
        // Nothing else is accepted while this device is disconnected.
        _ if !wanted => {}
        // Ahead of the pause checks, so that a paused device can be resumed.
        WireMessage::GameState { on, rev, game } => {
            eng.apply_game_state(peer_id, on, rev, game);
            return Some(eng.game_state());
        }
        // Paused for a game: a pointer that arrives goes straight back.
        WireMessage::PointerEnter {
            edge,
            x_norm,
            y_norm,
            seq,
        } if eng.is_paused() => {
            let pos_norm = match edge {
                ScreenEdge::Left | ScreenEdge::Right => y_norm,
                _ => x_norm,
            };
            return Some(WireMessage::EdgeLeave { seq, pos_norm });
        }
        WireMessage::Attach { seq, .. } if eng.is_paused() => {
            return Some(WireMessage::EdgeLeave {
                seq,
                pos_norm: u16::MAX / 2,
            });
        }
        _ if eng.is_paused() => {}
        WireMessage::TabPicker => eng.request_tab_picker(),
        WireMessage::TextPicker => eng.request_text_picker(),
        WireMessage::AppsListReq => return eng.apps_list().map(WireMessage::AppsListRes),
        WireMessage::StatsReq => {
            let share = eng.stats.lock().unwrap().share();
            return share.map(|json| WireMessage::StatsRes { json });
        }
        WireMessage::AppActivate { pid, .. } => {
            eng.spawn_app_command(move |d| d.activate_app(pid));
        }
        WireMessage::AppAction { pid, action } => {
            eng.spawn_app_command(move |d| d.app_action(pid, action));
        }
        WireMessage::ClipboardText { fetch: false, text } => {
            if eng.state.read().unwrap().clipboard_sync {
                *eng.last_clipboard.write().unwrap() = Some(text.clone());
                let _ = eng.driver.set_clipboard_text(&text);
            }
        }
        WireMessage::Claim => {
            eng.with_kvm(|kvm, ctx| kvm.on_claim(peer_id, ctx, Instant::now()));
        }
        input => eng.on_controller_message(peer_id, input),
    }
    None
}

/// How often an open control link is asked whether it is alive.
const LINK_BEAT: Duration = Duration::from_millis(500);
/// A link that leaves a heartbeat unanswered this long is dead.
const LINK_SILENCE: Duration = Duration::from_millis(2500);
/// A send that stalls this long means the same.
const LINK_WRITE: Duration = Duration::from_secs(3);
/// How long the controlled side waits for a controller that sends heartbeats.
const CONTROLLER_SILENCE: Duration = Duration::from_secs(8);

/// An open connection used to control one peer.
struct Outbound {
    target: (String, String),
    writer: OwnedWriteHalf,
    /// When the peer last sent anything.
    heard: Arc<Mutex<Instant>>,
    /// When the oldest heartbeat still unanswered was sent.
    asked: Option<Instant>,
    reader: tokio::task::JoinHandle<()>,
}

impl Outbound {
    /// Sends one message, giving up on a stalled connection.
    async fn send(&mut self, msg: &WireMessage) -> bool {
        matches!(
            tokio::time::timeout(LINK_WRITE, auth::write_frame(&mut self.writer, msg)).await,
            Ok(Ok(()))
        )
    }

    /// Asks the peer to answer; `false` once the link is dead.
    async fn beat(&mut self) -> bool {
        let heard = *self.heard.lock().unwrap();
        if self.asked.is_some_and(|asked| heard >= asked) {
            self.asked = None;
        }
        if self.asked.is_some_and(|a| a.elapsed() > LINK_SILENCE) || self.reader.is_finished() {
            return false;
        }
        self.asked.get_or_insert_with(Instant::now);
        let ts_ms = now_epoch_ms();
        self.send(&WireMessage::Heartbeat { ts_ms }).await
    }
}

impl Drop for Outbound {
    fn drop(&mut self) {
        // A replaced connection must not release the pointer of its successor.
        self.reader.abort();
    }
}

async fn open_outbound(
    eng: &Arc<CoreEngine>,
    peer_id: &str,
    target: (String, String),
) -> Result<Outbound, String> {
    let stream = auth::connect(&target.0, &target.1, Duration::from_millis(1500)).await?;
    let (mut read, writer) = stream.into_split();
    let eng = Arc::clone(eng);
    let id = peer_id.to_string();
    let heard = Arc::new(Mutex::new(Instant::now()));
    let last_heard = Arc::clone(&heard);
    let reader = tokio::spawn(async move {
        while let Ok(msg) = auth::read_frame(&mut read, 64 * 1024).await {
            *last_heard.lock().unwrap() = Instant::now();
            match msg {
                WireMessage::EdgeLeave { seq, pos_norm } => {
                    eng.with_kvm(|kvm, ctx| kvm.on_return(&id, seq, pos_norm, ctx));
                }
                WireMessage::PointerAt {
                    seq,
                    x_norm,
                    y_norm,
                } => {
                    eng.with_kvm(|kvm, ctx| kvm.on_pointer_at(&id, seq, (x_norm, y_norm), ctx));
                }
                WireMessage::AppsListRes(apps) => {
                    let _ = eng.peer_apps.send((id.clone(), apps));
                }
                _ => {}
            }
        }
        eng.abandon(&id);
    });
    Ok(Outbound {
        target,
        writer,
        heard,
        asked: None,
        reader,
    })
}

/// Sends queued messages to the peers this device controls.
async fn forward_to_peers(
    eng: Arc<CoreEngine>,
    mut rx: mpsc::UnboundedReceiver<(String, WireMessage)>,
) {
    let mut links: HashMap<String, Outbound> = HashMap::new();
    // Messages kept while a dead link's backlog was thrown away.
    let mut kept = VecDeque::new();
    let mut tick = tokio::time::interval(LINK_BEAT);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        let next = match kept.pop_front() {
            Some(next) => Some(next),
            None => tokio::select! {
                next = rx.recv() => match next {
                    Some(next) => Some(next),
                    None => break,
                },
                _ = tick.tick() => None,
            },
        };
        let mut dead = Vec::new();
        if let Some((peer_id, msg)) = next {
            let target = {
                let s = eng.state.read().unwrap();
                s.peers
                    .iter()
                    .find(|p| p.id == peer_id && p.connected)
                    .and_then(|p| Some((p.address.clone(), eng.peer_key(&p.id)?)))
            };
            let Some(target) = target else {
                links.remove(&peer_id);
                eng.abandon(&peer_id);
                continue;
            };
            let stale = links
                .get(&peer_id)
                .is_none_or(|l| l.target != target || l.reader.is_finished());
            if stale {
                links.remove(&peer_id);
                match open_outbound(&eng, &peer_id, target).await {
                    Ok(link) => {
                        links.insert(peer_id.clone(), link);
                    }
                    Err(e) => {
                        tracing::warn!("Could not reach the other device: {e}");
                        eng.abandon(&peer_id);
                        eng.fail(format!("Could not reach the other device: {e}"));
                        continue;
                    }
                }
            }
            if let Some(link) = links.get_mut(&peer_id) {
                if !link.send(&msg).await {
                    dead.push(peer_id);
                }
            }
        } else {
            for (peer_id, link) in &mut links {
                if !link.beat().await {
                    dead.push(peer_id.clone());
                }
            }
        }
        for peer_id in dead {
            tracing::warn!("The control link stopped answering; releasing the pointer");
            links.remove(&peer_id);
            eng.abandon(&peer_id);
            // Old movements and keys must not arrive on the next connection.
            while let Ok(queued) = rx.try_recv() {
                if queued.0 != peer_id {
                    kept.push_back(queued);
                }
            }
            kept.retain(|(id, _)| *id != peer_id);
        }
    }
}

fn config_path() -> Option<PathBuf> {
    #[cfg(test)]
    {
        None
    }
    #[cfg(not(test))]
    {
        dirs::config_dir().map(|d| d.join("InputInSync").join("config.json"))
    }
}

fn load_config() -> PersistedConfig {
    let Some(path) = config_path() else {
        return PersistedConfig::default();
    };
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_config(cfg: &PersistedConfig) {
    let Some(path) = config_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(cfg) {
        let _ = std::fs::write(path, json);
    }
}

fn generate_token() -> String {
    let bytes: [u8; 12] = rand::rng().random();
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[derive(Deserialize)]
struct AuthQuery {
    t: Option<String>,
}

/// Starts the embedded HTTP + WebSocket server for the Mobile Web Controller.
pub async fn serve_mobile_controller(engine: Arc<CoreEngine>, addr: SocketAddr) {
    let app = Router::new()
        .route("/", get(mobile_index))
        .route("/ws", get(ws_handler))
        .with_state(engine);

    if let Ok(listener) = TcpListener::bind(addr).await {
        tracing::info!(%addr, "Mobile Web Controller listening");
        let _ = axum::serve(listener, app).await;
    }
}

/// Starts local KVM input hook, outbound peer forwarder, clipboard sync, and LAN discovery.
pub async fn serve_kvm_peer_network(engine: Arc<CoreEngine>, kvm_port: u16, discovery_port: u16) {
    let _ = engine.runtime.set(Handle::current());
    let _ = engine.kvm_port.set(kvm_port);
    let (tx, rx) = mpsc::unbounded_channel::<(String, WireMessage)>();
    *engine.kvm_tx.write().unwrap() = Some(tx.clone());
    tokio::spawn(forward_to_peers(Arc::clone(&engine), rx));

    *engine.screens.write().unwrap() = engine.driver.screens();
    engine.driver.stay_responsive();
    // Development builds must not become the login item.
    if !cfg!(debug_assertions) {
        engine.prepare_login_item();
    }

    let hook_engine = Arc::clone(&engine);
    let hook: KvmHookCallback = Arc::new(move |event| {
        hook_engine.with_kvm(|kvm, ctx| kvm.on_hook(event, ctx, Instant::now()))
    });
    let app_engine = Arc::clone(&engine);
    let app_hook: AppInputCallback =
        Arc::new(move |input| app_engine.with_kvm(|kvm, _| kvm.on_app_input(input)));
    let start_hooks = move |engine: &CoreEngine| {
        let input = engine.driver.start_kvm_hook(Arc::clone(&hook)).is_ok();
        input
            && engine
                .driver
                .start_app_input_hook(Arc::clone(&app_hook))
                .is_ok()
    };
    // Game mode left on pauses from the start, before any hook is installed.
    engine.apply_pause();
    let mut hooks_ready = start_hooks(&engine);

    let choice_engine = Arc::clone(&engine);
    let runtime = Handle::current();
    engine
        .driver
        .set_game_choice_handler(Arc::new(move |choice| {
            // Notification buttons arrive on a system thread.
            let engine = Arc::clone(&choice_engine);
            runtime.spawn(async move { engine.choose_game(choice) });
        }));
    let game_engine = Arc::clone(&engine);
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(4));
        loop {
            tick.tick().await;
            let engine = Arc::clone(&game_engine);
            let running = tokio::task::spawn_blocking(move || engine.driver.running_games()).await;
            if let Ok(running) = running {
                game_engine.observe_games(&running);
            }
        }
    });

    let awake_engine = Arc::clone(&engine);
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(2));
        loop {
            tick.tick().await;
            awake_engine.driver.keep_awake(awake_engine.wants_awake());
        }
    });

    let stats_engine = Arc::clone(&engine);
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(30));
        loop {
            tick.tick().await;
            stats_engine.sync_stats().await;
            stats_engine.flush_stats();
        }
    });

    let clip_engine = Arc::clone(&engine);
    let clip_tx = tx.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_millis(1200));
        // Only share what is copied from now on.
        *clip_engine.last_clipboard.write().unwrap() = clip_engine.driver.get_clipboard_text();
        loop {
            tick.tick().await;
            let enabled = clip_engine.state.read().unwrap().clipboard_sync;
            if !enabled || clip_engine.is_paused() {
                continue;
            }
            if let Some(cur) = clip_engine.driver.get_clipboard_text() {
                let changed = {
                    let mut last = clip_engine.last_clipboard.write().unwrap();
                    if last.as_deref() != Some(&cur) && !cur.is_empty() {
                        *last = Some(cur.clone());
                        true
                    } else {
                        false
                    }
                };
                if changed {
                    let s = clip_engine.state.read().unwrap();
                    if s.peers.iter().any(|p| p.connected && p.paired) {
                        clip_engine.tally(Tally::Clipboard);
                    }
                    for peer in s.peers.iter().filter(|p| p.connected && p.paired) {
                        let msg = WireMessage::ClipboardText {
                            fetch: false,
                            text: cur.clone(),
                        };
                        let _ = clip_tx.send((peer.id.clone(), msg));
                    }
                }
            }
        }
    });

    let tcp_engine = Arc::clone(&engine);
    tokio::spawn(async move {
        let bind_addr: SocketAddr = ([0, 0, 0, 0], kvm_port).into();
        match TcpListener::bind(bind_addr).await {
            Ok(listener) => {
                while let Ok((stream, remote_addr)) = listener.accept().await {
                    tokio::spawn(handle_peer_connection(
                        Arc::clone(&tcp_engine),
                        stream,
                        remote_addr.ip().to_string(),
                    ));
                }
            }
            Err(e) => {
                tcp_engine.fail(format!("Port {kvm_port} is unavailable: {e}"));
            }
        }
    });

    let tailscale_engine = Arc::clone(&engine);
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(TAILSCALE_POLL_INTERVAL);
        loop {
            tick.tick().await;
            refresh_tailscale_peers(&tailscale_engine).await;
        }
    });

    // Periodic peer health/RTT ping + stale unpaired beacon expiry + Tailscale TCP probe.
    let health_engine = Arc::clone(&engine);
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(3));
        let mut miss_counts: HashMap<String, u8> = HashMap::new();
        loop {
            tick.tick().await;
            health_engine.expire_stale_peers(now_epoch_ms(), 15_000);
            *health_engine.screens.write().unwrap() = health_engine.driver.screens();
            refresh_lan_addresses(&health_engine).await;
            // macOS refuses the hook until Accessibility has been granted.
            if !hooks_ready {
                hooks_ready = start_hooks(&health_engine);
            }
            health_engine.check_links(&mut miss_counts).await;
            health_engine.sync_game_state();

            // Ask Tailscale computers and every unpaired device who they are, so
            // that they appear and stay listed where broadcasts do not reach.
            let mut targets = tailnet_targets(&health_engine, kvm_port);
            targets.extend(
                health_engine
                    .state
                    .read()
                    .unwrap()
                    .peers
                    .iter()
                    .filter(|p| !p.paired)
                    .map(|p| p.address.clone()),
            );
            targets.sort();
            targets.dedup();
            for addr in targets {
                let probe_eng = Arc::clone(&health_engine);
                tokio::spawn(async move { probe_eng.probe(addr, 3000).await });
            }
        }
    });

    // Search at launch, then keep looking for devices that appear later.
    let search_engine = Arc::clone(&engine);
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(30));
        let mut quiet = false;
        loop {
            tick.tick().await;
            search_engine.start_scan(quiet);
            quiet = true;
        }
    });

    if let Ok(sock) = UdpSocket::bind(SocketAddr::from(([0, 0, 0, 0], discovery_port))).await {
        let _ = sock.set_broadcast(true);
        let sock = Arc::new(sock);
        let rx_sock = Arc::clone(&sock);
        let rx_engine = Arc::clone(&engine);

        tokio::spawn(async move {
            let mut buf = [0u8; 1024];
            while let Ok((n, src)) = rx_sock.recv_from(&mut buf).await {
                if let Ok(beacon) = serde_json::from_slice::<DiscoveryBeacon>(&buf[..n]) {
                    rx_engine.upsert_discovered_peer(
                        format!("{}:{}", src.ip(), beacon.kvm_port),
                        beacon.device_name,
                        beacon.host_os,
                        beacon.resolution,
                    );
                }
            }
        });

        let mut tick = tokio::time::interval(Duration::from_secs(3));
        loop {
            tick.tick().await;
            let snap = engine.snapshot();
            let bcasts = subnet_broadcasts(&snap.lan_interfaces, discovery_port);
            let beacon = DiscoveryBeacon {
                device_name: snap.device_name,
                host_os: snap.host_os,
                resolution: snap.local_resolution,
                kvm_port,
            };
            if let Ok(json) = serde_json::to_vec(&beacon) {
                for dst in bcasts {
                    let _ = sock.send_to(&json, dst).await;
                }
                let ts_peers = engine.tailscale_peers.read().unwrap().clone();
                for ip in ts_peers.into_iter().map(|t| t.ip) {
                    if let Ok(ip_addr) = ip.parse::<std::net::IpAddr>() {
                        let _ = sock
                            .send_to(&json, SocketAddr::new(ip_addr, discovery_port))
                            .await;
                    }
                }
            }
        }
    }
}

async fn mobile_index() -> Html<&'static str> {
    Html(include_str!("../../../web-mobile/index.html"))
}

async fn ws_handler(
    ws: WebSocketUpgrade,
    Query(query): Query<AuthQuery>,
    State(engine): State<Arc<CoreEngine>>,
) -> impl IntoResponse {
    let expected = engine.snapshot().token;
    if query.t.as_deref() != Some(expected.as_str()) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    ws.on_upgrade(move |socket| controller::serve_web(socket, engine))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn double_middle_click_matches_only_second_click_within_window() {
        let mut matcher = TriggerMatcher::default();
        let trig = SwitchTrigger::MouseButton {
            button: 2,
            clicks: 2,
            modifiers: 0,
        };
        let off = SwitchTrigger::Disabled;
        let t0 = Instant::now();

        assert!(!matcher.evaluate_mouse_down(2, 0, t0, 320, &trig, &off));
        assert!(matcher.evaluate_mouse_down(
            2,
            0,
            t0 + Duration::from_millis(180),
            320,
            &trig,
            &off
        ));
        // Next click starts a fresh sequence.
        assert!(!matcher.evaluate_mouse_down(
            2,
            0,
            t0 + Duration::from_millis(240),
            320,
            &trig,
            &off
        ));
        // Expired after > 320 ms.
        assert!(!matcher.evaluate_mouse_down(
            2,
            0,
            t0 + Duration::from_millis(700),
            320,
            &trig,
            &off
        ));
    }

    #[test]
    fn side_button_and_key_combo_match_immediately() {
        let mut matcher = TriggerMatcher::default();
        let side = SwitchTrigger::MouseButton {
            button: 3,
            clicks: 1,
            modifiers: 0,
        };
        let key = SwitchTrigger::KeyCombo {
            hid_usage: 0x16,
            modifiers: 1 | 4,
            double_tap: false,
        };
        let t0 = Instant::now();

        assert!(matcher.evaluate_mouse_down(3, 0, t0, 320, &side, &key));
        assert!(!matcher.evaluate_mouse_down(2, 0, t0, 320, &side, &key));
        assert!(matcher.evaluate_key_down(0x16, 1 | 4, &side, &key));
    }

    #[test]
    fn double_tap_modifier_matches_second_tap() {
        let mut matcher = TriggerMatcher::default();
        let mod_tap = SwitchTrigger::KeyCombo {
            hid_usage: 0,
            modifiers: 4,
            double_tap: true,
        };
        let t0 = Instant::now();
        assert!(!matcher.evaluate_modifier_tap(4, t0, 320, &mod_tap, &SwitchTrigger::Disabled));
        assert!(matcher.evaluate_modifier_tap(
            4,
            t0 + Duration::from_millis(150),
            320,
            &mod_tap,
            &SwitchTrigger::Disabled
        ));
    }

    #[test]
    fn normalize_kvm_addr_adds_default_port_and_preserves_explicit_port() {
        assert_eq!(
            normalize_kvm_addr("192.168.1.50", 7445).as_deref(),
            Some("192.168.1.50:7445")
        );
        assert_eq!(
            normalize_kvm_addr("192.168.1.50:8000", 7445).as_deref(),
            Some("192.168.1.50:8000")
        );
        assert_eq!(
            normalize_kvm_addr("office-pc.ts.net", 7445).as_deref(),
            Some("office-pc.ts.net:7445")
        );
        assert_eq!(normalize_kvm_addr("   ", 7445), None);
    }

    #[test]
    fn subnet_broadcasts_includes_global_and_subnet_addrs() {
        let addrs = subnet_broadcasts(&["192.168.1.42".into(), "10.0.0.5".into()], 7446);
        assert!(addrs.contains(&SocketAddr::from(([255, 255, 255, 255], 7446))));
        assert!(addrs.contains(&SocketAddr::from(([192, 168, 1, 255], 7446))));
        assert!(addrs.contains(&SocketAddr::from(([10, 0, 0, 255], 7446))));
    }

    #[tokio::test]
    async fn control_messages_require_a_pairing_key() {
        let engine = CoreEngine::new(7444);
        let addr = serve(&engine, "Host").await;
        let heartbeat = WireMessage::Heartbeat { ts_ms: 1 };

        assert!(tcp_roundtrip(&addr, &heartbeat, 1000).await.is_err());

        let other = CoreEngine::new(7444);
        other.state.write().unwrap().device_name = "Guest".into();
        other.upsert_discovered_peer(addr.clone(), "Host".into(), "windows".into(), "1x1".into());
        let guest_id = other.snapshot().peers[0].id.clone();
        pair(&other, &engine, &guest_id).await;
        let key = other.peer_key(&guest_id).expect("pairing returns a key");

        let (reply, _) = authenticated_roundtrip(&addr, &key, &heartbeat, 1000)
            .await
            .unwrap();
        assert_eq!(reply, WireMessage::HeartbeatAck { ts_ms: 1 });
        assert!(
            authenticated_roundtrip(&addr, "wrong-key", &heartbeat, 1000)
                .await
                .is_err()
        );

        let id = engine.snapshot().peers[0].id.clone();
        engine.remove_peer(&id).await;
        assert!(authenticated_roundtrip(&addr, &key, &heartbeat, 1000)
            .await
            .is_err());
    }

    #[tokio::test]
    async fn pairing_can_be_declined_or_cancelled() {
        let (a, b) = (CoreEngine::new(7444), CoreEngine::new(7444));
        a.state.write().unwrap().device_name = "Device-A".into();
        let addr = serve(&b, "Device-B").await;
        a.upsert_discovered_peer(addr, "Device-B".into(), "macos".into(), "1x1".into());
        let id = a.snapshot().peers[0].id.clone();
        let prompt = || async {
            loop {
                if let Some(request) = b.snapshot().pairing_request {
                    break request;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };

        let decline = async {
            let request = prompt().await;
            assert_eq!(a.snapshot().awaiting_peer_id.as_deref(), Some(id.as_str()));
            b.respond_pairing(request.id, false);
        };
        let (result, ()) = tokio::join!(a.request_pairing_network(&id), decline);
        assert!(result.unwrap_err().contains("declined"));
        assert!(a.snapshot().awaiting_peer_id.is_none());

        let cancel = async {
            prompt().await;
            a.cancel_pairing();
        };
        let (result, ()) = tokio::join!(a.request_pairing_network(&id), cancel);
        assert!(!result.unwrap().peers[0].paired);
        // The prompt on the other device closes by itself.
        for _ in 0..100 {
            if b.snapshot().pairing_request.is_none() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(b.snapshot().pairing_request.is_none());
        assert!(b.snapshot().peers.is_empty());
    }

    #[test]
    fn a_search_covers_the_subnet_but_not_this_device() {
        let targets = lan_targets(&["192.168.1.7".into(), "127.0.0.1".into()], 7445);
        assert_eq!(targets.len(), 253);
        assert!(targets.contains(&"192.168.1.200:7445".to_string()));
        assert!(!targets.contains(&"192.168.1.7:7445".to_string()));
    }

    #[test]
    fn only_local_networks_may_ask_to_pair() {
        for ip in [
            "192.168.1.9",
            "10.8.0.2",
            "172.20.1.1",
            "100.64.0.10",
            "fd7a:115c:a1e0::1",
        ] {
            assert!(is_private_network(ip), "{ip}");
        }
        for ip in [
            "8.8.8.8",
            "203.0.113.7",
            "100.128.0.1",
            "2001:db8::1",
            "nonsense",
        ] {
            assert!(!is_private_network(ip), "{ip}");
        }
    }

    async fn serve(engine: &Arc<CoreEngine>, name: &str) -> String {
        engine.state.write().unwrap().device_name = name.into();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let server = Arc::clone(engine);
        tokio::spawn(async move {
            while let Ok((stream, remote)) = listener.accept().await {
                tokio::spawn(handle_peer_connection(
                    Arc::clone(&server),
                    stream,
                    remote.ip().to_string(),
                ));
            }
        });
        addr
    }

    /// Pairs `a` with the listening `b`, approving on `b` as its user would.
    async fn pair(a: &Arc<CoreEngine>, b: &Arc<CoreEngine>, id: &str) {
        let approve = async {
            loop {
                if let Some(request) = b.snapshot().pairing_request {
                    b.respond_pairing(request.id, true);
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        let (result, ()) = tokio::join!(a.request_pairing_network(id), approve);
        result.unwrap();
    }

    #[tokio::test]
    async fn connect_disconnect_layout_and_removal_reach_both_devices() {
        let (a, b) = (CoreEngine::new(7444), CoreEngine::new(7444));
        let _ = serve(&a, "Device-A").await;
        let b_addr = serve(&b, "Device-B").await;
        a.upsert_discovered_peer(b_addr, "Device-B".into(), "macos".into(), "1x1".into());
        let id = a.snapshot().peers[0].id.clone();
        pair(&a, &b, &id).await;
        a.deliver_link_state(&id).await.unwrap();

        let other = || b.snapshot().peers[0].clone();
        assert_eq!(a.snapshot().peers[0].edge, ScreenEdge::Right);
        assert_eq!(other().edge, ScreenEdge::Left);
        assert!(other().connected);

        a.connect_peer(&id).await.unwrap();
        assert!(!a.snapshot().peers[0].connected);
        assert!(!other().connected && !other().auto_connect);

        a.connect_peer(&id).await.unwrap();
        assert!(a.snapshot().peers[0].connected && other().connected);

        a.flip_peer_edge(&id);
        a.deliver_link_state(&id).await.unwrap();
        assert_eq!(other().edge, ScreenEdge::Right);

        a.remove_peer(&id).await;
        assert!(!other().paired && !other().connected);
    }

    #[tokio::test]
    async fn game_mode_and_game_pauses_reach_both_devices() {
        async fn until(what: impl Fn() -> bool) {
            for _ in 0..300 {
                if what() {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            panic!("the other device did not follow");
        }
        let (a, b) = (CoreEngine::new(7444), CoreEngine::new(7444));
        let a_addr = serve(&a, "Device-A").await;
        let b_addr = serve(&b, "Device-B").await;
        a.upsert_discovered_peer(b_addr, "Device-B".into(), "macos".into(), "1x1".into());
        let id = a.snapshot().peers[0].id.clone();
        pair(&a, &b, &id).await;
        a.deliver_link_state(&id).await.unwrap();
        b.state.write().unwrap().peers[0].address = a_addr;
        for engine in [&a, &b] {
            engine.runtime.set(Handle::current()).unwrap();
        }

        // The switch, on at one device and off at the other.
        a.set_game_mode(true);
        until(|| b.snapshot().game_mode && b.is_paused()).await;
        b.set_game_mode(false);
        until(|| !a.snapshot().game_mode && !a.is_paused()).await;

        // A game pause is borrowed, without touching the switch.
        let game = Game {
            id: "g".into(),
            name: "Racer".into(),
        };
        a.games.lock().unwrap().observe(std::slice::from_ref(&game));
        a.choose_game(GameChoice::PauseOnce);
        until(|| b.is_paused()).await;
        let shown = b.snapshot().paused_game.unwrap();
        assert!(shown.starts_with("Racer on "), "{shown}");
        assert!(!b.snapshot().game_mode);

        // Resuming from the other device ends it on both.
        b.resume_from_game();
        until(|| !a.is_paused() && !b.is_paused()).await;
        b.sync_game_state();
        assert!(!b.is_paused());

        // A disconnected device is left alone.
        a.connect_peer(&id).await.unwrap();
        a.set_game_mode(true);
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!b.snapshot().game_mode);
    }

    #[tokio::test]
    async fn a_paired_device_can_send_a_tab_while_disconnected() {
        let (a, b) = (CoreEngine::new(7444), CoreEngine::new(7444));
        let _ = serve(&a, "Device-A").await;
        let b_addr = serve(&b, "Device-B").await;
        a.upsert_discovered_peer(b_addr, "Device-B".into(), "macos".into(), "1x1".into());
        let id = a.snapshot().peers[0].id.clone();
        pair(&a, &b, &id).await;
        a.connect_peer(&id).await.unwrap();
        assert!(!b.snapshot().peers[0].connected);
        // Keep the test silent.
        a.state.write().unwrap().tab_send.sound = false;
        a.state.write().unwrap().tab_send.effect = false;
        let page = AppHandoffRequest {
            app_key: "chrome".into(),
            app_name: "Google Chrome".into(),
            url: "https://example.com/".into(),
            open_new_window: true,
            id: 0,
        };

        // The sender's picker, as after choosing the device, and where the
        // answer can reach it.
        let a_addr = serve(&a, "Device-A").await;
        b.state.write().unwrap().peers[0].address = a_addr;
        a.open_picker_for_test(&page);
        // It waits for the user there, and ignoring it opens nothing.
        let (status, _) = a.deliver_tab(&id, &page).await.unwrap();
        assert_eq!(status, HandoffStatus::Pending);
        let waiting = b.tab_picker().incoming.unwrap();
        assert_eq!(
            (waiting.from.as_str(), waiting.url.as_str()),
            ("Device-A", "https://example.com/")
        );
        b.answer_tab(false);
        assert!(b.tab_picker().incoming.is_none());
        // The sender hears of it.
        for _ in 0..200 {
            if a.tab_picker().message.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(a.tab_picker().message.unwrap(), "Device-B ignored it");

        b.state.write().unwrap().tab_send.receive = false;
        let (status, said) = a.deliver_tab(&id, &page).await.unwrap();
        assert_eq!(status, HandoffStatus::Error);
        assert!(said.contains("not accepting"));

        a.remove_peer(&id).await;
        assert!(a.deliver_tab(&id, &page).await.is_err());
    }

    #[tokio::test]
    async fn a_share_only_device_can_send_but_never_control() {
        let (a, b) = (CoreEngine::new(7444), CoreEngine::new(7444));
        let _ = serve(&a, "Device-A").await;
        let b_addr = serve(&b, "Device-B").await;
        a.upsert_discovered_peer(b_addr, "Device-B".into(), "macos".into(), "1x1".into());
        let id = a.snapshot().peers[0].id.clone();
        let approve = async {
            loop {
                if let Some(request) = b.snapshot().pairing_request {
                    assert!(request.share_only);
                    b.respond_pairing(request.id, true);
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        let (paired, ()) = tokio::join!(a.request_pairing_as(&id, true), approve);
        paired.unwrap();
        for engine in [&a, &b] {
            let peer = engine.snapshot().peers[0].clone();
            assert!(peer.paired && peer.share_only && !peer.connected && !peer.auto_connect);
            engine.state.write().unwrap().tab_send.sound = false;
            engine.state.write().unwrap().tab_send.effect = false;
        }

        // Neither side can turn it into control.
        assert!(a.connect_peer(&id).await.is_err());
        let there = b.snapshot().peers[0].id.clone();
        dispatch_peer_message(
            &b,
            &there,
            "127.0.0.1",
            WireMessage::LinkState {
                state: LinkStatus::Connected,
                edge: None,
            },
        );
        assert!(!b.snapshot().peers[0].connected && !b.accepts(&there));

        a.deliver_text(&id, "hello".into()).await.unwrap();
        let shown = b.tab_picker().incoming_text.unwrap();
        assert_eq!(
            (shown.from.as_str(), shown.text.as_str()),
            ("Device-A", "hello")
        );
        b.dismiss_text(false);
        assert!(b.tab_picker().incoming_text.is_none());
        assert!(a.deliver_text(&id, "  ".into()).await.is_err());
    }

    #[tokio::test]
    async fn narrowing_a_pairing_reaches_the_other_device() {
        let (a, b) = (CoreEngine::new(7444), CoreEngine::new(7444));
        let _ = serve(&a, "Device-A").await;
        let b_addr = serve(&b, "Device-B").await;
        a.upsert_discovered_peer(b_addr, "Device-B".into(), "macos".into(), "1x1".into());
        let id = a.snapshot().peers[0].id.clone();
        pair(&a, &b, &id).await;
        a.deliver_link_state(&id).await.unwrap();
        assert!(b.snapshot().peers[0].connected);

        a.make_share_only(&id).await;
        for engine in [&a, &b] {
            let peer = engine.snapshot().peers[0].clone();
            assert!(peer.share_only && !peer.connected && !peer.sync_pending);
        }
    }

    #[test]
    fn only_http_and_https_links_are_opened() {
        assert!(is_web_url("https://example.com/?a=1&b=2"));
        assert!(is_web_url("http://192.168.1.5:8080/"));
        for url in [
            "file:///C:/Windows/System32/calc.exe",
            "--new-window",
            "https://",
            "https://example.com/ --flag",
            "javascript:alert(1)",
        ] {
            assert!(!is_web_url(url), "{url}");
        }
    }

    #[test]
    fn probes_pair_nothing_and_stale_peers_expire() {
        let engine = CoreEngine::new(7444);
        let asker = PairHelloPayload {
            request_approval: false,
            share_only: false,
            remote: false,
            pin: String::new(),
            device_name: "Studio".into(),
            host_os: "macos".into(),
            resolution: "1x1".into(),
        };
        engine.handle_pair_hello("8.8.8.8", &asker);
        assert!(!engine.snapshot().peers.iter().any(|p| p.name == "Studio"));
        let WireMessage::PairAck(ack) = engine.handle_pair_hello("192.168.1.9", &asker) else {
            panic!("expected PairAck");
        };
        assert!(!ack.accepted && ack.secret.is_none());
        assert_eq!(ack.protocol, PROTOCOL_VERSION);
        let peers = engine.snapshot().peers;
        assert!(peers.iter().any(|p| p.name == "Studio" && !p.paired));

        engine.upsert_discovered_peer(
            "192.168.1.120:7445".into(),
            "Transient-Device".into(),
            "windows".into(),
            "1920×1080".into(),
        );
        engine.expire_stale_peers(now_epoch_ms() + 30_000, 15_000);
        let snap = engine.snapshot();
        assert!(snap.peers.iter().all(|p| p.name != "Transient-Device"));
    }

    #[test]
    fn launch_at_login_changes_only_when_asked() {
        let engine = CoreEngine::new(7444);
        assert!(engine.login_first_run, "nothing was saved");
        assert_eq!(
            engine.set_launch_at_login(false).status,
            LoginItemStatus::Off
        );
        engine.set_preferences(false, None, None, None, None, None, None);
        assert_eq!(engine.login_item().status, LoginItemStatus::Off);

        // A failure is reported and leaves the choice as it was.
        let failed = Err(PlatformError::Failed("no".into()));
        let item = engine.finish_login_change(failed, true);
        assert_eq!(item.status, LoginItemStatus::Off);
        assert!(item.error.is_some());
        let item = engine.set_launch_at_login(true);
        assert_eq!((item.status, item.error), (LoginItemStatus::On, None));
    }

    #[test]
    fn warp_sound_defaults_on_and_persists_backward_compatibly() {
        let cfg: PersistedConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(cfg.warp_sound, None);

        let engine = CoreEngine::new(7444);
        assert!(engine.snapshot().warp_sound);

        let updated = engine.set_preferences(true, Some(true), Some(false), None, None, None, None);
        assert_eq!(updated.edge_resistance, EdgeResistance::Medium);
        assert_eq!(updated.warp_volume, 100);
        assert!(updated.shared_control, "shared control is on by default");
        assert!(!updated.warp_sound);
        assert!(!engine.snapshot().warp_sound);
    }

    #[tokio::test]
    async fn a_control_link_that_stops_answering_is_dropped() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let key = "test-key";
        // Proves itself, then reads everything and never answers.
        let silent = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            auth::read_frame(&mut stream, 64).await.unwrap();
            let nonce = auth::random_bytes();
            let challenge = WireMessage::AuthChallenge { nonce };
            auth::write_frame(&mut stream, &challenge).await.unwrap();
            let proof = auth::read_frame(&mut stream, 128).await.unwrap();
            let WireMessage::AuthProof { nonce: theirs, .. } = proof else {
                panic!("expected a proof");
            };
            let result = WireMessage::AuthResult {
                accepted: true,
                mac: auth::server_proof(key, &nonce, &theirs),
            };
            auth::write_frame(&mut stream, &result).await.unwrap();
            while auth::read_frame(&mut stream, 1024).await.is_ok() {}
        });
        let engine = CoreEngine::new(7444);
        engine.upsert_discovered_peer(addr, "Host".into(), "windows".into(), "1x1".into());
        let id = {
            let mut s = engine.state.write().unwrap();
            let peer = &mut s.peers[0];
            peer.connected = true;
            peer.id.clone()
        };
        engine
            .peer_keys
            .write()
            .unwrap()
            .insert(id.clone(), key.into());
        let (tx, rx) = mpsc::unbounded_channel();
        tokio::spawn(forward_to_peers(Arc::clone(&engine), rx));
        tx.send((id, WireMessage::ReleaseAll)).unwrap();
        tokio::time::timeout(Duration::from_secs(8), silent)
            .await
            .expect("the link was kept")
            .unwrap();
    }

    /// Pairs as a phone would and returns its key.
    async fn pair_phone(mac: &Arc<CoreEngine>, addr: &str) -> String {
        let hello = WireMessage::PairHello(PairHelloPayload {
            device_name: "Phone".into(),
            host_os: "android".into(),
            resolution: "1080x2400".into(),
            pin: String::new(),
            request_approval: true,
            share_only: false,
            remote: true,
        });
        let approve = async {
            loop {
                if let Some(request) = mac.snapshot().pairing_request {
                    assert!(request.remote);
                    mac.respond_pairing(request.id, true);
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        let (reply, ()) = tokio::join!(tcp_roundtrip(addr, &hello, 5000), approve);
        let (WireMessage::PairAck(ack), _) = reply.unwrap() else {
            panic!("expected a pairing answer");
        };
        assert!(ack.remote);
        ack.secret.expect("approval returns a key")
    }

    #[tokio::test]
    async fn a_phone_pairs_as_a_remote_and_never_as_a_peer() {
        let mac = CoreEngine::new(7444);
        mac.state.write().unwrap().peers.clear();
        let addr = serve(&mac, "Mac").await;
        let key = pair_phone(&mac, &addr).await;
        assert!(mac.snapshot().peers.is_empty());
        assert_eq!(mac.snapshot().remotes.last().unwrap().name, "Phone");

        // Its key opens a remote session and answers heartbeats there.
        let mut stream = auth::connect(&addr, &key, Duration::from_secs(2))
            .await
            .unwrap();
        auth::write_frame(&mut stream, &WireMessage::RemoteSession)
            .await
            .unwrap();
        auth::write_frame(&mut stream, &WireMessage::Heartbeat { ts_ms: 7 })
            .await
            .unwrap();
        let answered = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                let msg = auth::read_frame(&mut stream, 16 * 1024 * 1024).await?;
                if msg == (WireMessage::HeartbeatAck { ts_ms: 7 }) {
                    return Ok::<_, String>(());
                }
            }
        })
        .await;
        assert!(matches!(answered, Ok(Ok(()))));

        // Removing the phone ends that session and refuses its key.
        let id = mac.snapshot().remotes.last().unwrap().id.clone();
        mac.remove_remote(&id);
        let closed = tokio::time::timeout(Duration::from_secs(3), async {
            while auth::read_frame(&mut stream, 16 * 1024 * 1024)
                .await
                .is_ok()
            {}
        })
        .await;
        assert!(closed.is_ok());
        assert!(auth::connect(&addr, &key, Duration::from_secs(2))
            .await
            .is_err());
    }

    #[test]
    fn stays_awake_only_while_someone_is_connected() {
        let engine = CoreEngine::new(7444);
        assert!(!engine.wants_awake());
        engine
            .state
            .write()
            .unwrap()
            .connected_remotes
            .push("remote-1".into());
        assert!(engine.wants_awake());
        engine.set_keep_awake(false);
        assert!(!engine.wants_awake());
    }

    #[tokio::test]
    async fn phones_can_be_turned_off() {
        let mac = CoreEngine::new(7444);
        let addr = serve(&mac, "Mac").await;
        let key = pair_phone(&mac, &addr).await;
        assert!(mac.remote_for_key(&key).is_some());
        mac.set_phone_remote(false);
        assert!(mac.remote_for_key(&key).is_none());
    }

    #[test]
    fn phone_addresses_follow_the_network_mode() {
        let engine = CoreEngine::new(7444);
        let mut s = engine.snapshot();
        s.selected_lan_ip = "192.168.1.4".into();
        s.lan_interfaces = vec!["192.168.1.4".into()];
        s.tailscale_address = "mac.tail.ts.net".into();
        let tailnet = ["100.64.0.1".to_string()];
        s.transport_mode = TransportMode::LanVpn;
        assert_eq!(phone_addresses(&s, &tailnet)[0], "192.168.1.4:7445");
        s.transport_mode = TransportMode::Tailscale;
        assert_eq!(phone_addresses(&s, &tailnet)[0], "mac.tail.ts.net:7445");
        assert_eq!(phone_addresses(&s, &[]), ["192.168.1.4:7445"]);
    }

    #[tokio::test]
    async fn a_phone_key_cannot_act_as_a_peer() {
        let mac = CoreEngine::new(7444);
        let addr = serve(&mac, "Mac").await;
        let key = pair_phone(&mac, &addr).await;
        let beat = WireMessage::Heartbeat { ts_ms: 1 };
        assert!(authenticated_roundtrip(&addr, &key, &beat, 1000)
            .await
            .is_err());
    }
}
