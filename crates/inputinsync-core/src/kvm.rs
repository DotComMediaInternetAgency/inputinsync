//! The KVM session state machine: which device the pointer is on, how it moves
//! between screens and what is currently held down.
//!
//! Nothing here touches the OS or the network. Every call returns [`Action`]s,
//! which the engine performs after releasing its locks.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};

use inputinsync_platform::{AppInput, KvmHookEvent, Rect};
use inputinsync_protocol::{ScreenEdge, SwitchTrigger, WireMessage};
use serde::{Deserialize, Serialize};

use crate::stats::{Method, Tally};
use crate::TriggerMatcher;

/// Local mouse travel that takes the pointer back when control is not shared.
const TAKEOVER_DISTANCE: i32 = 6;
/// Local mouse travel that counts as deliberate use, within `TOUCH_WINDOW`.
const TOUCH_DISTANCE: i32 = 40;
const TOUCH_WINDOW: Duration = Duration::from_millis(300);
/// A device in use this recently does not give its input away.
const BUSY_FOR: Duration = Duration::from_secs(1);
const CLAIM_COOLDOWN: Duration = Duration::from_secs(1);
/// A push at an edge starts over after a pause this long.
const PUSH_GAP: Duration = Duration::from_millis(200);
const HANDOFF_COOLDOWN: Duration = Duration::from_secs(2);
/// Distance from the edge at which the pointer appears after crossing.
const ENTRY_INSET: i32 = 3;
/// Always set on a `Wheel` message.
const WHEEL_FLAGS: u8 = 1;
/// Set when the sender scrolls naturally. Older builds never set it.
const WHEEL_NATURAL: u8 = 2;
const ESCAPE_HID: u16 = 0x0B; // H, with Ctrl + Alt + Cmd/Win
const ESCAPE_MODIFIERS: u8 = 1 | 4 | 8;

/// A warp animation to draw at a screen edge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WarpEffect {
    pub edge: ScreenEdge,
    /// Where the pointer crosses, in desktop coordinates.
    pub x: i32,
    pub y: i32,
    /// True where the pointer arrives, false where it leaves.
    pub entering: bool,
    /// Bounds of the screen the pointer is on.
    pub screen: Rect,
    /// Text shown beside the animation.
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Action {
    /// Send to a device that this one controls.
    ToTarget(String, WireMessage),
    /// Send back to the device that controls this one.
    ToController(String, WireMessage),
    Lock(bool),
    SetCursor(i32, i32),
    Active(Option<String>),
    Effect(WarpEffect),
    Handoff,
    /// Choose a device to send the front browser tab to.
    SendTab,
    /// The same, for text.
    SendText,
    Move(i16, i16),
    Button(u8, bool),
    Key(u16, u8, bool),
    Wheel(i16, i16),
    Text(String),
    MoveTo(u16, u16),
    /// Press a shortcut on this device, for it and its apps.
    Replay(Combo),
    /// Send the clipboard now, ahead of a paste.
    SendClipboard(String),
}

#[derive(Debug, Clone)]
pub(crate) struct PeerView {
    pub id: String,
    pub edge: ScreenEdge,
    pub name: String,
    /// What to send in place of this device's modifier keys, from `wire_keys`.
    pub keys: KeyMap,
    pub options: KeyboardOptions,
    /// From `windows_keys`.
    pub windows_keys: Option<(u16, u16)>,
}

pub(crate) struct Ctx<'a> {
    pub screens: &'a [Rect],
    /// Paired peers with a live link.
    pub peers: &'a [PeerView],
    pub primary: &'a SwitchTrigger,
    pub secondary: &'a SwitchTrigger,
    /// Opens the send-a-tab picker.
    pub tab: &'a SwitchTrigger,
    /// Opens the send-text picker.
    pub text: &'a SwitchTrigger,
    pub window_ms: u16,
    /// Current pointer position.
    pub cursor: (i32, i32),
    /// Whether this device's own input may join in while it is controlled.
    pub shared_control: bool,
    /// The modifier bit that copy and paste use here: Cmd on macOS, else Ctrl.
    pub command: u8,
}

#[derive(Debug)]
struct Remote {
    peer_id: String,
    seq: u32,
    /// Fixed for the visit, so that each release matches its press.
    keys: KeyMap,
    options: KeyboardOptions,
    windows_keys: Option<(u16, u16)>,
}

#[derive(Debug)]
struct Controlled {
    peer_id: String,
    entry_edge: ScreenEdge,
    seq: u32,
}

/// How hard the pointer must push against a shared edge before it crosses.
#[derive(Default, Debug, Clone, Copy)]
pub(crate) struct Resistance {
    pub distance: i32,
    pub hold: Duration,
}

/// A push against an edge that has not crossed yet.
#[derive(Debug)]
struct Push {
    since: Instant,
    last: Instant,
    travelled: i32,
}

#[derive(Default, Debug)]
pub(crate) struct Kvm {
    pub resistance: Resistance,
    /// How much faster than sent a controlling device moves this pointer, or
    /// `None` to leave its movement as it is.
    pub speed: Option<f64>,
    /// Fractions of a pixel left over from scaled movement.
    carry: (f64, f64),
    /// Whether this device scrolls naturally, told to the devices it controls.
    pub natural: bool,
    /// Set to this device's scroll direction when it should win over the
    /// controlling device's.
    pub scroll_direction: Option<bool>,
    /// Scroll speed set here, or `None` to scroll as far as sent.
    pub scroll_speed: Option<f64>,
    scroll_carry: (f64, f64),
    /// Things to count, collected by the engine.
    pub tallies: Vec<Tally>,
    push: Option<Push>,
    /// The device the pointer went to from here, until this one is used again.
    away: Option<String>,
    /// When this device's own input was last used on purpose.
    used: Option<Instant>,
    /// Recent mouse travel: when it began and how far it went.
    travel: Option<(Instant, i32)>,
    last_claim: Option<Instant>,
    matcher: TriggerMatcher,
    seq: u32,
    // This device controlling another one.
    remote: Option<Remote>,
    sent_keys: HashSet<u16>,
    /// Modifiers pressed on a key's behalf, because it arrived flagged with
    /// them although they were never pressed, as apps that send keys can.
    added: HashMap<u16, Vec<u16>>,
    /// A modifier pressed on its own that has a tap action.
    lone: Option<(u16, Instant)>,
    overlay: Option<Overlay>,
    /// Keys sent as another key: pressed here to pressed there.
    translated: HashMap<u16, u16>,
    sent_buttons: HashSet<u8>,
    /// Buttons and keys that triggered a switch: their release is swallowed too.
    eat_buttons: HashSet<u8>,
    eat_keys: HashSet<u16>,
    held_buttons: HashSet<u8>,
    modifiers: u8,
    /// A modifier pressed on its own so far.
    tap: Option<u8>,
    last_handoff: Option<Instant>,
    /// A jump back that is waiting for the other device's pointer position.
    returning: Option<(String, u32)>,
    // Another device controlling this one.
    controlled: Option<Controlled>,
    injected_keys: HashSet<u16>,
    injected_buttons: HashSet<u8>,
}

impl Kvm {
    /// No keyboard or mouse is being shared, either way.
    pub fn idle(&self) -> bool {
        self.remote.is_none() && self.controlled.is_none()
    }
}

pub(crate) fn opposite(edge: ScreenEdge) -> ScreenEdge {
    match edge {
        ScreenEdge::Left => ScreenEdge::Right,
        ScreenEdge::Right => ScreenEdge::Left,
        ScreenEdge::Top => ScreenEdge::Bottom,
        ScreenEdge::Bottom => ScreenEdge::Top,
    }
}

fn modifier_bit(hid: u16) -> Option<u8> {
    match hid {
        0xE0 | 0xE4 => Some(1),
        0xE1 | 0xE5 => Some(2),
        0xE2 | 0xE6 => Some(4),
        0xE3 | 0xE7 => Some(8),
        _ => None,
    }
}

/// Which modifier a paired device receives for each one pressed here, as HID
/// usages. Keys left out keep the automatic swap.
pub type KeyMap = BTreeMap<u16, u16>;

/// A shortcut: a key and exactly these modifiers.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Combo {
    pub hid_usage: u16,
    pub modifiers: u8,
}

/// A shortcut pressed here that the peer gets as other keys.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Shortcut {
    pub from: Combo,
    /// In the peer's own keys.
    pub to: Combo,
}

/// How this device's keyboard behaves while it controls one peer. Held
/// modifiers are mapped separately, by `KeyMap`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", from = "StoredOptions")]
pub struct KeyboardOptions {
    /// Shortcuts run on this device, not on the peer, and what its apps then
    /// type or paste goes to the peer.
    pub shortcuts_here: bool,
    /// Modifiers that, pressed and released on their own, tap a key on a
    /// Windows peer: physical modifier to the peer's key, as HID usages.
    pub taps: BTreeMap<u16, u16>,
    /// Used while shortcuts run on the peer.
    pub shortcuts: Vec<Shortcut>,
}

/// `KeyboardOptions` as saved. Earlier builds also listed shortcuts to keep on
/// this device, which are dropped.
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct StoredOptions {
    shortcuts_here: bool,
    taps: BTreeMap<u16, u16>,
    shortcuts: Vec<StoredShortcut>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredShortcut {
    from: Combo,
    to: Option<Combo>,
    on_mac: Option<bool>,
}

impl From<StoredOptions> for KeyboardOptions {
    fn from(stored: StoredOptions) -> Self {
        let translated = stored.shortcuts.into_iter().filter_map(|s| {
            let to = s.to.filter(|_| s.on_mac.is_none())?;
            Some(Shortcut { from: s.from, to })
        });
        KeyboardOptions {
            shortcuts_here: stored.shortcuts_here,
            taps: stored.taps,
            shortcuts: translated.collect(),
        }
    }
}

impl KeyboardOptions {
    /// Drops entries that cannot work, and all but the first for a shortcut.
    pub(crate) fn clean(mut self) -> Self {
        self.taps
            .retain(|from, to| MAPPABLE.contains(from) && MAPPABLE.contains(to));
        let usable = |c: Combo| c.hid_usage != 0 && c.hid_usage < 0xE0;
        let mut seen = Vec::new();
        self.shortcuts.retain(|s| {
            let keep = usable(s.from) && usable(s.to) && !seen.contains(&s.from);
            seen.push(s.from);
            keep
        });
        self
    }
}

/// A shortcut being held on the peer in place of the one pressed here.
#[derive(Debug)]
struct Overlay {
    /// The modifiers held on the peer, as sent.
    modifiers: Vec<u16>,
    /// Releasing one of these here ends it. Zero ends it with its key.
    anchor: u8,
}

/// Arrows and Esc move around a window switcher without ending an overlay.
const SWITCHER_KEYS: [u16; 5] = [0x29, 0x4F, 0x50, 0x51, 0x52];

/// For a Windows peer of a Mac: the keys to send so that Ctrl and the Windows
/// key are pressed there.
pub(crate) fn windows_keys(from_os: &str, to_os: &str) -> Option<(u16, u16)> {
    let sent_as = |there| translate_key(there, 0, from_os, to_os).0;
    (from_os == "macos" && to_os == "windows").then(|| (sent_as(0xE0), sent_as(0xE3)))
}

/// The longest press of a modifier that still counts as a tap.
const TAP_TIME: Duration = Duration::from_millis(500);
const V_HID: u16 = 0x19;

/// A, C, V, X and Z, pressed with copy and paste's modifier: select all, copy,
/// paste, cut and undo, or redo with Shift. They act on what is being edited.
fn is_editing_shortcut(hid: u16, modifiers: u8, command: u8) -> bool {
    const Z: u16 = 0x1D;
    match hid {
        0x04 | 0x06 | V_HID | 0x1B => modifiers == command,
        Z => modifiers & !2 == command,
        _ => false,
    }
}

/// The modifiers that can be mapped: Ctrl, Alt and Cmd/Win on both sides.
const MAPPABLE: [u16; 6] = [0xE0, 0xE2, 0xE3, 0xE4, 0xE6, 0xE7];

/// Drops anything from `map` that is not a mappable modifier.
pub(crate) fn clean_keys(map: KeyMap) -> Option<KeyMap> {
    let map: KeyMap = map
        .into_iter()
        .filter(|(from, to)| MAPPABLE.contains(from) && MAPPABLE.contains(to))
        .collect();
    (!map.is_empty()).then_some(map)
}

/// Turns the keys the other device should receive into the keys to send it,
/// which it swaps back with `translate_key` on arrival. This way the map also
/// works with a device that knows nothing about it.
pub(crate) fn wire_keys(map: Option<&KeyMap>, from_os: &str, to_os: &str) -> KeyMap {
    map.into_iter()
        .flatten()
        .map(|(&from, &to)| (from, translate_key(to, 0, from_os, to_os).0))
        .collect()
}

/// Swaps Ctrl and Cmd/Win between macOS and Windows, so that shortcuts such as
/// copy and paste use the key the user is used to.
pub(crate) fn translate_key(hid: u16, modifiers: u8, from_os: &str, to_os: &str) -> (u16, u8) {
    if from_os == to_os {
        return (hid, modifiers);
    }
    let hid = match hid {
        0xE0 => 0xE3,
        0xE3 => 0xE0,
        0xE4 => 0xE7,
        0xE7 => 0xE4,
        other => other,
    };
    let swapped = (modifiers & !(1 | 8)) | ((modifiers & 1) << 3) | ((modifiers & 8) >> 3);
    (hid, swapped)
}

/// Scales a movement, keeping the fraction for next time so that slow movement
/// is not lost.
fn times(delta: i16, factor: f64, carry: &mut f64) -> i16 {
    let total = f64::from(delta) * factor + *carry;
    let whole = total.trunc();
    *carry = total - whole;
    whole as i16
}

fn screen_at(screens: &[Rect], x: i32, y: i32) -> Option<Rect> {
    screens.iter().copied().find(|s| s.contains(x, y))
}

/// The screen holding the point, or else the closest one.
fn nearest_screen(screens: &[Rect], x: i32, y: i32) -> Option<Rect> {
    screens.iter().copied().min_by_key(|s| {
        let dx = i64::from(x - x.clamp(s.x, s.right()));
        let dy = i64::from(y - y.clamp(s.y, s.bottom()));
        dx * dx + dy * dy
    })
}

/// Whether a move from `(x, y)` pushes past `edge` of the whole desktop.
fn pushes(screens: &[Rect], x: i32, y: i32, dx: i32, dy: i32, edge: ScreenEdge) -> bool {
    let Some(s) = nearest_screen(screens, x, y) else {
        return false;
    };
    let x = x.clamp(s.x, s.right());
    let y = y.clamp(s.y, s.bottom());
    match edge {
        ScreenEdge::Left => dx < 0 && x <= s.x && screen_at(screens, s.x - 1, y).is_none(),
        ScreenEdge::Right => {
            dx > 0 && x >= s.right() - 1 && screen_at(screens, s.right() + 1, y).is_none()
        }
        ScreenEdge::Top => dy < 0 && y <= s.y && screen_at(screens, x, s.y - 1).is_none(),
        ScreenEdge::Bottom => {
            dy > 0 && y >= s.bottom() - 1 && screen_at(screens, x, s.bottom() + 1).is_none()
        }
    }
}

fn union(screens: &[Rect]) -> Rect {
    let left = screens.iter().map(|s| s.x).min().unwrap_or(0);
    let top = screens.iter().map(|s| s.y).min().unwrap_or(0);
    let right = screens.iter().map(Rect::right).max().unwrap_or(0);
    let bottom = screens.iter().map(Rect::bottom).max().unwrap_or(0);
    Rect {
        x: left,
        y: top,
        w: right - left + 1,
        h: bottom - top + 1,
    }
}

/// Position along an edge as `0..=65535` of the desktop, so that devices with
/// different resolutions line up.
fn position_on_edge(screens: &[Rect], edge: ScreenEdge, x: i32, y: i32) -> u16 {
    let all = union(screens);
    let (value, start, length) = match edge {
        ScreenEdge::Left | ScreenEdge::Right => (y, all.y, all.h),
        ScreenEdge::Top | ScreenEdge::Bottom => (x, all.x, all.w),
    };
    let span = i64::from((length - 1).max(1));
    (i64::from(value - start).clamp(0, span) * 65535 / span) as u16
}

/// Position within the screen holding the point, as `0..=65535` on both axes.
fn position_on_screen(screens: &[Rect], x: i32, y: i32) -> Option<(u16, u16)> {
    let s = nearest_screen(screens, x, y)?;
    let norm = |value: i32, start: i32, length: i32| {
        let span = i64::from((length - 1).max(1));
        (i64::from(value - start).clamp(0, span) * 65535 / span) as u16
    };
    Some((norm(x, s.x, s.w), norm(y, s.y, s.h)))
}

/// The same relative position on the screen that holds `cursor`.
fn point_on_screen(screens: &[Rect], cursor: (i32, i32), pos: (u16, u16)) -> Option<(i32, i32)> {
    let s = nearest_screen(screens, cursor.0, cursor.1)?;
    let along = |norm: u16, start: i32, length: i32| {
        start + ((i64::from(norm) * i64::from((length - 1).max(0)) + 32767) / 65535) as i32
    };
    Some((along(pos.0, s.x, s.w), along(pos.1, s.y, s.h)))
}

/// Where the pointer appears when it arrives through `edge`.
fn entry_point(screens: &[Rect], edge: ScreenEdge, pos: u16) -> (i32, i32) {
    let all = union(screens);
    let along = |start: i32, length: i32| {
        start + (i64::from(pos) * i64::from((length - 1).max(0)) / 65535) as i32
    };
    let (x, y) = match edge {
        ScreenEdge::Left => (all.x, along(all.y, all.h)),
        ScreenEdge::Right => (all.right(), along(all.y, all.h)),
        ScreenEdge::Top => (along(all.x, all.w), all.y),
        ScreenEdge::Bottom => (along(all.x, all.w), all.bottom()),
    };
    let Some(s) = nearest_screen(screens, x, y) else {
        return (x, y);
    };
    let x = x.clamp(s.x, s.right());
    let y = y.clamp(s.y, s.bottom());
    match edge {
        ScreenEdge::Left => (s.x + ENTRY_INSET, y),
        ScreenEdge::Right => (s.right() - ENTRY_INSET, y),
        ScreenEdge::Top => (x, s.y + ENTRY_INSET),
        ScreenEdge::Bottom => (x, s.bottom() - ENTRY_INSET),
    }
}

fn effect(screens: &[Rect], edge: ScreenEdge, x: i32, y: i32, entering: bool) -> Option<Action> {
    let screen = nearest_screen(screens, x, y)?;
    Some(Action::Effect(WarpEffect {
        edge,
        x: x.clamp(screen.x, screen.right()),
        y: y.clamp(screen.y, screen.bottom()),
        entering,
        screen,
        label: None,
    }))
}

/// Writes on the animation which device the input is going to.
fn named(action: Action, name: &str) -> Action {
    match action {
        Action::Effect(effect) => Action::Effect(WarpEffect {
            label: Some(format!("Input → {name}")),
            ..effect
        }),
        other => other,
    }
}

impl Kvm {
    /// Whether pushing at an edge has now been firm enough to cross it.
    fn pushed_through(&mut self, dx: i32, dy: i32, edge: ScreenEdge, now: Instant) -> bool {
        let outward = match edge {
            ScreenEdge::Left => -dx,
            ScreenEdge::Right => dx,
            ScreenEdge::Top => -dy,
            ScreenEdge::Bottom => dy,
        };
        let push = match self.push.take() {
            Some(p) if now.duration_since(p.last) <= PUSH_GAP => Push {
                last: now,
                travelled: p.travelled.saturating_add(outward),
                ..p
            },
            stale => {
                if stale.is_some() {
                    self.tallies.push(Tally::Blocked);
                }
                Push {
                    since: now,
                    last: now,
                    travelled: outward,
                }
            }
        };
        let through = push.travelled >= self.resistance.distance
            && now.duration_since(push.since) >= self.resistance.hold;
        if !through {
            self.push = Some(push);
        }
        through
    }

    /// Applies the pointer speed.
    fn scaled(&mut self, dx: i16, dy: i16) -> (i16, i16) {
        match self.speed {
            Some(speed) => (
                times(dx, speed, &mut self.carry.0),
                times(dy, speed, &mut self.carry.1),
            ),
            None => (dx, dy),
        }
    }

    /// Applies the scroll direction and speed chosen on this device.
    fn scrolled(&mut self, dx: i16, dy: i16, sender_natural: bool) -> (i16, i16) {
        let reverse = self
            .scroll_direction
            .is_some_and(|here| here != sender_natural);
        let factor = self.scroll_speed.unwrap_or(1.0) * if reverse { -1.0 } else { 1.0 };
        (
            times(dx, factor, &mut self.scroll_carry.0),
            times(dy, factor, &mut self.scroll_carry.1),
        )
    }

    /// Ends a push that moved away from the edge before crossing.
    fn drop_push(&mut self) {
        if self.push.take().is_some() {
            self.tallies.push(Tally::Blocked);
        }
    }

    /// Records local use. Returns whether it was plainly on purpose: a click,
    /// a key press or a clear mouse movement.
    fn note_use(&mut self, event: &KvmHookEvent, now: Instant) -> bool {
        let deliberate = match *event {
            KvmHookEvent::Button { down, .. } | KvmHookEvent::Key { down, .. } => down,
            KvmHookEvent::PointerMove { dx, dy, .. } => {
                let (since, far) = self
                    .travel
                    .filter(|(since, _)| now.duration_since(*since) <= TOUCH_WINDOW)
                    .unwrap_or((now, 0));
                let far =
                    far.saturating_add(dx.saturating_abs().saturating_add(dy.saturating_abs()));
                self.travel = Some((since, far));
                far >= TOUCH_DISTANCE
            }
            // Scrolling can coast after the fingers lift.
            KvmHookEvent::Wheel { .. } => false,
        };
        if deliberate || matches!(event, KvmHookEvent::Wheel { .. }) {
            self.used = Some(now);
        }
        deliberate
    }

    /// Input from this device's own keyboard, mouse or trackpad. Using the
    /// device the pointer left asks the other one to send its input here.
    pub fn on_hook(&mut self, event: KvmHookEvent, ctx: &Ctx, now: Instant) -> (bool, Vec<Action>) {
        let deliberate = self.note_use(&event, now);
        let (swallow, mut out) = self.on_local(event, ctx, now);
        let idle = self.remote.is_none() && self.controlled.is_none();
        let rested = self
            .last_claim
            .is_none_or(|t| now.duration_since(t) >= CLAIM_COOLDOWN);
        if deliberate && !swallow && ctx.shared_control && idle && rested {
            if let Some(peer) = ctx
                .peers
                .iter()
                .find(|p| self.away.as_deref() == Some(p.id.as_str()))
            {
                self.last_claim = Some(now);
                out.push(Action::ToTarget(peer.id.clone(), WireMessage::Claim));
            }
        }
        (swallow, out)
    }

    /// A peer's own input was used: send this device's input there.
    pub fn on_claim(&mut self, peer_id: &str, ctx: &Ctx, now: Instant) -> Vec<Action> {
        let mut out = Vec::new();
        let busy = self.remote.is_some()
            || self.controlled.is_some()
            || !self.held_buttons.is_empty()
            || self.used.is_some_and(|t| now.duration_since(t) < BUSY_FOR);
        if busy || !ctx.shared_control {
            return out;
        }
        if let Some(peer) = ctx.peers.iter().find(|p| p.id == peer_id) {
            let edge = opposite(peer.edge);
            self.enter(peer, |seq| WireMessage::Attach { edge, seq }, &mut out);
            self.tallies.push(Tally::Switch(Method::Touch));
            // Shows on this screen where its input is going.
            let (x, y) = ctx.cursor;
            out.extend(effect(ctx.screens, peer.edge, x, y, false).map(|a| named(a, &peer.name)));
        }
        out
    }

    pub fn remote_peer(&self) -> Option<&str> {
        self.remote.as_ref().map(|r| r.peer_id.as_str())
    }

    /// Starts controlling `peer`, telling it where to put the pointer with `message`.
    fn enter(
        &mut self,
        peer: &PeerView,
        message: impl FnOnce(u32) -> WireMessage,
        out: &mut Vec<Action>,
    ) {
        self.returning = None;
        self.away = None;
        self.push = None;
        self.seq = self.seq.wrapping_add(1);
        self.remote = Some(Remote {
            peer_id: peer.id.clone(),
            seq: self.seq,
            keys: peer.keys.clone(),
            options: peer.options.clone(),
            windows_keys: peer.windows_keys,
        });
        self.lone = None;
        self.sent_keys.clear();
        self.added.clear();
        self.overlay = None;
        self.translated.clear();
        self.sent_buttons.clear();
        out.push(Action::ToTarget(peer.id.clone(), message(self.seq)));
        out.push(Action::Lock(true));
        out.push(Action::Active(Some(peer.id.clone())));
        self.tallies.push(Tally::Entered);
    }

    /// Brings the pointer home. `tell` sends the release to the other device.
    fn leave(&mut self, tell: bool, out: &mut Vec<Action>) {
        let Some(remote) = self.remote.take() else {
            return;
        };
        self.sent_keys.clear();
        self.added.clear();
        self.overlay = None;
        self.translated.clear();
        self.sent_buttons.clear();
        if tell {
            out.push(Action::ToTarget(remote.peer_id, WireMessage::ReleaseAll));
        }
        out.push(Action::Lock(false));
        out.push(Action::Active(None));
        self.tallies.push(Tally::Left);
    }

    /// Releases everything that the controlling device was holding here.
    fn release_injected(&mut self, out: &mut Vec<Action>) {
        out.extend(self.injected_keys.drain().map(|k| Action::Key(k, 0, false)));
        out.extend(
            self.injected_buttons
                .drain()
                .map(|b| Action::Button(b, false)),
        );
        self.controlled = None;
    }

    /// Switches to `target` (or the first peer), or comes back if already away.
    /// The pointer keeps its relative position on screen, with no warp effect.
    pub fn toggle(&mut self, target: Option<&str>, ctx: &Ctx) -> Vec<Action> {
        let mut out = Vec::new();
        if let Some(remote) = &self.remote {
            self.returning = Some((remote.peer_id.clone(), remote.seq));
            self.leave(true, &mut out);
            self.tallies.push(Tally::Switch(Method::Shortcut));
            return out;
        }
        let peer = match target {
            Some(id) => ctx.peers.iter().find(|p| p.id == id),
            None => ctx.peers.first(),
        };
        if let Some(peer) = peer {
            self.release_injected(&mut out);
            let (x, y) = ctx.cursor;
            if let Some((x_norm, y_norm)) = position_on_screen(ctx.screens, x, y) {
                let edge = opposite(peer.edge);
                let message = |seq| WireMessage::PointerEnter {
                    edge,
                    x_norm,
                    y_norm,
                    seq,
                };
                self.enter(peer, message, &mut out);
                self.tallies.push(Tally::Switch(Method::Shortcut));
            }
        }
        out
    }

    /// Brings the pointer back if it is away, and never sends it out.
    pub fn bring_back(&mut self, ctx: &Ctx) -> Vec<Action> {
        if self.remote.is_none() {
            return Vec::new();
        }
        self.toggle(None, ctx)
    }

    /// Handles local input. Returns whether to hide it from this device.
    pub fn on_local(
        &mut self,
        event: KvmHookEvent,
        ctx: &Ctx,
        now: Instant,
    ) -> (bool, Vec<Action>) {
        let mut out = Vec::new();
        let swallow = match event {
            KvmHookEvent::PointerMove { x, y, dx, dy } => {
                self.on_local_move(x, y, dx, dy, ctx, now, &mut out)
            }
            KvmHookEvent::Button {
                button,
                modifiers,
                down,
            } => self.on_local_button(button, modifiers, down, ctx, now, &mut out),
            KvmHookEvent::Key {
                hid_usage,
                modifiers,
                down,
            } => self.on_local_key(hid_usage, modifiers, down, ctx, now, &mut out),
            KvmHookEvent::Wheel { dx, dy } => match &self.remote {
                Some(remote) => {
                    self.lone = None;
                    out.push(Action::ToTarget(
                        remote.peer_id.clone(),
                        WireMessage::Wheel {
                            dx,
                            dy,
                            flags: WHEEL_FLAGS | if self.natural { WHEEL_NATURAL } else { 0 },
                        },
                    ));
                    true
                }
                None => false,
            },
        };
        (swallow, out)
    }

    #[allow(clippy::too_many_arguments)]
    fn on_local_move(
        &mut self,
        x: i32,
        y: i32,
        dx: i32,
        dy: i32,
        ctx: &Ctx,
        now: Instant,
        out: &mut Vec<Action>,
    ) -> bool {
        let clamp = |v: i32| v.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
        if let Some(remote) = &self.remote {
            if dx != 0 || dy != 0 {
                out.push(Action::ToTarget(
                    remote.peer_id.clone(),
                    WireMessage::MouseMoveRel {
                        dx: clamp(dx),
                        dy: clamp(dy),
                    },
                ));
            }
            return true;
        }
        if let Some(controlled) = self.controlled.as_ref().filter(|_| !ctx.shared_control) {
            // Touching this device's own mouse takes the pointer back.
            if dx.abs() + dy.abs() >= TAKEOVER_DISTANCE {
                let msg = WireMessage::EdgeLeave {
                    seq: controlled.seq,
                    pos_norm: position_on_edge(ctx.screens, controlled.entry_edge, x, y),
                };
                out.push(Action::ToController(controlled.peer_id.clone(), msg));
                self.release_injected(out);
            }
            return false;
        }
        let Some(peer) = ctx
            .peers
            .iter()
            .find(|p| pushes(ctx.screens, x, y, dx, dy, p.edge))
        else {
            self.drop_push();
            return false;
        };
        if !self.pushed_through(dx, dy, peer.edge, now) {
            return false;
        }
        if self.held_buttons.contains(&0) {
            // Dragging a browser window to the edge hands its page over.
            if self
                .last_handoff
                .is_none_or(|t| now.duration_since(t) >= HANDOFF_COOLDOWN)
            {
                self.last_handoff = Some(now);
                out.push(Action::Handoff);
            }
            return false;
        }
        if !self.held_buttons.is_empty() {
            return false;
        }
        self.release_injected(out);
        let edge = opposite(peer.edge);
        let pos_norm = position_on_edge(ctx.screens, peer.edge, x, y);
        let message = |seq| WireMessage::EdgeEnter {
            edge,
            pos_norm,
            seq,
        };
        self.enter(peer, message, out);
        self.tallies.push(Tally::Switch(Method::Border));
        out.extend(effect(ctx.screens, peer.edge, x, y, false));
        true
    }

    fn on_local_button(
        &mut self,
        button: u8,
        modifiers: u8,
        down: bool,
        ctx: &Ctx,
        now: Instant,
        out: &mut Vec<Action>,
    ) -> bool {
        self.tap = None;
        self.lone = None;
        if down {
            let modifiers = if self.remote.is_some() {
                self.modifiers
            } else {
                modifiers
            };
            if self.matcher.evaluate_mouse_down(
                button,
                modifiers,
                now,
                ctx.window_ms,
                ctx.primary,
                ctx.secondary,
            ) {
                self.eat_buttons.insert(button);
                out.extend(self.toggle(None, ctx));
                return true;
            }
            self.held_buttons.insert(button);
        } else {
            self.held_buttons.remove(&button);
            if self.eat_buttons.remove(&button) {
                return true;
            }
        }
        let Some(remote) = &self.remote else {
            return false;
        };
        let msg = if down {
            self.sent_buttons.insert(button);
            self.tallies.push(Tally::Click);
            WireMessage::MouseDown { button }
        } else if self.sent_buttons.remove(&button) {
            WireMessage::MouseUp { button }
        } else {
            // Pressed before leaving, so this device must see the release.
            return false;
        };
        out.push(Action::ToTarget(remote.peer_id.clone(), msg));
        true
    }

    fn on_local_key(
        &mut self,
        hid: u16,
        modifiers: u8,
        down: bool,
        ctx: &Ctx,
        now: Instant,
        out: &mut Vec<Action>,
    ) -> bool {
        let bit = modifier_bit(hid);
        let flagged = modifiers;
        // Any other key press means the modifier is not being tapped.
        let tapped = self.lone.take().filter(|(key, _)| *key == hid);
        // While away, the OS may not record swallowed keys, so track them here.
        let modifiers = if self.remote.is_some() {
            self.modifiers
        } else {
            modifiers
        };
        match bit {
            Some(bit) if down => {
                self.tap = (modifiers & !bit == 0).then_some(bit);
                self.modifiers = modifiers | bit;
            }
            Some(bit) => {
                self.modifiers = modifiers & !bit;
                if self.tap.take() == Some(bit)
                    && self.matcher.evaluate_modifier_tap(
                        bit,
                        now,
                        ctx.window_ms,
                        ctx.primary,
                        ctx.secondary,
                    )
                {
                    // Forward the release first so nothing stays held there.
                    if self.sent_keys.remove(&hid) {
                        self.send_key(hid, false, out);
                    }
                    out.extend(self.toggle(None, ctx));
                    return false;
                }
            }
            None => self.tap = None,
        }
        if down && bit.is_none() {
            if self.remote.is_some()
                && hid == ESCAPE_HID
                && modifiers & ESCAPE_MODIFIERS == ESCAPE_MODIFIERS
            {
                self.eat_keys.insert(hid);
                self.leave(true, out);
                self.tallies.push(Tally::Switch(Method::Shortcut));
                return true;
            }
            if self.shortcut(hid, modifiers, out) {
                return true;
            }
            let is = |trigger: &SwitchTrigger| {
                matches!(trigger, SwitchTrigger::KeyCombo { hid_usage, modifiers: wanted, .. }
                    if *hid_usage == hid && modifiers == *wanted)
            };
            let asked = if is(ctx.tab) {
                Some((Action::SendTab, WireMessage::TabPicker))
            } else if is(ctx.text) {
                Some((Action::SendText, WireMessage::TextPicker))
            } else {
                None
            };
            if let Some((here, there)) = asked {
                // A held key repeats, and asks once. What is sent comes from
                // the screen being looked at.
                if self.eat_keys.insert(hid) {
                    out.push(match &self.remote {
                        Some(remote) => Action::ToTarget(remote.peer_id.clone(), there),
                        None => here,
                    });
                }
                return true;
            }
            if self
                .matcher
                .evaluate_key_down(hid, modifiers, ctx.primary, ctx.secondary)
            {
                self.eat_keys.insert(hid);
                out.extend(self.toggle(None, ctx));
                return true;
            }
            // With Ctrl, Alt or Cmd/Win it is a shortcut; Shift alone types.
            let here = self
                .remote
                .as_ref()
                .is_some_and(|r| r.options.shortcuts_here);
            // Editing goes where the typing goes, even so.
            if here && is_editing_shortcut(hid, modifiers, ctx.command) {
                if self.eat_keys.insert(hid) {
                    self.tallies.push(Tally::Key);
                }
                self.edit_there(hid, modifiers, out);
                return true;
            }
            if here && modifiers & !2 != 0 {
                if self.eat_keys.insert(hid) {
                    self.lift_modifiers(out);
                    out.push(Action::Replay(Combo {
                        hid_usage: hid,
                        modifiers,
                    }));
                }
                return true;
            }
        }
        if !down && self.eat_keys.remove(&hid) {
            return true;
        }
        if !down {
            if let Some(there) = self.translated.remove(&hid) {
                self.send_overlaid(there, false, out);
                if self.overlay.as_ref().is_some_and(|o| o.anchor == 0) {
                    self.end_overlay(out);
                }
                return true;
            }
        }
        let Some(remote) = &self.remote else {
            return false;
        };
        let windows_keys = remote.windows_keys;
        let tap = remote.options.taps.get(&hid).copied();
        if down {
            // Only the modifier itself, pressed with nothing else held.
            if tap.is_some() && modifiers == 0 {
                self.lone = Some((hid, now));
            }
            // A held key repeats, and is one key.
            let new = self.sent_keys.insert(hid);
            if new {
                self.tallies.push(Tally::Key);
            }
            if self.overlay.is_some() {
                // Modifiers wait until the translated shortcut is over.
                if bit.is_some() {
                    return true;
                }
                if SWITCHER_KEYS.contains(&hid) {
                    self.send_overlaid(hid, true, out);
                    return true;
                }
                self.end_overlay(out);
            }
            if new && bit.is_none() {
                self.add_modifiers(hid, flagged & !self.modifiers, out);
            }
            self.send_key(hid, true, out);
        } else if self.sent_keys.remove(&hid) {
            if let Some(overlay) = &self.overlay {
                if bit.is_some_and(|bit| overlay.anchor & bit != 0) {
                    self.end_overlay(out);
                } else if bit.is_none() {
                    self.send_overlaid(hid, false, out);
                }
                return true;
            }
            self.send_key(hid, false, out);
            for modifier in self.added.remove(&hid).unwrap_or_default() {
                self.send_key(modifier, false, out);
            }
            let quick = tapped.is_some_and(|(_, since)| now.duration_since(since) <= TAP_TIME);
            if let (true, Some(there), Some(_)) = (quick, tap, windows_keys) {
                let there = self.sent_as(there);
                // Unless holding it already presses that key there.
                let mapped = self.remote.as_ref().and_then(|r| r.keys.get(&hid));
                if mapped.unwrap_or(&hid) != &there {
                    self.tap_there(there, out);
                }
            }
        } else {
            return false;
        }
        true
    }

    /// Applies a mapped shortcut. Returns whether `hid` was one.
    fn shortcut(&mut self, hid: u16, modifiers: u8, out: &mut Vec<Action>) -> bool {
        let Some(remote) = &self.remote else {
            return false;
        };
        let pressed = Combo {
            hid_usage: hid,
            modifiers,
        };
        let translation = remote.options.shortcuts.iter().find(|s| s.from == pressed);
        let Some(&Shortcut { from, to }) = translation else {
            return false;
        };
        if remote.options.shortcuts_here || remote.windows_keys.is_none() {
            return false;
        }
        if !self.translated.contains_key(&hid) {
            self.tallies.push(Tally::Key);
        }
        let modifiers: Vec<u16> = (0xE0..=0xE3)
            .filter(|&m| modifier_bit(m).is_some_and(|bit| to.modifiers & bit != 0))
            .map(|m| self.sent_as(m))
            .collect();
        self.hold_there(&modifiers, out);
        // Shift often changes during a window switch, so it does not end one.
        let anchor = match from.modifiers & !2 {
            0 => from.modifiers,
            other => other,
        };
        self.overlay = Some(Overlay { modifiers, anchor });
        self.translated.insert(hid, to.hid_usage);
        self.send_overlaid(to.hid_usage, true, out);
        true
    }

    /// The key to send so that `there` is pressed on the other device.
    fn sent_as(&self, there: u16) -> u16 {
        match self.remote.as_ref().and_then(|r| r.windows_keys) {
            // Ctrl and the Windows key swap on arrival.
            Some((ctrl, _)) if there == 0xE0 => ctrl,
            Some((_, win)) if there == 0xE3 => win,
            _ => there,
        }
    }

    /// The modifiers the other device is holding, as sent.
    fn modifiers_there(&self) -> Vec<u16> {
        match (&self.overlay, &self.remote) {
            (Some(overlay), _) => overlay.modifiers.clone(),
            (None, Some(remote)) => self.mapped_held(&remote.keys),
            (None, None) => Vec::new(),
        }
    }

    /// The modifiers held here, as mapped for the other device.
    fn mapped_held(&self, keys: &KeyMap) -> Vec<u16> {
        let mut held: Vec<u16> = self
            .held_there()
            .filter(|&hid| modifier_bit(hid).is_some())
            .map(|hid| *keys.get(&hid).unwrap_or(&hid))
            .collect();
        held.sort_unstable();
        held.dedup();
        held
    }

    /// Presses and releases until the other device holds exactly `wanted`.
    fn hold_there(&self, wanted: &[u16], out: &mut Vec<Action>) {
        self.change_held(self.modifiers_there(), wanted, out);
    }

    /// Presses and releases until the other device, holding `held`, holds
    /// exactly `wanted`.
    fn change_held(&self, mut held: Vec<u16>, wanted: &[u16], out: &mut Vec<Action>) {
        let Some(remote) = &self.remote else {
            return;
        };
        let mask = |held: &[u16]| {
            held.iter()
                .filter_map(|&hid| modifier_bit(hid))
                .fold(0, |all, bit| all | bit)
        };
        // Press first: the Windows key or Alt released on its own opens a menu.
        for &hid_usage in wanted {
            if !held.contains(&hid_usage) {
                held.push(hid_usage);
                let msg = WireMessage::KeyDown {
                    hid_usage,
                    modifiers: mask(&held),
                };
                out.push(Action::ToTarget(remote.peer_id.clone(), msg));
            }
        }
        for hid_usage in held.clone() {
            if !wanted.contains(&hid_usage) {
                held.retain(|&h| h != hid_usage);
                let msg = WireMessage::KeyUp {
                    hid_usage,
                    modifiers: mask(&held),
                };
                out.push(Action::ToTarget(remote.peer_id.clone(), msg));
            }
        }
    }

    /// Presses and releases an editing shortcut on the other device, with the
    /// automatic swap and not the maps, so that copy stays copy.
    fn edit_there(&self, hid_usage: u16, modifiers: u8, out: &mut Vec<Action>) {
        let Some(remote) = &self.remote else {
            return;
        };
        let before = self.modifiers_there();
        let wanted: Vec<u16> = (0xE0..=0xE3)
            .filter_map(|left| {
                let bit = modifier_bit(left).filter(|bit| modifiers & bit != 0)?;
                // Either side will do, if one is held there already.
                let held = before.iter().find(|&&h| modifier_bit(h) == Some(bit));
                Some(held.copied().unwrap_or(left))
            })
            .collect();
        self.change_held(before.clone(), &wanted, out);
        for msg in [
            WireMessage::KeyDown {
                hid_usage,
                modifiers,
            },
            WireMessage::KeyUp {
                hid_usage,
                modifiers,
            },
        ] {
            out.push(Action::ToTarget(remote.peer_id.clone(), msg));
        }
        self.change_held(wanted, &before, out);
    }

    /// Sends a key with the overlaid modifiers.
    fn send_overlaid(&self, hid_usage: u16, down: bool, out: &mut Vec<Action>) {
        let Some(remote) = &self.remote else {
            return;
        };
        let modifiers = self
            .modifiers_there()
            .into_iter()
            .filter_map(modifier_bit)
            .fold(0, |all, bit| all | bit);
        let msg = if down {
            WireMessage::KeyDown {
                hid_usage,
                modifiers,
            }
        } else {
            WireMessage::KeyUp {
                hid_usage,
                modifiers,
            }
        };
        out.push(Action::ToTarget(remote.peer_id.clone(), msg));
    }

    /// Goes back to the modifiers that are actually held.
    fn end_overlay(&mut self, out: &mut Vec<Action>) {
        let Some(remote) = &self.remote else {
            return;
        };
        let held = self.mapped_held(&remote.keys);
        self.hold_there(&held, out);
        self.overlay = None;
    }

    /// Presses and releases a key on the other device, as it is sent.
    fn tap_there(&self, hid_usage: u16, out: &mut Vec<Action>) {
        let Some(remote) = &self.remote else {
            return;
        };
        let modifiers = modifier_bit(hid_usage).unwrap_or(0);
        for msg in [
            WireMessage::KeyDown {
                hid_usage,
                modifiers,
            },
            WireMessage::KeyUp {
                hid_usage,
                modifiers: 0,
            },
        ] {
            out.push(Action::ToTarget(remote.peer_id.clone(), msg));
        }
    }

    /// Releases the modifiers held on the other device, before a shortcut that
    /// stays here.
    fn lift_modifiers(&mut self, out: &mut Vec<Action>) {
        if !self.modifiers_there().is_empty() {
            // Windows opens a menu when the Windows key or Alt is released with
            // nothing in between.
            if let Some((ctrl, _)) = self.remote.as_ref().and_then(|r| r.windows_keys) {
                self.tap_there(ctrl, out);
            }
            self.hold_there(&[], out);
        }
        self.overlay = None;
        self.added.clear();
        self.sent_keys.retain(|&hid| modifier_bit(hid).is_none());
    }

    /// Input that an app on this device typed. It goes to the controlled device
    /// while shortcuts run here. Shortcuts are swapped as usual, not mapped, so that a paste
    /// stays a paste.
    pub fn on_app_input(&mut self, input: AppInput) -> (bool, Vec<Action>) {
        let mut out = Vec::new();
        let Some(remote) = self.remote.as_ref().filter(|r| r.options.shortcuts_here) else {
            return (false, out);
        };
        let peer = remote.peer_id.clone();
        match input {
            AppInput::Text(text) => {
                out.push(Action::ToTarget(peer, WireMessage::TextInput { text }));
            }
            AppInput::Key {
                hid_usage,
                modifiers,
                down: true,
            } => {
                if hid_usage == V_HID && modifiers & 8 != 0 {
                    out.push(Action::SendClipboard(peer.clone()));
                }
                let held: Vec<u16> = (0xE0..=0xE3)
                    .filter(|hid| modifier_bit(*hid).is_some_and(|bit| modifiers & bit != 0))
                    .filter(|hid| !self.sent_keys.contains(hid))
                    .collect();
                let down = |hid_usage| WireMessage::KeyDown {
                    hid_usage,
                    modifiers,
                };
                let up = |hid_usage| WireMessage::KeyUp {
                    hid_usage,
                    modifiers,
                };
                let messages = held
                    .iter()
                    .copied()
                    .map(down)
                    .chain([down(hid_usage), up(hid_usage)])
                    .chain(held.iter().rev().copied().map(up));
                out.extend(messages.map(|m| Action::ToTarget(peer.clone(), m)));
            }
            // Released with its press, above.
            AppInput::Key { down: false, .. } => {}
        }
        (true, out)
    }

    /// Presses the modifiers that `key` is flagged with but that are not held.
    fn add_modifiers(&mut self, key: u16, missing: u8, out: &mut Vec<Action>) {
        // The left-hand Ctrl, Shift, Alt and Cmd/Win.
        for modifier in 0xE0..=0xE3 {
            if modifier_bit(modifier).is_some_and(|bit| missing & bit != 0) {
                self.added.entry(key).or_default().push(modifier);
                self.send_key(modifier, true, out);
            }
        }
    }

    /// Every key the other device is holding on this one's behalf, as named here.
    fn held_there(&self) -> impl Iterator<Item = u16> + '_ {
        self.sent_keys
            .iter()
            .chain(self.added.values().flatten())
            .copied()
    }

    /// The modifier flags to send, as the mapped keys would produce them.
    fn mapped_modifiers(&self, keys: &KeyMap) -> u8 {
        let mapped = |hid| modifier_bit(*keys.get(&hid).unwrap_or(&hid)).unwrap_or(0);
        let held = self.modifiers
            | self
                .added
                .values()
                .flatten()
                .filter_map(|&hid| modifier_bit(hid))
                .fold(0, |all, bit| all | bit);
        (0xE0..=0xE3).fold(0, |all, left| {
            let bit = modifier_bit(left).unwrap_or(0);
            if held & bit == 0 {
                return all;
            }
            let mut sides = self
                .held_there()
                .filter(|&hid| modifier_bit(hid) == Some(bit))
                .peekable();
            // Held since before leaving, so which side it is was not recorded.
            if sides.peek().is_none() {
                return all | mapped(left);
            }
            sides.fold(all, |all, hid| all | mapped(hid))
        })
    }

    /// Sends a key, as mapped for the device being controlled. Call after
    /// `sent_keys` and `added` are up to date.
    fn send_key(&self, hid: u16, down: bool, out: &mut Vec<Action>) {
        let Some(remote) = &self.remote else {
            return;
        };
        let mapped = |hid: u16| *remote.keys.get(&hid).unwrap_or(&hid);
        let hid_usage = mapped(hid);
        // Two keys can map to one: it stays down until both are up.
        if !down && self.held_there().any(|held| mapped(held) == hid_usage) {
            return;
        }
        let modifiers = self.mapped_modifiers(&remote.keys);
        let msg = if down {
            WireMessage::KeyDown {
                hid_usage,
                modifiers,
            }
        } else {
            WireMessage::KeyUp {
                hid_usage,
                modifiers,
            }
        };
        out.push(Action::ToTarget(remote.peer_id.clone(), msg));
    }

    /// Handles input arriving from a controlling device.
    pub fn on_controller(
        &mut self,
        peer_id: &str,
        msg: WireMessage,
        os: (&str, &str),
        screens: &[Rect],
        cursor: (i32, i32),
    ) -> Vec<Action> {
        let mut out = Vec::new();
        let (from_os, to_os) = os;
        // This device has meanwhile taken control the other way.
        if matches!(msg, WireMessage::Attach { .. }) && self.remote.is_some() {
            return out;
        }
        if let WireMessage::EdgeEnter { edge, seq, .. }
        | WireMessage::PointerEnter { edge, seq, .. }
        | WireMessage::Attach { edge, seq } = msg
        {
            // Two devices cannot control each other at the same time.
            self.leave(true, &mut out);
            self.release_injected(&mut out);
            self.away = None;
            self.push = None;
            self.carry = (0.0, 0.0);
            self.scroll_carry = (0.0, 0.0);
            self.controlled = Some(Controlled {
                peer_id: peer_id.to_string(),
                entry_edge: edge,
                seq,
            });
            match msg {
                WireMessage::EdgeEnter { pos_norm, .. } => {
                    let (x, y) = entry_point(screens, edge, pos_norm);
                    out.push(Action::SetCursor(x, y));
                    out.extend(effect(screens, edge, x, y, true));
                }
                WireMessage::PointerEnter { x_norm, y_norm, .. } => {
                    if let Some((x, y)) = point_on_screen(screens, cursor, (x_norm, y_norm)) {
                        out.push(Action::SetCursor(x, y));
                    }
                }
                _ => {}
            }
            return out;
        }
        let Some(controlled) = self.controlled.as_ref().filter(|c| c.peer_id == peer_id) else {
            return out;
        };
        match msg {
            WireMessage::MouseMoveRel { dx, dy } => {
                let (x, y) = cursor;
                let (edge, seq) = (controlled.entry_edge, controlled.seq);
                let at_edge = self.injected_buttons.is_empty()
                    && pushes(screens, x, y, dx.into(), dy.into(), edge);
                if !at_edge {
                    self.drop_push();
                }
                if at_edge && self.pushed_through(dx.into(), dy.into(), edge, Instant::now()) {
                    let msg = WireMessage::EdgeLeave {
                        seq,
                        pos_norm: position_on_edge(screens, edge, x, y),
                    };
                    out.push(Action::ToController(peer_id.to_string(), msg));
                    self.release_injected(&mut out);
                    self.away = Some(peer_id.to_string());
                    out.extend(effect(screens, edge, x, y, false));
                } else {
                    // The push at the edge above uses the movement as sent, so
                    // that the edge failsafe feels the same at any speed.
                    let (dx, dy) = self.scaled(dx, dy);
                    out.push(Action::Move(dx, dy));
                }
            }
            WireMessage::MouseDown { button } => {
                self.injected_buttons.insert(button);
                out.push(Action::Button(button, true));
            }
            WireMessage::MouseUp { button } => {
                self.injected_buttons.remove(&button);
                out.push(Action::Button(button, false));
            }
            WireMessage::Wheel { dx, dy, flags } => {
                let (dx, dy) = self.scrolled(dx, dy, flags & WHEEL_NATURAL != 0);
                out.push(Action::Wheel(dx, dy));
            }
            WireMessage::KeyDown {
                hid_usage,
                modifiers,
            } => {
                let (hid, modifiers) = translate_key(hid_usage, modifiers, from_os, to_os);
                self.injected_keys.insert(hid);
                out.push(Action::Key(hid, modifiers, true));
            }
            WireMessage::KeyUp {
                hid_usage,
                modifiers,
            } => {
                let (hid, modifiers) = translate_key(hid_usage, modifiers, from_os, to_os);
                self.injected_keys.remove(&hid);
                out.push(Action::Key(hid, modifiers, false));
            }
            WireMessage::MouseMoveAbs { x_norm, y_norm } => {
                out.push(Action::MoveTo(x_norm, y_norm))
            }
            WireMessage::TextInput { text } => out.push(Action::Text(text)),
            WireMessage::ReleaseAll => {
                if let Some((x_norm, y_norm)) = position_on_screen(screens, cursor.0, cursor.1) {
                    let msg = WireMessage::PointerAt {
                        seq: controlled.seq,
                        x_norm,
                        y_norm,
                    };
                    out.push(Action::ToController(peer_id.to_string(), msg));
                }
                self.release_injected(&mut out);
                self.away = Some(peer_id.to_string());
            }
            _ => {}
        }
        out
    }

    /// The controlled device reports that the pointer crossed back.
    pub fn on_return(&mut self, peer_id: &str, seq: u32, pos: u16, ctx: &Ctx) -> Vec<Action> {
        let mut out = Vec::new();
        let current = self
            .remote
            .as_ref()
            .is_some_and(|r| r.peer_id == peer_id && r.seq == seq);
        if !current {
            return out;
        }
        self.leave(false, &mut out);
        self.tallies.push(Tally::Switch(Method::Border));
        if let Some(peer) = ctx.peers.iter().find(|p| p.id == peer_id) {
            let (x, y) = entry_point(ctx.screens, peer.edge, pos);
            out.push(Action::SetCursor(x, y));
            out.extend(effect(ctx.screens, peer.edge, x, y, true));
        }
        out
    }

    /// After a jump back, moves the pointer to where it was on the other device.
    pub fn on_pointer_at(
        &mut self,
        peer_id: &str,
        seq: u32,
        pos: (u16, u16),
        ctx: &Ctx,
    ) -> Vec<Action> {
        let expected = self
            .returning
            .as_ref()
            .is_some_and(|(id, s)| id == peer_id && *s == seq);
        if !expected {
            return Vec::new();
        }
        self.returning = None;
        point_on_screen(ctx.screens, ctx.cursor, pos)
            .map(|(x, y)| Action::SetCursor(x, y))
            .into_iter()
            .collect()
    }

    /// Brings the pointer home when the connection used to control fails.
    pub fn abandon(&mut self, peer_id: &str) -> Vec<Action> {
        let mut out = Vec::new();
        if self.away.as_deref() == Some(peer_id) {
            self.away = None;
        }
        if self.remote_peer() == Some(peer_id) {
            self.leave(false, &mut out);
        }
        out
    }

    /// Ends any control in either direction, before pausing.
    pub fn pause(&mut self, ctx: &Ctx) -> Vec<Action> {
        let mut out = Vec::new();
        self.leave(true, &mut out);
        if let Some(c) = &self.controlled {
            let (x, y) = ctx.cursor;
            if let Some((x_norm, y_norm)) = position_on_screen(ctx.screens, x, y) {
                let pos_norm = match c.entry_edge {
                    ScreenEdge::Left | ScreenEdge::Right => y_norm,
                    _ => x_norm,
                };
                let leave = WireMessage::EdgeLeave {
                    seq: c.seq,
                    pos_norm,
                };
                out.push(Action::ToController(c.peer_id.clone(), leave));
            }
            self.release_injected(&mut out);
        }
        // Nothing held now will be seen to come up.
        self.held_buttons.clear();
        self.eat_keys.clear();
        out
    }

    /// Frees the pointer and every held input when a link goes away.
    pub fn on_link_lost(&mut self, peer_id: &str) -> Vec<Action> {
        let mut out = self.abandon(peer_id);
        if self
            .controlled
            .as_ref()
            .is_some_and(|c| c.peer_id == peer_id)
        {
            self.release_injected(&mut out);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: [Rect; 1] = [Rect {
        x: 0,
        y: 0,
        w: 1920,
        h: 1080,
    }];
    const OFF: SwitchTrigger = SwitchTrigger::Disabled;
    const TAB: SwitchTrigger = SwitchTrigger::KeyCombo {
        hid_usage: 0x17,
        modifiers: 5,
        double_tap: false,
    };

    fn peer(edge: ScreenEdge) -> [PeerView; 1] {
        [PeerView {
            id: "peer-1".into(),
            edge,
            name: "Other".into(),
            keys: KeyMap::new(),
            options: KeyboardOptions::default(),
            windows_keys: windows_keys("macos", "windows"),
        }]
    }

    fn ctx<'a>(peers: &'a [PeerView]) -> Ctx<'a> {
        Ctx {
            screens: &SCREEN,
            peers,
            primary: &OFF,
            secondary: &OFF,
            tab: &TAB,
            text: &OFF,
            window_ms: 320,
            cursor: (960, 540),
            shared_control: true,
            command: 8,
        }
    }

    fn sent(actions: &[Action]) -> Vec<WireMessage> {
        actions
            .iter()
            .filter_map(|a| match a {
                Action::ToTarget(_, m) | Action::ToController(_, m) => Some(m.clone()),
                _ => None,
            })
            .collect()
    }

    fn moved(x: i32, dx: i32) -> KvmHookEvent {
        KvmHookEvent::PointerMove {
            x,
            y: 540,
            dx,
            dy: 0,
        }
    }

    #[test]
    fn pointer_speed_scales_movement_without_losing_fractions() {
        let mut kvm = Kvm {
            speed: Some(1.5),
            ..Kvm::default()
        };
        let os = ("windows", "macos");
        let enter = WireMessage::Attach {
            edge: ScreenEdge::Left,
            seq: 1,
        };
        kvm.on_controller("peer-1", enter, os, &SCREEN, (900, 500));
        let step = WireMessage::MouseMoveRel { dx: 1, dy: -3 };
        let mut total = (0, 0);
        for _ in 0..4 {
            for action in kvm.on_controller("peer-1", step.clone(), os, &SCREEN, (900, 500)) {
                if let Action::Move(dx, dy) = action {
                    total = (total.0 + dx, total.1 + dy);
                }
            }
        }
        assert_eq!(total, (6, -18));
    }

    #[test]
    fn scrolling_can_follow_either_device() {
        let wheel = |here: Option<bool>, speed: Option<f64>, flags: u8| {
            let mut kvm = Kvm {
                scroll_direction: here,
                scroll_speed: speed,
                ..Kvm::default()
            };
            let os = ("windows", "macos");
            let enter = WireMessage::Attach {
                edge: ScreenEdge::Left,
                seq: 1,
            };
            kvm.on_controller("peer-1", enter, os, &SCREEN, (900, 500));
            let msg = WireMessage::Wheel {
                dx: 0,
                dy: 10,
                flags,
            };
            kvm.on_controller("peer-1", msg, os, &SCREEN, (900, 500))
        };
        // As sent.
        assert_eq!(wheel(None, None, 1), [Action::Wheel(0, 10)]);
        // This device scrolls naturally and the sender does not.
        assert_eq!(wheel(Some(true), None, 1), [Action::Wheel(0, -10)]);
        // Both scroll naturally, so nothing changes.
        assert_eq!(wheel(Some(true), None, 3), [Action::Wheel(0, 10)]);
        assert_eq!(wheel(Some(false), Some(2.0), 3), [Action::Wheel(0, -20)]);
    }

    #[test]
    fn a_touch_on_the_border_does_not_cross_until_it_is_pushed() {
        let right = peer(ScreenEdge::Right);
        let mut kvm = Kvm {
            resistance: Resistance {
                distance: 100,
                hold: Duration::from_millis(200),
            },
            ..Kvm::default()
        };
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        // One hard flick, then a pause: the push starts over.
        assert!(!kvm.on_local(moved(1919, 500), &ctx(&right), at(0)).0);
        assert!(!kvm.on_local(moved(1919, 60), &ctx(&right), at(600)).0);
        assert!(!kvm.on_local(moved(1919, 60), &ctx(&right), at(700)).0);
        assert!(kvm.on_local(moved(1919, 1), &ctx(&right), at(800)).0);
    }

    #[test]
    fn using_the_device_the_pointer_left_brings_the_input_there() {
        let right = peer(ScreenEdge::Right);
        let left = peer(ScreenEdge::Left);
        let (mut mac, mut pc) = (Kvm::default(), Kvm::default());
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let key = KvmHookEvent::Key {
            hid_usage: 0x04,
            modifiers: 0,
            down: true,
        };
        let claims = |actions: &[Action]| sent(actions).contains(&WireMessage::Claim);

        // Devices that never shared the pointer stay independent.
        assert!(!claims(&pc.on_hook(key, &ctx(&left), at(0)).1));

        // The Mac goes to the PC and comes back.
        let out = mac.on_local(moved(1919, 40), &ctx(&right), at(10)).1;
        let enter = sent(&out)[0].clone();
        pc.on_controller("peer-1", enter, ("macos", "windows"), &SCREEN, (0, 0));
        pc.on_controller(
            "peer-1",
            WireMessage::ReleaseAll,
            ("macos", "windows"),
            &SCREEN,
            (0, 0),
        );
        mac.toggle(None, &ctx(&right));

        // A nudge is not enough; a key press is.
        assert!(!claims(&pc.on_hook(moved(900, 5), &ctx(&left), at(3000)).1));
        assert!(claims(&pc.on_hook(key, &ctx(&left), at(4000)).1));

        let out = mac.on_claim("peer-1", &ctx(&right), at(4010));
        assert_eq!(mac.remote_peer(), Some("peer-1"));
        let attach = sent(&out)[0].clone();
        assert!(matches!(attach, WireMessage::Attach { .. }));
        let there = pc.on_controller("peer-1", attach, ("macos", "windows"), &SCREEN, (5, 5));
        assert!(there.is_empty(), "the pointer stays where it is");
        assert!(mac.on_local(key, &ctx(&right), at(4020)).0);
    }

    #[test]
    fn switches_keys_and_stopped_touches_are_tallied() {
        let right = peer(ScreenEdge::Right);
        let mut kvm = Kvm {
            resistance: Resistance {
                distance: 100,
                hold: Duration::ZERO,
            },
            ..Kvm::default()
        };
        let now = Instant::now();
        kvm.on_local(moved(1919, 20), &ctx(&right), now);
        kvm.on_local(moved(900, -20), &ctx(&right), now);
        assert_eq!(kvm.tallies, [Tally::Blocked]);

        kvm.tallies.clear();
        kvm.on_local(moved(1919, 200), &ctx(&right), now);
        let key = KvmHookEvent::Key {
            hid_usage: 0x04,
            modifiers: 0,
            down: true,
        };
        kvm.on_local(key, &ctx(&right), now);
        kvm.on_local(key, &ctx(&right), now);
        kvm.toggle(None, &ctx(&right));
        assert_eq!(
            kvm.tallies,
            [
                Tally::Entered,
                Tally::Switch(Method::Border),
                Tally::Key,
                Tally::Left,
                Tally::Switch(Method::Shortcut),
            ]
        );
    }

    #[test]
    fn bringing_the_pointer_back_never_sends_it_out() {
        let right = peer(ScreenEdge::Right);
        let mut kvm = Kvm::default();
        assert!(kvm.bring_back(&ctx(&right)).is_empty());
        assert!(kvm.remote.is_none());
        kvm.toggle(None, &ctx(&right));
        assert!(kvm.remote.is_some());
        assert!(!kvm.bring_back(&ctx(&right)).is_empty());
        assert!(kvm.remote.is_none());
    }

    #[test]
    fn the_send_tab_shortcut_asks_on_the_screen_being_looked_at() {
        let right = peer(ScreenEdge::Right);
        let mut kvm = Kvm::default();
        let now = Instant::now();
        let t = |modifiers, down| KvmHookEvent::Key {
            hid_usage: 0x17,
            modifiers,
            down,
        };
        // Without its modifiers it is an ordinary letter.
        assert!(!kvm.on_local(t(0, true), &ctx(&right), now).0);

        let (swallow, out) = kvm.on_local(t(5, true), &ctx(&right), now);
        assert!(swallow && out == [Action::SendTab]);
        // Held down, it asks once.
        let (swallow, out) = kvm.on_local(t(5, true), &ctx(&right), now);
        assert!(swallow && out.is_empty());
        assert!(kvm.on_local(t(5, false), &ctx(&right), now).0);

        // On the other device, that one is asked.
        kvm.toggle(None, &ctx(&right));
        for (hid_usage, modifiers) in [(0xE0, 1), (0xE2, 5)] {
            let held = KvmHookEvent::Key {
                hid_usage,
                modifiers,
                down: true,
            };
            kvm.on_local(held, &ctx(&right), now);
        }
        let out = kvm.on_local(t(5, true), &ctx(&right), now).1;
        assert_eq!(sent(&out), [WireMessage::TabPicker]);
    }

    #[test]
    fn a_shortcut_needs_exactly_its_modifiers() {
        let right = peer(ScreenEdge::Right);
        let mut kvm = Kvm::default();
        let extra = KvmHookEvent::Key {
            hid_usage: 0x17,
            modifiers: 7,
            down: true,
        };
        let (swallow, out) = kvm.on_local(extra, &ctx(&right), Instant::now());
        assert!(!swallow && out.is_empty());
    }

    #[test]
    fn a_device_in_use_refuses_a_claim() {
        let right = peer(ScreenEdge::Right);
        let mut mac = Kvm::default();
        let now = Instant::now();
        let key = KvmHookEvent::Key {
            hid_usage: 0x04,
            modifiers: 0,
            down: true,
        };
        mac.on_hook(key, &ctx(&right), now);
        assert!(mac.on_claim("peer-1", &ctx(&right), now).is_empty());
        let later = now + Duration::from_secs(2);
        assert!(!mac.on_claim("peer-1", &ctx(&right), later).is_empty());
    }

    #[test]
    fn pointer_crosses_to_the_other_device_and_back() {
        let right = peer(ScreenEdge::Right);
        let (mut source, mut target) = (Kvm::default(), Kvm::default());
        let push = KvmHookEvent::PointerMove {
            x: 1919,
            y: 540,
            dx: 4,
            dy: 0,
        };
        let (swallow, actions) = source.on_local(push, &ctx(&right), Instant::now());
        assert!(swallow);
        assert_eq!(source.remote_peer(), Some("peer-1"));
        let enter = sent(&actions).remove(0);
        assert!(matches!(
            enter,
            WireMessage::EdgeEnter {
                edge: ScreenEdge::Left,
                ..
            }
        ));

        let os = ("windows", "macos");
        let arrived = target.on_controller("me", enter, os, &SCREEN, (0, 0));
        assert!(arrived
            .iter()
            .any(|a| matches!(a, Action::SetCursor(3, 539 | 540))));
        assert!(arrived
            .iter()
            .any(|a| matches!(a, Action::Effect(e) if e.entering)));

        // Moving on stays there; pushing past the entry edge comes back.
        let onward = WireMessage::MouseMoveRel { dx: 5, dy: 0 };
        assert_eq!(
            target.on_controller("me", onward, os, &SCREEN, (3, 540)),
            vec![Action::Move(5, 0)]
        );
        let back = WireMessage::MouseMoveRel { dx: -5, dy: 0 };
        let actions = target.on_controller("me", back, os, &SCREEN, (0, 540));
        let WireMessage::EdgeLeave { seq, pos_norm } = sent(&actions).remove(0) else {
            panic!("expected EdgeLeave");
        };

        let actions = source.on_return("peer-1", seq, pos_norm, &ctx(&right));
        assert_eq!(source.remote_peer(), None);
        assert!(actions.contains(&Action::Lock(false)));
        assert!(actions
            .iter()
            .any(|a| matches!(a, Action::SetCursor(1916, 539 | 540))));
    }

    #[test]
    fn inner_monitor_borders_do_not_switch() {
        let screens = [
            SCREEN[0],
            Rect {
                x: 1920,
                y: 0,
                w: 1280,
                h: 720,
            },
        ];
        let edge = ScreenEdge::Right;
        assert!(!pushes(&screens, 1919, 300, 5, 0, edge));
        assert!(pushes(&screens, 1919, 900, 5, 0, edge));
        assert!(pushes(&screens, 3199, 300, 5, 0, edge));
    }

    #[test]
    fn both_devices_share_control_while_one_is_switched_over() {
        let left = peer(ScreenEdge::Left);
        let mut target = Kvm::default();
        let os = ("macos", "windows");
        let enter = WireMessage::EdgeEnter {
            edge: ScreenEdge::Left,
            pos_norm: 0,
            seq: 1,
        };
        target.on_controller("peer-1", enter, os, &SCREEN, (0, 0));

        // Using this device's own mouse leaves the other one in control.
        let nudge = KvmHookEvent::PointerMove {
            x: 900,
            y: 500,
            dx: 40,
            dy: 8,
        };
        let (swallow, actions) = target.on_local(nudge, &ctx(&left), Instant::now());
        assert!(!swallow && actions.is_empty());
        let key = WireMessage::KeyDown {
            hid_usage: 0x04,
            modifiers: 0,
        };
        assert_eq!(
            target.on_controller("peer-1", key, os, &SCREEN, (900, 500)),
            vec![Action::Key(0x04, 0, true)]
        );

        // Pushing that mouse past the shared edge crosses to the other device.
        let push = KvmHookEvent::PointerMove {
            x: 0,
            y: 500,
            dx: -5,
            dy: 0,
        };
        let (swallow, actions) = target.on_local(push, &ctx(&left), Instant::now());
        assert!(swallow);
        assert_eq!(target.remote_peer(), Some("peer-1"));
        assert!(actions.contains(&Action::Key(0x04, 0, false)));
        assert!(matches!(sent(&actions)[0], WireMessage::EdgeEnter { .. }));
    }

    #[test]
    fn without_shared_control_the_local_mouse_takes_the_pointer_back() {
        let left = peer(ScreenEdge::Left);
        let mut target = Kvm::default();
        let enter = WireMessage::EdgeEnter {
            edge: ScreenEdge::Left,
            pos_norm: 0,
            seq: 7,
        };
        target.on_controller("peer-1", enter, ("macos", "windows"), &SCREEN, (0, 0));
        let nudge = KvmHookEvent::PointerMove {
            x: 900,
            y: 500,
            dx: 40,
            dy: 8,
        };
        let alone = Ctx {
            shared_control: false,
            ..ctx(&left)
        };
        let (_, actions) = target.on_local(nudge, &alone, Instant::now());
        assert!(matches!(
            sent(&actions)[0],
            WireMessage::EdgeLeave { seq: 7, .. }
        ));
    }

    #[test]
    fn jumping_keeps_the_position_on_screen_without_effects() {
        const LARGE: [Rect; 1] = [Rect {
            x: 0,
            y: 0,
            w: 2560,
            h: 1440,
        }];
        let right = peer(ScreenEdge::Right);
        let (mut source, mut target) = (Kvm::default(), Kvm::default());
        let os = ("macos", "windows");
        let no_effect =
            |actions: &[Action]| !actions.iter().any(|a| matches!(a, Action::Effect(_)));

        // From the centre of one screen to the centre of the other.
        let actions = source.toggle(None, &ctx(&right));
        assert!(no_effect(&actions));
        let enter = sent(&actions).remove(0);
        let arrived = target.on_controller("me", enter, os, &LARGE, (0, 0));
        assert_eq!(arrived, vec![Action::SetCursor(1280, 720)]);

        // Jumping back brings the pointer to where it ended up over there.
        let release = sent(&source.toggle(None, &ctx(&right))).remove(0);
        let actions = target.on_controller("me", release, os, &LARGE, (640, 360));
        let WireMessage::PointerAt {
            seq,
            x_norm,
            y_norm,
        } = sent(&actions).remove(0)
        else {
            panic!("expected PointerAt");
        };
        let back = source.on_pointer_at("peer-1", seq, (x_norm, y_norm), &ctx(&right));
        assert!(no_effect(&back));
        assert_eq!(back, vec![Action::SetCursor(480, 270)]);
        // A repeated report is ignored.
        assert!(source
            .on_pointer_at("peer-1", seq, (x_norm, y_norm), &ctx(&right))
            .is_empty());
    }

    #[test]
    fn leaving_releases_keys_held_on_the_other_device() {
        let right = peer(ScreenEdge::Right);
        let mut source = Kvm::default();
        source.toggle(None, &ctx(&right));
        let key = |down| KvmHookEvent::Key {
            hid_usage: 0x04,
            modifiers: 0,
            down,
        };
        assert!(source.on_local(key(true), &ctx(&right), Instant::now()).0);
        let actions = source.toggle(None, &ctx(&right));
        assert!(sent(&actions).contains(&WireMessage::ReleaseAll));
        // The release now belongs to this device.
        assert!(!source.on_local(key(false), &ctx(&right), Instant::now()).0);

        let mut target = Kvm::default();
        let os = ("windows", "windows");
        let enter = WireMessage::EdgeEnter {
            edge: ScreenEdge::Left,
            pos_norm: 0,
            seq: 1,
        };
        target.on_controller("me", enter, os, &SCREEN, (0, 0));
        let down = WireMessage::KeyDown {
            hid_usage: 0xE1,
            modifiers: 0,
        };
        target.on_controller("me", down, os, &SCREEN, (9, 9));
        assert_eq!(target.on_link_lost("me"), vec![Action::Key(0xE1, 0, false)]);
    }

    /// What a Windows device ends up pressing for events from a Mac.
    fn arrives(map: Option<KeyMap>, events: &[(u16, u8, bool)]) -> Vec<(u16, bool)> {
        let mut peers = peer(ScreenEdge::Right);
        peers[0].keys = wire_keys(map.as_ref(), "macos", "windows");
        let mut kvm = Kvm::default();
        kvm.toggle(None, &ctx(&peers));
        let mut out = Vec::new();
        for &(hid_usage, modifiers, down) in events {
            let event = KvmHookEvent::Key {
                hid_usage,
                modifiers,
                down,
            };
            let (_, actions) = kvm.on_local(event, &ctx(&peers), Instant::now());
            for msg in sent(&actions) {
                match msg {
                    WireMessage::KeyDown {
                        hid_usage,
                        modifiers,
                    } => out.push((
                        translate_key(hid_usage, modifiers, "macos", "windows").0,
                        true,
                    )),
                    WireMessage::KeyUp {
                        hid_usage,
                        modifiers,
                    } => out.push((
                        translate_key(hid_usage, modifiers, "macos", "windows").0,
                        false,
                    )),
                    _ => {}
                }
            }
        }
        out
    }

    #[test]
    fn a_key_map_chooses_what_each_modifier_sends() {
        let command_v = [
            (0xE3, 8, true),
            (0x19, 8, true),
            (0x19, 8, false),
            (0xE3, 0, false),
        ];
        let pressed = |modifier| {
            vec![
                (modifier, true),
                (0x19, true),
                (0x19, false),
                (modifier, false),
            ]
        };
        assert_eq!(arrives(None, &command_v), pressed(0xE0));
        let windows_key = KeyMap::from([(0xE3, 0xE3)]);
        assert_eq!(arrives(Some(windows_key), &command_v), pressed(0xE3));
    }

    #[test]
    fn a_shared_target_stays_down_until_both_keys_are_up() {
        let map = KeyMap::from([(0xE0, 0xE0), (0xE3, 0xE0)]);
        let events = [
            (0xE0, 1, true),
            (0xE3, 9, true),
            (0xE0, 8, false),
            (0xE3, 0, false),
        ];
        assert_eq!(
            arrives(Some(map), &events),
            vec![(0xE0, true), (0xE0, true), (0xE0, false)]
        );
    }

    #[test]
    fn modifiers_only_flagged_on_a_key_are_pressed_around_it() {
        let flagged = [(0x19, 8, true), (0x19, 8, false)];
        let map = KeyMap::from([(0xE3, 0xE3)]);
        assert_eq!(
            arrives(Some(map), &flagged),
            vec![(0xE3, true), (0x19, true), (0x19, false), (0xE3, false)]
        );
    }

    /// A Mac controlling a Windows device, with what it sends as it arrives.
    fn controlling(options: KeyboardOptions) -> (Kvm, [PeerView; 1]) {
        let mut peers = peer(ScreenEdge::Right);
        peers[0].options = options;
        let mut kvm = Kvm::default();
        kvm.toggle(None, &ctx(&peers));
        (kvm, peers)
    }

    fn there(actions: &[Action]) -> Vec<(u16, bool)> {
        let as_windows = |hid| translate_key(hid, 0, "macos", "windows").0;
        sent(actions)
            .into_iter()
            .filter_map(|msg| match msg {
                WireMessage::KeyDown { hid_usage, .. } => Some((as_windows(hid_usage), true)),
                WireMessage::KeyUp { hid_usage, .. } => Some((as_windows(hid_usage), false)),
                _ => None,
            })
            .collect()
    }

    fn press(
        kvm: &mut Kvm,
        peers: &[PeerView],
        events: &[(u16, u8, bool)],
        now: Instant,
    ) -> Vec<Action> {
        events
            .iter()
            .flat_map(|&(hid_usage, modifiers, down)| {
                let event = KvmHookEvent::Key {
                    hid_usage,
                    modifiers,
                    down,
                };
                kvm.on_local(event, &ctx(peers), now).1
            })
            .collect()
    }

    #[test]
    fn tapping_command_opens_start() {
        let options = KeyboardOptions {
            taps: BTreeMap::from([(0xE3, 0xE3)]),
            ..KeyboardOptions::default()
        };
        let tap = [(0xE3, 8, true), (0xE3, 0, false)];
        let (mut kvm, peers) = controlling(options);
        let now = Instant::now();
        assert_eq!(
            there(&press(&mut kvm, &peers, &tap, now)),
            vec![(0xE0, true), (0xE0, false), (0xE3, true), (0xE3, false)]
        );
        // With another key it is only Ctrl.
        let copy = [tap[0], (0x06, 8, true), (0x06, 8, false), tap[1]];
        assert_eq!(there(&press(&mut kvm, &peers, &copy, now)).len(), 4);
        // Nor does holding it count.
        press(&mut kvm, &peers, &tap[..1], now);
        let later = now + Duration::from_secs(1);
        assert_eq!(there(&press(&mut kvm, &peers, &tap[1..], later)).len(), 1);
    }

    #[test]
    fn shortcuts_can_stay_on_this_device() {
        let (mut kvm, peers) = controlling(KeyboardOptions {
            shortcuts_here: true,
            // Not used while shortcuts stay here.
            shortcuts: vec![Shortcut {
                from: combo(0x06, 8),
                to: combo(0x3D, 4),
            }],
            ..KeyboardOptions::default()
        });
        let now = Instant::now();
        press(&mut kvm, &peers, &[(0xE3, 8, true)], now);
        // Cmd + S, which is not an editing shortcut.
        let actions = press(&mut kvm, &peers, &[(0x16, 8, true)], now);
        assert!(actions.contains(&Action::Replay(combo(0x16, 8))));
        // Only the held modifier changes there, ending up released: the key
        // never arrives.
        let modifiers = there(&actions);
        assert!(modifiers.iter().all(|&(hid, _)| hid == 0xE0));
        assert_eq!(modifiers.last(), Some(&(0xE0, false)));
        let released = press(&mut kvm, &peers, &[(0x16, 8, false), (0xE3, 0, false)], now);
        assert!(sent(&released).is_empty());
        // Typing still goes across, capitals included.
        let typed = press(&mut kvm, &peers, &[(0xE1, 2, true), (0x04, 2, true)], now);
        assert_eq!(there(&typed), vec![(0xE1, true), (0x04, true)]);
    }

    #[test]
    fn editing_shortcuts_go_across_while_the_others_stay() {
        let (mut kvm, peers) = controlling(KeyboardOptions {
            shortcuts_here: true,
            ..KeyboardOptions::default()
        });
        let now = Instant::now();
        press(&mut kvm, &peers, &[(0xE3, 8, true)], now);
        // Command is already held there as Ctrl, so only the key is sent.
        for hid in [0x04, 0x06, 0x19, 0x1B, 0x1D] {
            let down = press(&mut kvm, &peers, &[(hid, 8, true)], now);
            assert_eq!(there(&down), vec![(hid, true), (hid, false)]);
            assert!(sent(&press(&mut kvm, &peers, &[(hid, 8, false)], now)).is_empty());
        }
        let released = press(&mut kvm, &peers, &[(0xE3, 0, false)], now);
        assert_eq!(there(&released), vec![(0xE0, false)]);
    }

    #[test]
    fn redo_and_paste_after_a_shortcut_that_stayed() {
        let (mut kvm, peers) = controlling(KeyboardOptions {
            shortcuts_here: true,
            ..KeyboardOptions::default()
        });
        let now = Instant::now();
        let redo = [(0xE3, 8, true), (0xE1, 10, true)];
        press(&mut kvm, &peers, &redo, now);
        let actions = press(&mut kvm, &peers, &[(0x1D, 10, true)], now);
        assert_eq!(there(&actions), vec![(0x1D, true), (0x1D, false)]);
        press(
            &mut kvm,
            &peers,
            &[(0x1D, 10, false), (0xE1, 8, false)],
            now,
        );
        // Cmd + S stays and releases Command there; Cmd + V still arrives
        // with it, and leaves nothing held.
        press(&mut kvm, &peers, &[(0x16, 8, true), (0x16, 8, false)], now);
        let actions = press(&mut kvm, &peers, &[(0x19, 8, true)], now);
        assert_eq!(
            there(&actions),
            vec![(0xE0, true), (0x19, true), (0x19, false), (0xE0, false)]
        );
        let released = press(&mut kvm, &peers, &[(0x19, 8, false), (0xE3, 0, false)], now);
        assert!(sent(&released).is_empty());
    }

    #[test]
    fn copy_ignores_a_map_that_moves_command() {
        let (mut kvm, mut peers) = controlling(KeyboardOptions {
            shortcuts_here: true,
            ..KeyboardOptions::default()
        });
        // Command pressed here is the Windows key there.
        kvm.toggle(None, &ctx(&peers));
        peers[0].keys = BTreeMap::from([(0xE3, 0xE0)]);
        kvm.toggle(None, &ctx(&peers));
        let now = Instant::now();
        press(&mut kvm, &peers, &[(0xE3, 8, true)], now);
        let actions = press(&mut kvm, &peers, &[(0x06, 8, true)], now);
        // Ctrl goes down before the Windows key comes up, so no menu opens.
        assert_eq!(
            there(&actions),
            vec![
                (0xE0, true),
                (0xE3, false),
                (0x06, true),
                (0x06, false),
                (0xE3, true),
                (0xE0, false),
            ]
        );
    }

    fn combo(hid_usage: u16, modifiers: u8) -> Combo {
        Combo {
            hid_usage,
            modifiers,
        }
    }

    #[test]
    fn a_translated_shortcut_holds_its_modifiers_until_command_is_released() {
        // Cmd + Tab to Alt + Tab.
        let (mut kvm, peers) = controlling(KeyboardOptions {
            shortcuts: vec![Shortcut {
                from: combo(0x2B, 8),
                to: combo(0x2B, 4),
            }],
            ..KeyboardOptions::default()
        });
        let now = Instant::now();
        press(&mut kvm, &peers, &[(0xE3, 8, true)], now);
        let first = press(&mut kvm, &peers, &[(0x2B, 8, true), (0x2B, 8, false)], now);
        assert_eq!(
            there(&first),
            vec![(0xE2, true), (0xE0, false), (0x2B, true), (0x2B, false)]
        );
        let again = press(&mut kvm, &peers, &[(0x2B, 8, true), (0x2B, 8, false)], now);
        assert_eq!(there(&again), vec![(0x2B, true), (0x2B, false)]);
        let done = press(&mut kvm, &peers, &[(0xE3, 0, false)], now);
        assert_eq!(there(&done), vec![(0xE2, false)]);
    }

    #[test]
    fn another_key_goes_back_to_the_modifiers_held() {
        // Cmd + Q to Alt + F4, then Cmd + C.
        let (mut kvm, peers) = controlling(KeyboardOptions {
            shortcuts: vec![Shortcut {
                from: combo(0x14, 8),
                to: combo(0x3D, 4),
            }],
            ..KeyboardOptions::default()
        });
        let now = Instant::now();
        let quit = [(0xE3, 8, true), (0x14, 8, true), (0x14, 8, false)];
        press(&mut kvm, &peers, &quit, now);
        let copy = press(&mut kvm, &peers, &[(0x06, 8, true)], now);
        assert_eq!(
            there(&copy),
            vec![(0xE0, true), (0xE2, false), (0x06, true)]
        );
    }

    #[test]
    fn listed_shortcuts_from_earlier_builds_are_dropped() {
        let old = r#"{"sendAppInput":true,"taps":{"227":227},"shortcuts":[
            {"from":{"hidUsage":30,"modifiers":1},"to":null,"onMac":true},
            {"from":{"hidUsage":43,"modifiers":8},"to":{"hidUsage":43,"modifiers":4}}]}"#;
        let options: KeyboardOptions = serde_json::from_str(old).unwrap();
        assert!(!options.shortcuts_here);
        assert_eq!(options.taps.get(&0xE3), Some(&0xE3));
        assert_eq!(
            options.shortcuts,
            vec![Shortcut {
                from: combo(43, 8),
                to: combo(43, 4)
            }]
        );
    }

    #[test]
    fn app_input_is_sent_only_when_asked() {
        let text = || AppInput::Text("Hi".into());
        let (mut kvm, _) = controlling(KeyboardOptions::default());
        assert!(!kvm.on_app_input(text()).0);
        let (mut kvm, _) = controlling(KeyboardOptions {
            shortcuts_here: true,
            ..KeyboardOptions::default()
        });
        assert!(kvm.on_app_input(text()).0);
        let (_, paste) = kvm.on_app_input(AppInput::Key {
            hid_usage: 0x19,
            modifiers: 8,
            down: true,
        });
        assert!(matches!(paste[0], Action::SendClipboard(_)));
        assert_eq!(
            there(&paste),
            vec![(0xE0, true), (0x19, true), (0x19, false), (0xE0, false)]
        );
    }

    #[test]
    fn command_and_control_swap_between_systems() {
        assert_eq!(translate_key(0xE3, 8, "macos", "windows"), (0xE0, 1));
        assert_eq!(translate_key(0xE0, 1, "windows", "macos"), (0xE3, 8));
        assert_eq!(translate_key(0x06, 8, "macos", "macos"), (0x06, 8));
    }
}
