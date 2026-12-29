use std::ffi::{c_void, OsStr};
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicU8, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use core_foundation::base::TCFType;
use core_foundation::dictionary::CFDictionary;
use core_foundation::number::CFNumber;
use core_foundation::runloop::{kCFRunLoopCommonModes, kCFRunLoopDefaultMode, CFRunLoop};
use core_foundation::string::CFString;
use core_graphics::display::CGDisplay;
use core_graphics::event::{
    CGEvent, CGEventFlags, CGEventTap, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement,
    CGEventType, CGMouseButton, CallbackResult, EventField, ScrollEventUnit,
};
use core_graphics::event_source::{CGEventSource, CGEventSourceStateID};
use core_graphics::geometry::CGPoint;
use core_graphics::window::{
    create_description_from_array, create_window_list, kCGNullWindowID,
    kCGWindowListOptionOnScreenOnly,
};
use foreign_types_shared::ForeignType;
use inputinsync_protocol::{ActiveAppInfo, AppHandoffRequest, HandoffStatus, ScreenRegion};

use crate::{
    games, login_mac, notify_mac, AppInput, AppInputCallback, Game, GameChoiceHandler, GameNotice,
    HandoffOutcome, KvmHookCallback, KvmHookEvent, LoginItemStatus, PermissionGuideContext,
    PermissionsStatus, PlatformDriver, PlatformError, Rect, ScreenShot, TailnetPeer,
};

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXIsProcessTrusted() -> bool;
}

extern "C" {
    fn proc_listallpids(buffer: *mut c_void, size: i32) -> i32;
    fn proc_pidpath(pid: i32, buffer: *mut c_void, size: u32) -> i32;
}

/// The programs running now.
fn process_paths() -> Vec<PathBuf> {
    let mut pids = vec![0i32; 8192];
    let size = std::mem::size_of_val(pids.as_slice()) as i32;
    let count = unsafe { proc_listallpids(pids.as_mut_ptr().cast(), size) };
    pids.truncate(count.max(0) as usize);
    let mut buffer = [0u8; 4096];
    pids.iter()
        .filter_map(|&pid| {
            let len = unsafe { proc_pidpath(pid, buffer.as_mut_ptr().cast(), 4096) };
            (len > 0).then(|| PathBuf::from(OsStr::from_bytes(&buffer[..len as usize])))
        })
        .collect()
}

/// Whether an app's `Info.plist`, text or binary, puts it among the games.
fn categorised_as_game(plist: &[u8]) -> bool {
    const PREFIX: &[u8] = b"public.app-category.";
    plist.windows(PREFIX.len()).enumerate().any(|(at, window)| {
        window == PREFIX
            && plist[at + PREFIX.len()..]
                .iter()
                .take_while(|b| b.is_ascii_lowercase() || **b == b'-')
                .copied()
                .collect::<Vec<u8>>()
                .ends_with(b"games")
    })
}

/// GOG puts a record inside its apps; Blizzard one beside theirs.
fn from_game_store(app: &Path) -> bool {
    let gog = std::fs::read_dir(app.join("Contents/Resources")).is_ok_and(|entries| {
        entries.flatten().any(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            name.starts_with("goggame-") && name.ends_with(".info")
        })
    });
    let blizzard = app.file_stem().is_some_and(|name| name != "Battle.net")
        && app
            .ancestors()
            .skip(1)
            .take(2)
            .any(|dir| dir.join(".build.info").is_file());
    gog || blizzard
}

/// The game that `exe` is the main program of, going by its app's category or
/// the store it came from.
fn app_game(exe: &Path) -> Option<Game> {
    let contents = exe.parent().filter(|p| p.ends_with("MacOS"))?.parent()?;
    let app = contents.parent()?;
    if app.extension()? != "app" || app.starts_with("/System") {
        return None;
    }
    let plist = std::fs::read(contents.join("Info.plist")).ok()?;
    (categorised_as_game(&plist) || from_game_store(app)).then(|| Game {
        id: app.to_string_lossy().to_lowercase(),
        name: app
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
    })
}

fn running_games() -> Vec<Game> {
    let installed = games::installed(|| {
        let support = std::env::var_os("HOME")
            .map(|home| PathBuf::from(home).join("Library/Application Support"));
        games::Sources {
            steam: support.as_ref().map(|s| s.join("Steam")),
            epic: support
                .as_ref()
                .map(|s| s.join("Epic/EpicGamesLauncher/Data/Manifests")),
            xbox: Vec::new(),
            folders: support.map(|s| s.join("itch/apps")).into_iter().collect(),
            records: Vec::new(),
        }
    });
    let mut found: Vec<Game> = Vec::new();
    for exe in process_paths() {
        let game = games::owner(&exe, &installed).or_else(|| app_game(&exe));
        if let Some(game) = game {
            if !found.iter().any(|g| g.id == game.id) {
                found.push(game);
            }
        }
    }
    found
}

static CURSOR_LOCKED: AtomicBool = AtomicBool::new(false);
static HOOK_STARTED: AtomicBool = AtomicBool::new(false);
/// Both taps are removed while this is set.
static HOOKS_PAUSED: AtomicBool = AtomicBool::new(false);
/// Injected mouse buttons currently held, as a bit mask.
static HELD_BUTTONS: AtomicU8 = AtomicU8::new(0);
static LAST_CLICK_MS: AtomicU64 = AtomicU64::new(0);
static CLICK_COUNT: AtomicI64 = AtomicI64::new(1);

/// Where InputInSync last put the pointer, and when.
static PLACED: Mutex<Option<(CGPoint, Instant)>> = Mutex::new(None);
/// macOS applies a posted event a little later, so for this long the position it
/// reports may still be the old one.
const PLACED_FOR: Duration = Duration::from_millis(100);

/// Where the pointer was just put, if that is newer than what macOS may report.
fn recently_placed(placed: Option<(CGPoint, Instant)>, now: Instant) -> Option<CGPoint> {
    placed
        .filter(|(_, at)| now.duration_since(*at) < PLACED_FOR)
        .map(|(point, _)| point)
}

fn note_placed(point: CGPoint) {
    if let Ok(mut placed) = PLACED.lock() {
        *placed = Some((point, Instant::now()));
    }
}

/// Lets macOS say where the pointer is again, as this device's mouse moved it.
fn forget_placed() {
    if let Ok(mut placed) = PLACED.lock() {
        *placed = None;
    }
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFPreferencesCurrentApplication: core_foundation::string::CFStringRef;
    fn CFPreferencesGetAppBooleanValue(
        key: core_foundation::string::CFStringRef,
        application: core_foundation::string::CFStringRef,
        valid: *mut u8,
    ) -> u8;
}

/// Reads the system's "Natural scrolling" switch, which is on unless turned off.
fn read_natural_scrolling() -> bool {
    let key = CFString::from_static_string("com.apple.swipescrolldirection");
    let mut valid = 0u8;
    // SAFETY: the key and `valid` outlive the call.
    let value = unsafe {
        CFPreferencesGetAppBooleanValue(
            key.as_concrete_TypeRef(),
            kCFPreferencesCurrentApplication,
            &mut valid,
        )
    };
    valid == 0 || value != 0
}

/// Marks events injected by InputInSync so that its own event tap ignores them.
const EVENT_MARK: i64 = 0x4949_5359;

// Private window server calls, as used by other software KVMs. Without the
// property they set, macOS ignores cursor hiding from an app that is not in front.
#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn _CGSDefaultConnection() -> i32;
    fn CGSSetConnectionProperty(
        connection: i32,
        target: i32,
        key: *const std::ffi::c_void,
        value: *const std::ffi::c_void,
    ) -> i32;
}

fn allow_cursor_control_in_background() {
    use core_foundation::base::TCFType;
    let key = core_foundation::string::CFString::from_static_string("SetsCursorInBackground");
    let value = core_foundation::boolean::CFBoolean::true_value();
    // SAFETY: both objects outlive the call, which copies what it keeps.
    unsafe {
        let connection = _CGSDefaultConnection();
        CGSSetConnectionProperty(
            connection,
            connection,
            key.as_concrete_TypeRef().cast(),
            value.as_concrete_TypeRef().cast(),
        );
    }
}

/// Browsers that can tell which page they show, by key and process name.
const BROWSERS: [(&str, &str); 7] = [
    ("chrome", "Google Chrome"),
    ("safari", "Safari"),
    ("arc", "Arc"),
    ("brave", "Brave Browser"),
    ("edge", "Microsoft Edge"),
    ("vivaldi", "Vivaldi"),
    ("opera", "Opera"),
];

/// The owners of the normal windows on screen, front first. Needs no permission.
fn window_owners_front_to_back() -> Vec<String> {
    use core_foundation::base::{CFType, TCFType};
    use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
    use core_foundation::number::CFNumber;
    use core_foundation::string::CFString;
    use core_graphics::window;

    let options =
        window::kCGWindowListOptionOnScreenOnly | window::kCGWindowListExcludeDesktopElements;
    let Some(list) = window::copy_window_info(options, window::kCGNullWindowID) else {
        return Vec::new();
    };
    // SAFETY: both are constant strings that CoreGraphics owns.
    let (layer_key, owner_key) = unsafe {
        (
            CFString::wrap_under_get_rule(window::kCGWindowLayer),
            CFString::wrap_under_get_rule(window::kCGWindowOwnerName),
        )
    };
    list.iter()
        .filter_map(|item| {
            // SAFETY: the list holds one dictionary per window.
            let info: CFDictionary<CFString, CFType> =
                unsafe { CFDictionary::wrap_under_get_rule(*item as CFDictionaryRef) };
            let layer = info.find(&layer_key)?.downcast::<CFNumber>()?.to_i32()?;
            if layer != 0 {
                return None;
            }
            Some(info.find(&owner_key)?.downcast::<CFString>()?.to_string())
        })
        .collect()
}

/// Where the pointer waits while it is on another device.
fn parking_spot() -> CGPoint {
    let bounds = CGDisplay::main().bounds();
    CGPoint::new(
        (bounds.origin.x + bounds.size.width / 2.0).floor(),
        (bounds.origin.y + bounds.size.height / 2.0).floor(),
    )
}

fn has_drifted(from: CGPoint, to: CGPoint) -> bool {
    (from.x - to.x).abs() > 1.0 || (from.y - to.y).abs() > 1.0
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
    fn CGPreflightListenEventAccess() -> bool;
    fn CGRequestListenEventAccess() -> bool;
    fn CGRequestPostEventAccess() -> bool;
}

type AudioQueueRef = *mut c_void;
type AudioQueueBufferRef = *mut AudioQueueBuffer;

#[repr(C)]
struct AudioStreamBasicDescription {
    sample_rate: f64,
    format_id: u32,
    format_flags: u32,
    bytes_per_packet: u32,
    frames_per_packet: u32,
    bytes_per_frame: u32,
    channels_per_frame: u32,
    bits_per_channel: u32,
    reserved: u32,
}

#[repr(C)]
struct AudioQueueBuffer {
    audio_data_bytes_capacity: u32,
    audio_data: *mut c_void,
    audio_data_byte_size: u32,
    user_data: *mut c_void,
    packet_description_capacity: u32,
    packet_descriptions: *const c_void,
    packet_description_count: u32,
}

#[link(name = "AudioToolbox", kind = "framework")]
extern "C" {
    fn AudioQueueNewOutput(
        in_format: *const AudioStreamBasicDescription,
        in_callback_proc: extern "C" fn(*mut c_void, AudioQueueRef, AudioQueueBufferRef),
        in_user_data: *mut c_void,
        in_callback_run_loop: *const c_void,
        in_callback_run_loop_mode: *const c_void,
        in_flags: u32,
        out_aq: *mut AudioQueueRef,
    ) -> i32;
    fn AudioQueueAllocateBuffer(
        in_aq: AudioQueueRef,
        in_buffer_byte_size: u32,
        out_buffer: *mut AudioQueueBufferRef,
    ) -> i32;
    fn AudioQueueEnqueueBuffer(
        in_aq: AudioQueueRef,
        in_buffer: AudioQueueBufferRef,
        in_num_packet_descs: u32,
        in_packet_descs: *const c_void,
    ) -> i32;
    fn AudioQueueStart(in_aq: AudioQueueRef, in_start_time: *const c_void) -> i32;
    fn AudioQueueSetParameter(queue: *mut c_void, id: u32, value: f32) -> i32;
    fn AudioQueueStop(in_aq: AudioQueueRef, in_immediate: u8) -> i32;
}

struct MacWarpAudio {
    queue: AudioQueueRef,
    buffer: AudioQueueBufferRef,
    byte_len: u32,
}

// SAFETY: Access to `queue` and `buffer` is serialized by `WARP_AUDIO`.
unsafe impl Send for MacWarpAudio {}

static WARP_AUDIO: Mutex<Option<MacWarpAudio>> = Mutex::new(None);
static WARP_AUDIO_STOPPING: AtomicBool = AtomicBool::new(false);

extern "C" fn warp_audio_callback(
    _user_data: *mut c_void,
    in_aq: AudioQueueRef,
    _in_buffer: AudioQueueBufferRef,
) {
    // Only stop asynchronously after natural completion; immediate stops already reset the queue.
    if !WARP_AUDIO_STOPPING.load(Ordering::SeqCst) {
        unsafe {
            AudioQueueStop(in_aq, 0);
        }
    }
}

fn init_warp_audio() -> Option<MacWarpAudio> {
    let pcm = crate::warp_wind_pcm_i16();
    let byte_len = std::mem::size_of_val(pcm) as u32;
    let format = AudioStreamBasicDescription {
        sample_rate: f64::from(crate::WARP_WIND_SAMPLE_RATE),
        format_id: u32::from_be_bytes(*b"lpcm"),
        format_flags: (1 << 2) | (1 << 3), // signed integer | packed
        bytes_per_packet: 2,
        frames_per_packet: 1,
        bytes_per_frame: 2,
        channels_per_frame: 1,
        bits_per_channel: 16,
        reserved: 0,
    };
    let mut queue: AudioQueueRef = std::ptr::null_mut();
    let status = unsafe {
        AudioQueueNewOutput(
            &format,
            warp_audio_callback,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            &mut queue,
        )
    };
    if status != 0 || queue.is_null() {
        return None;
    }
    let mut buffer: AudioQueueBufferRef = std::ptr::null_mut();
    let alloc = unsafe { AudioQueueAllocateBuffer(queue, byte_len, &mut buffer) };
    if alloc != 0 || buffer.is_null() {
        return None;
    }
    unsafe {
        std::ptr::copy_nonoverlapping(
            pcm.as_ptr() as *const u8,
            (*buffer).audio_data as *mut u8,
            byte_len as usize,
        );
        (*buffer).audio_data_byte_size = byte_len;
    }
    Some(MacWarpAudio {
        queue,
        buffer,
        byte_len,
    })
}

fn play_warp_wind() {
    let Ok(mut slot) = WARP_AUDIO.lock() else {
        return;
    };
    if slot.is_none() {
        *slot = init_warp_audio();
    }
    let Some(audio) = slot.as_ref() else {
        return;
    };
    unsafe {
        WARP_AUDIO_STOPPING.store(true, Ordering::SeqCst);
        let _ = AudioQueueStop(audio.queue, 1);
        WARP_AUDIO_STOPPING.store(false, Ordering::SeqCst);
        // Parameter 1 is the queue's volume.
        let volume = f32::from(crate::WARP_VOLUME.load(Ordering::SeqCst)) / 100.0;
        let _ = AudioQueueSetParameter(audio.queue, 1, volume);
        (*audio.buffer).audio_data_byte_size = audio.byte_len;
        if AudioQueueEnqueueBuffer(audio.queue, audio.buffer, 0, std::ptr::null()) == 0 {
            let _ = AudioQueueStart(audio.queue, std::ptr::null());
        }
    }
}

#[derive(Default)]
pub struct MacOsDriver;

impl MacOsDriver {
    fn bundle_id_for_key(app_key: &str) -> Option<&'static str> {
        match app_key.to_lowercase().as_str() {
            "chrome" => Some("com.google.Chrome"),
            "safari" => Some("com.apple.Safari"),
            "edge" => Some("com.microsoft.edgemac"),
            "firefox" => Some("org.mozilla.firefox"),
            "brave" => Some("com.brave.Browser"),
            "arc" => Some("company.thebrowser.Browser"),
            "vivaldi" => Some("com.vivaldi.Vivaldi"),
            "opera" => Some("com.operasoftware.Opera"),
            _ => None,
        }
    }

    fn find_app_path(bundle_id: &str) -> Option<String> {
        let out = Command::new("mdfind")
            .arg(format!("kMDItemCFBundleIdentifier == '{bundle_id}'"))
            .output()
            .ok()?;
        let stdout = String::from_utf8_lossy(&out.stdout);
        stdout
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .map(ToString::to_string)
    }

    fn event_source() -> Result<CGEventSource, PlatformError> {
        CGEventSource::new(CGEventSourceStateID::HIDSystemState).map_err(|_| {
            PlatformError::PermissionDenied("Accessibility permission required".into())
        })
    }

    fn post(ev: &CGEvent) {
        ev.set_integer_value_field(EventField::EVENT_SOURCE_USER_DATA, EVENT_MARK);
        ev.post(CGEventTapLocation::HID);
    }

    fn displays() -> Vec<Rect> {
        let ids = CGDisplay::active_displays().unwrap_or_else(|_| vec![CGDisplay::main().id]);
        ids.into_iter()
            .map(|id| {
                let b = CGDisplay::new(id).bounds();
                Rect {
                    x: b.origin.x as i32,
                    y: b.origin.y as i32,
                    w: b.size.width as i32,
                    h: b.size.height as i32,
                }
            })
            .collect()
    }

    /// Keeps a point on whichever display is closest to it.
    fn clamp_to_displays(x: f64, y: f64) -> CGPoint {
        let inside = Self::displays()
            .into_iter()
            .map(|r| {
                let cx = x.clamp(f64::from(r.x), f64::from(r.right()));
                let cy = y.clamp(f64::from(r.y), f64::from(r.bottom()));
                (cx, cy)
            })
            .min_by(|a, b| {
                let distance = |p: &(f64, f64)| (p.0 - x).powi(2) + (p.1 - y).powi(2);
                distance(a).total_cmp(&distance(b))
            });
        let (x, y) = inside.unwrap_or((x, y));
        CGPoint::new(x, y)
    }

    /// Posts a pointer move, as a drag while a button is held.
    fn post_move(point: CGPoint) -> Result<(), PlatformError> {
        let held = HELD_BUTTONS.load(Ordering::SeqCst);
        let (kind, button) = if held & 1 != 0 {
            (CGEventType::LeftMouseDragged, CGMouseButton::Left)
        } else if held & 2 != 0 {
            (CGEventType::RightMouseDragged, CGMouseButton::Right)
        } else if held != 0 {
            (CGEventType::OtherMouseDragged, CGMouseButton::Center)
        } else {
            (CGEventType::MouseMoved, CGMouseButton::Left)
        };
        let src = Self::event_source()?;
        let ev = CGEvent::new_mouse_event(src, kind, point, button)
            .map_err(|_| PlatformError::Failed("CGEvent mouse move failed".into()))?;
        Self::post(&ev);
        note_placed(point);
        Ok(())
    }

    /// The HID usage and modifier flag of a modifier key code.
    fn modifier_key(keycode: u16) -> Option<(u16, u8)> {
        match keycode {
            59 => Some((0xE0, 1)),
            56 => Some((0xE1, 2)),
            58 => Some((0xE2, 4)),
            55 => Some((0xE3, 8)),
            62 => Some((0xE4, 1)),
            60 => Some((0xE5, 2)),
            61 => Some((0xE6, 4)),
            54 => Some((0xE7, 8)),
            _ => None,
        }
    }

    /// A warp tells no app that the pointer moved, so it can keep the shape it
    /// had before, such as a resize arrow from a window border. A move event at
    /// the same place makes the app under it choose again.
    fn refresh_pointer_shape() {
        if let Ok(at) = Self::current_cursor_point() {
            let _ = Self::post_move(at);
        }
    }

    /// Dropping an event and detaching the mouse do not always stop the pointer,
    /// so it is put back whenever it strays while away.
    fn keep_parked() {
        if !CURSOR_LOCKED.load(Ordering::SeqCst) {
            return;
        }
        let spot = parking_spot();
        if Self::current_cursor_point().is_ok_and(|at| has_drifted(at, spot)) {
            let _ = CGDisplay::warp_mouse_cursor_position(spot);
            // Also ends the pause in input that macOS applies after a warp.
            let _ = CGDisplay::associate_mouse_and_mouse_cursor_position(false);
        }
    }

    fn current_cursor_point() -> Result<CGPoint, PlatformError> {
        let placed = PLACED.lock().ok().and_then(|p| *p);
        if let Some(point) = recently_placed(placed, Instant::now()) {
            return Ok(point);
        }
        let src = Self::event_source()?;
        let ev = CGEvent::new(src)
            .map_err(|_| PlatformError::Failed("Unable to query cursor location".into()))?;
        Ok(ev.location())
    }

    fn hid_to_macos_keycode(hid: u16) -> Option<u16> {
        match hid {
            0x04 => Some(0),
            0x05 => Some(11),
            0x06 => Some(8),
            0x07 => Some(2),
            0x08 => Some(14),
            0x09 => Some(3),
            0x0A => Some(5),
            0x0B => Some(4),
            0x0C => Some(34),
            0x0D => Some(38),
            0x0E => Some(40),
            0x0F => Some(37),
            0x10 => Some(46),
            0x11 => Some(45),
            0x12 => Some(31),
            0x13 => Some(35),
            0x14 => Some(12),
            0x15 => Some(15),
            0x16 => Some(1),
            0x17 => Some(17),
            0x18 => Some(32),
            0x19 => Some(9),
            0x1A => Some(13),
            0x1B => Some(7),
            0x1C => Some(16),
            0x1D => Some(6),
            0x1E => Some(18),
            0x1F => Some(19),
            0x20 => Some(20),
            0x21 => Some(21),
            0x22 => Some(23),
            0x23 => Some(22),
            0x24 => Some(26),
            0x25 => Some(28),
            0x26 => Some(25),
            0x27 => Some(29),
            0x28 => Some(36),
            0x29 => Some(53),
            0x2A => Some(51),
            0x2B => Some(48),
            0x2C => Some(49),
            0x2D => Some(27),
            0x2E => Some(24),
            0x2F => Some(33),
            0x30 => Some(30),
            0x31 => Some(42),
            0x33 => Some(41),
            0x34 => Some(39),
            0x35 => Some(50),
            0x36 => Some(43),
            0x37 => Some(47),
            0x38 => Some(44),
            0x39 => Some(57),
            0x3A => Some(122),
            0x3B => Some(120),
            0x3C => Some(99),
            0x3D => Some(118),
            0x3E => Some(96),
            0x3F => Some(97),
            0x40 => Some(98),
            0x41 => Some(100),
            0x42 => Some(101),
            0x43 => Some(109),
            0x44 => Some(103),
            0x45 => Some(111),
            0x4A => Some(115),
            0x4B => Some(116),
            0x4C => Some(117),
            0x4D => Some(119),
            0x4E => Some(121),
            0x4F => Some(124),
            0x50 => Some(123),
            0x51 => Some(125),
            0x52 => Some(126),
            0xE0 => Some(59),
            0xE1 => Some(56),
            0xE2 => Some(58),
            0xE3 => Some(55),
            0xE4 => Some(62),
            0xE5 => Some(60),
            0xE6 => Some(61),
            0xE7 => Some(54),
            _ => None,
        }
    }

    fn map_modifiers(mods: u8) -> CGEventFlags {
        let mut flags = CGEventFlags::empty();
        if (mods & 1) != 0 {
            flags |= CGEventFlags::CGEventFlagControl;
        }
        if (mods & 2) != 0 {
            flags |= CGEventFlags::CGEventFlagShift;
        }
        if (mods & 4) != 0 {
            flags |= CGEventFlags::CGEventFlagAlternate;
        }
        if (mods & 8) != 0 {
            flags |= CGEventFlags::CGEventFlagCommand;
        }
        flags
    }

    fn flags_to_modifiers(flags: CGEventFlags) -> u8 {
        let mut mods = 0u8;
        if flags.contains(CGEventFlags::CGEventFlagControl) {
            mods |= 1;
        }
        if flags.contains(CGEventFlags::CGEventFlagShift) {
            mods |= 2;
        }
        if flags.contains(CGEventFlags::CGEventFlagAlternate) {
            mods |= 4;
        }
        if flags.contains(CGEventFlags::CGEventFlagCommand) {
            mods |= 8;
        }
        mods
    }

    fn macos_keycode_to_hid(kc: u16) -> Option<u16> {
        match kc {
            0 => Some(0x04),
            11 => Some(0x05),
            8 => Some(0x06),
            2 => Some(0x07),
            14 => Some(0x08),
            3 => Some(0x09),
            5 => Some(0x0A),
            4 => Some(0x0B),
            34 => Some(0x0C),
            38 => Some(0x0D),
            40 => Some(0x0E),
            37 => Some(0x0F),
            46 => Some(0x10),
            45 => Some(0x11),
            31 => Some(0x12),
            35 => Some(0x13),
            12 => Some(0x14),
            15 => Some(0x15),
            1 => Some(0x16),
            17 => Some(0x17),
            32 => Some(0x18),
            9 => Some(0x19),
            13 => Some(0x1A),
            7 => Some(0x1B),
            16 => Some(0x1C),
            6 => Some(0x1D),
            18 => Some(0x1E),
            19 => Some(0x1F),
            20 => Some(0x20),
            21 => Some(0x21),
            23 => Some(0x22),
            22 => Some(0x23),
            26 => Some(0x24),
            28 => Some(0x25),
            25 => Some(0x26),
            29 => Some(0x27),
            36 => Some(0x28),
            53 => Some(0x29),
            51 => Some(0x2A),
            48 => Some(0x2B),
            49 => Some(0x2C),
            27 => Some(0x2D),
            24 => Some(0x2E),
            33 => Some(0x2F),
            30 => Some(0x30),
            42 => Some(0x31),
            41 => Some(0x33),
            39 => Some(0x34),
            50 => Some(0x35),
            43 => Some(0x36),
            47 => Some(0x37),
            44 => Some(0x38),
            57 => Some(0x39),
            122 => Some(0x3A),
            120 => Some(0x3B),
            99 => Some(0x3C),
            118 => Some(0x3D),
            96 => Some(0x3E),
            97 => Some(0x3F),
            98 => Some(0x40),
            100 => Some(0x41),
            101 => Some(0x42),
            109 => Some(0x43),
            103 => Some(0x44),
            111 => Some(0x45),
            115 => Some(0x4A),
            116 => Some(0x4B),
            117 => Some(0x4C),
            119 => Some(0x4D),
            121 => Some(0x4E),
            124 => Some(0x4F),
            123 => Some(0x50),
            125 => Some(0x51),
            126 => Some(0x52),
            _ => None,
        }
    }
}

/// Reads the apps with a Dock icon from `lsappinfo list`; `front` is the
/// identifier printed by `lsappinfo front`, and `visible` what
/// `lsappinfo visibleProcessList` prints: every app that is not hidden.
fn parse_app_list(list: &str, front: &str, visible: &str) -> Vec<ActiveAppInfo> {
    let mut apps = Vec::new();
    let (mut name, mut bundle, mut is_active) = ("", "", false);
    let mut is_hidden = false;
    for line in list.lines().map(str::trim) {
        if let Some((head, asn)) = line.split_once("\" ASN:") {
            if let Some((_, quoted)) = head.split_once(") \"") {
                name = quoted;
                bundle = "";
                is_active = front.strip_prefix("ASN:") == Some(asn.trim());
                // Never call apps hidden when the list could not be read.
                let id = format!("ASN:{}-", asn.trim().trim_end_matches(':'));
                is_hidden = !visible.is_empty() && !visible.contains(&id);
            }
        } else if let Some(id) = line.strip_prefix("bundleID=\"") {
            bundle = id.trim_end_matches('"');
        } else if line.contains("type=\"Foreground\"") {
            let pid = line
                .strip_prefix("pid = ")
                .and_then(|rest| rest.split_whitespace().next())
                .and_then(|pid| pid.parse().ok());
            if let Some(pid) = pid {
                apps.push(ActiveAppInfo {
                    pid,
                    name: name.to_string(),
                    bundle_or_exe: bundle.to_string(),
                    title: name.to_string(),
                    is_active,
                    is_hidden,
                    icon_png_base64: None,
                });
            }
        }
    }
    apps
}

/// The `.app` folder that the executable at `path` belongs to.
fn app_bundle_path(path: &str) -> Option<&str> {
    path.rfind(".app/Contents/MacOS/")
        .map(|at| &path[..at + ".app".len()])
}

fn app_bundle_of(pid: u32) -> Option<String> {
    let output = Command::new("/bin/ps")
        .args(["-p", &pid.to_string(), "-o", "comm="])
        .output()
        .ok()?;
    app_bundle_path(String::from_utf8_lossy(&output.stdout).trim()).map(str::to_string)
}

impl PlatformDriver for MacOsDriver {
    fn host_os(&self) -> &'static str {
        "macos"
    }

    fn hostname(&self) -> String {
        Command::new("scutil")
            .args(["--get", "ComputerName"])
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Mac".to_string())
    }

    fn natural_scrolling(&self) -> bool {
        // Asked for every input message, so only look again now and then.
        static CACHE: Mutex<Option<(bool, Instant)>> = Mutex::new(None);
        let Ok(mut cache) = CACHE.lock() else {
            return read_natural_scrolling();
        };
        match *cache {
            Some((value, at)) if at.elapsed() < Duration::from_secs(2) => value,
            _ => {
                let value = read_natural_scrolling();
                *cache = Some((value, Instant::now()));
                value
            }
        }
    }

    fn display_resolution(&self) -> String {
        let bounds = CGDisplay::main().bounds();
        format!("{}×{}", bounds.size.width as u32, bounds.size.height as u32)
    }

    fn list_lan_ips(&self) -> Vec<String> {
        crate::lan_ipv4_addresses()
    }

    fn tailscale_address(&self) -> Option<String> {
        for bin in [
            "tailscale",
            "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
            "/opt/homebrew/bin/tailscale",
            "/usr/local/bin/tailscale",
        ] {
            if let Ok(out) = Command::new(bin)
                .args(["status", "--self", "--json"])
                .output()
            {
                if out.status.success() {
                    let text = String::from_utf8_lossy(&out.stdout);
                    for line in text.lines() {
                        if let Some(idx) = line.find("\"DNSName\":") {
                            let val = line[idx + 10..]
                                .trim()
                                .trim_matches(&[',', '"', ' ', '.'][..]);
                            if !val.is_empty() {
                                return Some(val.to_string());
                            }
                        }
                    }
                }
            }
        }
        None
    }

    fn tailscale_peers(&self) -> Vec<TailnetPeer> {
        let mut peers = Vec::new();
        for bin in [
            "tailscale",
            "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
            "/opt/homebrew/bin/tailscale",
            "/usr/local/bin/tailscale",
        ] {
            if let Ok(out) = Command::new(bin).args(["status", "--json"]).output() {
                if out.status.success() {
                    peers = crate::parse_tailscale_peers_json(&out.stdout);
                    break;
                }
            }
        }
        peers
    }

    fn permissions_status(&self) -> PermissionsStatus {
        let accessibility = unsafe { AXIsProcessTrusted() };
        let screen_recording = unsafe { CGPreflightScreenCaptureAccess() };
        PermissionsStatus {
            accessibility,
            screen_recording,
            input_monitoring: unsafe { CGPreflightListenEventAccess() },
        }
    }

    fn open_accessibility_settings(&self) -> Result<(), PlatformError> {
        Command::new("open")
            .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility")
            .status()
            .map_err(|e| PlatformError::Failed(e.to_string()))?;
        Ok(())
    }

    fn request_permissions(&self, kind: &str) -> Result<(), PlatformError> {
        unsafe {
            match kind {
                "screen_recording" => {
                    let _ = CGRequestScreenCaptureAccess();
                }
                "input_monitoring" => {
                    let _ = CGRequestListenEventAccess();
                }
                "accessibility" => {
                    let _ = CGRequestPostEventAccess();
                    let _ = CGRequestListenEventAccess();
                }
                _ => {
                    let _ = CGRequestPostEventAccess();
                    let _ = CGRequestListenEventAccess();
                    let _ = CGRequestScreenCaptureAccess();
                }
            }
        }
        let target = match kind {
            "screen_recording" => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture"
            }
            "input_monitoring" => {
                "x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent"
            }
            _ => "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility",
        };
        Command::new("open")
            .arg(target)
            .status()
            .map_err(|e| PlatformError::Failed(e.to_string()))?;
        Ok(())
    }

    fn permission_guide_context(&self) -> PermissionGuideContext {
        let accessibility = unsafe { AXIsProcessTrusted() };
        let screen_recording = unsafe { CGPreflightScreenCaptureAccess() };
        let input_monitoring = unsafe { CGPreflightListenEventAccess() };
        let mut system_settings_open = false;
        let mut auth_prompt_visible = false;
        let mut settings_x: Option<i32> = None;
        let mut settings_y: Option<i32> = None;

        if let Some(win_ids) = create_window_list(kCGWindowListOptionOnScreenOnly, kCGNullWindowID)
        {
            if let Some(descs) = create_description_from_array(win_ids) {
                let owner_key = CFString::from_static_string("kCGWindowOwnerName");
                let bounds_key = CFString::from_static_string("kCGWindowBounds");
                let x_key = CFString::from_static_string("X");
                let y_key = CFString::from_static_string("Y");

                for desc in descs.iter() {
                    if let Some(owner_cf) = desc.find(&owner_key) {
                        if let Some(owner) = owner_cf.downcast::<CFString>() {
                            let name = owner.to_string();
                            if name == "SecurityAgent" || name == "CoreServicesUIAgent" {
                                auth_prompt_visible = true;
                            }
                            if name == "System Settings" || name == "System Preferences" {
                                system_settings_open = true;
                                if settings_x.is_none() {
                                    if let Some(b_cf) = desc.find(&bounds_key) {
                                        if let Some(bounds_dict) = b_cf.downcast::<CFDictionary>() {
                                            let typed: CFDictionary<
                                                CFString,
                                                core_foundation::base::CFType,
                                            > = unsafe {
                                                CFDictionary::wrap_under_get_rule(
                                                    bounds_dict.as_concrete_TypeRef() as *const _,
                                                )
                                            };
                                            if let Some(xv) = typed
                                                .find(&x_key)
                                                .and_then(|v| v.downcast::<CFNumber>())
                                                .and_then(|n| n.to_i32())
                                            {
                                                settings_x = Some(xv);
                                            }
                                            if let Some(yv) = typed
                                                .find(&y_key)
                                                .and_then(|v| v.downcast::<CFNumber>())
                                                .and_then(|n| n.to_i32())
                                            {
                                                settings_y = Some(yv);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        PermissionGuideContext {
            accessibility,
            screen_recording,
            input_monitoring,
            system_settings_open,
            auth_prompt_visible,
            settings_x,
            settings_y,
        }
    }

    fn set_launch_at_login(&self, enabled: bool) -> Result<(), PlatformError> {
        login_mac::set(enabled)
    }

    fn login_item_status(&self) -> Option<LoginItemStatus> {
        Some(login_mac::status())
    }

    fn prepare_login_item(&self, first_run: bool, wanted: bool) -> Result<(), PlatformError> {
        login_mac::prepare(first_run, wanted)
    }

    fn open_login_items(&self) -> Result<(), PlatformError> {
        login_mac::open_settings()
    }

    fn launched_at_login(&self) -> bool {
        login_mac::launched_at_login()
    }

    fn stay_responsive(&self) {
        login_mac::prevent_app_nap();
    }

    fn get_clipboard_text(&self) -> Option<String> {
        let out = Command::new("pbpaste").output().ok()?;
        if out.status.success() {
            Some(String::from_utf8_lossy(&out.stdout).to_string())
        } else {
            None
        }
    }

    fn set_clipboard_text(&self, text: &str) -> Result<(), PlatformError> {
        let mut child = Command::new("pbcopy")
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|e| PlatformError::Failed(e.to_string()))?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(text.as_bytes())
                .map_err(|e| PlatformError::Failed(e.to_string()))?;
        }
        let _ = child.wait();
        Ok(())
    }

    fn start_kvm_hook(&self, callback: KvmHookCallback) -> Result<(), PlatformError> {
        if !unsafe { AXIsProcessTrusted() } {
            return Err(PlatformError::PermissionDenied(
                "Accessibility permission required for KVM edge hook".into(),
            ));
        }
        // Asks once; macOS ignores repeats after the user has answered.
        if !unsafe { CGPreflightListenEventAccess() } {
            let _ = unsafe { CGRequestListenEventAccess() };
        }
        if HOOK_STARTED.swap(true, Ordering::SeqCst) {
            return Ok(());
        }

        std::thread::spawn(move || {
            let events = vec![
                CGEventType::MouseMoved,
                CGEventType::LeftMouseDragged,
                CGEventType::RightMouseDragged,
                CGEventType::OtherMouseDragged,
                CGEventType::LeftMouseDown,
                CGEventType::LeftMouseUp,
                CGEventType::RightMouseDown,
                CGEventType::RightMouseUp,
                CGEventType::OtherMouseDown,
                CGEventType::OtherMouseUp,
                CGEventType::ScrollWheel,
                CGEventType::KeyDown,
                CGEventType::KeyUp,
                CGEventType::FlagsChanged,
            ];

            // Built anew after a pause, which removes it.
            loop {
                while HOOKS_PAUSED.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(200));
                }
                let tap = CGEventTap::new(
                    CGEventTapLocation::HID,
                    CGEventTapPlacement::HeadInsertEventTap,
                    CGEventTapOptions::Default,
                    events.clone(),
                    {
                        let callback = callback.clone();
                        move |_proxy, etype, ev| {
                            if ev.get_integer_value_field(EventField::EVENT_SOURCE_USER_DATA)
                                == EVENT_MARK
                            {
                                return CallbackResult::Keep;
                            }
                            let mods = Self::flags_to_modifiers(ev.get_flags());
                            let field = |f| ev.get_integer_value_field(f);
                            let button = |button: u8, down: bool| {
                                callback(KvmHookEvent::Button {
                                    button,
                                    modifiers: mods,
                                    down,
                                })
                            };
                            let key = |hid_usage: u16, down: bool| {
                                callback(KvmHookEvent::Key {
                                    hid_usage,
                                    modifiers: mods,
                                    down,
                                })
                            };
                            let other =
                                || field(EventField::MOUSE_EVENT_BUTTON_NUMBER).clamp(2, 16) as u8;
                            let keycode = || field(EventField::KEYBOARD_EVENT_KEYCODE) as u16;
                            let swallow = match etype {
                                CGEventType::LeftMouseDown => button(0, true),
                                CGEventType::LeftMouseUp => button(0, false),
                                CGEventType::RightMouseDown => button(1, true),
                                CGEventType::RightMouseUp => button(1, false),
                                CGEventType::OtherMouseDown => button(other(), true),
                                CGEventType::OtherMouseUp => button(other(), false),
                                CGEventType::ScrollWheel => callback(KvmHookEvent::Wheel {
                                    dx: field(EventField::SCROLL_WHEEL_EVENT_POINT_DELTA_AXIS_2)
                                        as i16,
                                    dy: field(EventField::SCROLL_WHEEL_EVENT_POINT_DELTA_AXIS_1)
                                        as i16,
                                }),
                                CGEventType::KeyDown => Self::macos_keycode_to_hid(keycode())
                                    .is_some_and(|hid| key(hid, true)),
                                CGEventType::KeyUp => Self::macos_keycode_to_hid(keycode())
                                    .is_some_and(|hid| key(hid, false)),
                                CGEventType::FlagsChanged => Self::modifier_key(keycode())
                                    .is_some_and(|(hid, bit)| key(hid, mods & bit != 0)),
                                CGEventType::MouseMoved
                                | CGEventType::LeftMouseDragged
                                | CGEventType::RightMouseDragged
                                | CGEventType::OtherMouseDragged => {
                                    forget_placed();
                                    let location = ev.location();
                                    let swallow = callback(KvmHookEvent::PointerMove {
                                        x: location.x as i32,
                                        y: location.y as i32,
                                        dx: field(EventField::MOUSE_EVENT_DELTA_X) as i32,
                                        dy: field(EventField::MOUSE_EVENT_DELTA_Y) as i32,
                                    });
                                    if swallow {
                                        Self::keep_parked();
                                    }
                                    swallow
                                }
                                _ => false,
                            };

                            if swallow {
                                CallbackResult::Drop
                            } else {
                                CallbackResult::Keep
                            }
                        }
                    },
                );
                let Ok((tap, source)) = tap.and_then(|tap| {
                    let source = tap.mach_port().create_runloop_source(0)?;
                    Ok((tap, source))
                }) else {
                    HOOK_STARTED.store(false, Ordering::SeqCst);
                    return;
                };
                CFRunLoop::get_current().add_source(&source, unsafe { kCFRunLoopCommonModes });
                // macOS switches a tap off if a callback is ever slow, so keep
                // switching it back on.
                while !HOOKS_PAUSED.load(Ordering::SeqCst) {
                    tap.enable();
                    CFRunLoop::run_in_mode(
                        unsafe { kCFRunLoopDefaultMode },
                        Duration::from_millis(250),
                        false,
                    );
                }
                CFRunLoop::get_current().remove_source(&source, unsafe { kCFRunLoopCommonModes });
                drop(tap);
            }
        });
        Ok(())
    }

    fn start_app_input_hook(&self, callback: AppInputCallback) -> Result<(), PlatformError> {
        if !unsafe { AXIsProcessTrusted() } {
            return Err(PlatformError::PermissionDenied(
                "Accessibility permission required to read app input".into(),
            ));
        }
        static STARTED: AtomicBool = AtomicBool::new(false);
        if STARTED.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        std::thread::spawn(move || {
            // Built anew after a pause, which removes it.
            loop {
                while HOOKS_PAUSED.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(200));
                }
                // Apps post their events here, past the hardware tap.
                let tap = CGEventTap::new(
                    CGEventTapLocation::Session,
                    CGEventTapPlacement::HeadInsertEventTap,
                    CGEventTapOptions::Default,
                    vec![CGEventType::KeyDown, CGEventType::KeyUp],
                    {
                        let callback = callback.clone();
                        move |_proxy, etype, ev| {
                            let field = |f| ev.get_integer_value_field(f);
                            let source = field(EventField::EVENT_SOURCE_UNIX_PROCESS_ID);
                            // Only while the pointer is away. Hardware has no source
                            // process; our own events are marked.
                            if !CURSOR_LOCKED.load(Ordering::SeqCst)
                                || source == 0
                                || field(EventField::EVENT_SOURCE_USER_DATA) == EVENT_MARK
                            {
                                return CallbackResult::Keep;
                            }
                            let keycode = field(EventField::KEYBOARD_EVENT_KEYCODE) as u16;
                            let down = matches!(etype, CGEventType::KeyDown);
                            let modifiers = Self::flags_to_modifiers(ev.get_flags());
                            let hid_usage = Self::macos_keycode_to_hid(keycode);
                            // With Ctrl or Cmd it is a shortcut, not text.
                            let text = (modifiers & (1 | 8) == 0)
                                .then(|| typed_text(ev, keycode, modifiers))
                                .flatten();
                            let input = match (text, hid_usage) {
                                (Some(text), _) if down => AppInput::Text(text),
                                (Some(_), hid) => AppInput::Key {
                                    hid_usage: hid.unwrap_or(0),
                                    modifiers,
                                    down,
                                },
                                (None, Some(hid_usage)) => AppInput::Key {
                                    hid_usage,
                                    modifiers,
                                    down,
                                },
                                (None, None) => return CallbackResult::Keep,
                            };
                            if callback(input) {
                                CallbackResult::Drop
                            } else {
                                CallbackResult::Keep
                            }
                        }
                    },
                );
                let Ok((tap, source)) = tap.and_then(|tap| {
                    let source = tap.mach_port().create_runloop_source(0)?;
                    Ok((tap, source))
                }) else {
                    STARTED.store(false, Ordering::SeqCst);
                    return;
                };
                CFRunLoop::get_current().add_source(&source, unsafe { kCFRunLoopCommonModes });
                // macOS switches a tap off if a callback is ever slow, so keep
                // switching it back on.
                while !HOOKS_PAUSED.load(Ordering::SeqCst) {
                    tap.enable();
                    CFRunLoop::run_in_mode(
                        unsafe { kCFRunLoopDefaultMode },
                        Duration::from_millis(250),
                        false,
                    );
                }
                CFRunLoop::get_current().remove_source(&source, unsafe { kCFRunLoopCommonModes });
                drop(tap);
            }
        });
        Ok(())
    }

    fn set_input_hooks_paused(&self, paused: bool) {
        HOOKS_PAUSED.store(paused, Ordering::SeqCst);
    }

    fn running_games(&self) -> Vec<Game> {
        running_games()
    }

    fn set_game_choice_handler(&self, handler: GameChoiceHandler) {
        notify_mac::set_handler(handler);
    }

    fn show_game_notice(&self, notice: &GameNotice) {
        notify_mac::show(notice);
    }

    fn screens(&self) -> Vec<Rect> {
        Self::displays()
    }

    fn cursor_position(&self) -> (i32, i32) {
        Self::current_cursor_point()
            .map(|p| (p.x as i32, p.y as i32))
            .unwrap_or((0, 0))
    }

    fn set_cursor_locked(&self, locked: bool) -> Result<(), PlatformError> {
        let was_locked = CURSOR_LOCKED.swap(locked, Ordering::SeqCst);
        if was_locked == locked {
            return Ok(());
        }
        let main = CGDisplay::main();
        if locked {
            allow_cursor_control_in_background();
            let _ = CGDisplay::warp_mouse_cursor_position(parking_spot());
            let _ = CGDisplay::associate_mouse_and_mouse_cursor_position(false);
            let _ = main.hide_cursor();
        } else {
            let _ = CGDisplay::associate_mouse_and_mouse_cursor_position(true);
            let _ = main.show_cursor();
            Self::refresh_pointer_shape();
        }
        Ok(())
    }

    fn set_cursor_position(&self, x: i32, y: i32) -> Result<(), PlatformError> {
        let point = CGPoint::new(f64::from(x), f64::from(y));
        CGDisplay::warp_mouse_cursor_position(point)
            .map_err(|_| PlatformError::Failed("Cursor warp failed".into()))?;
        note_placed(point);
        // Ends the short input pause that macOS applies after a warp.
        if !CURSOR_LOCKED.load(Ordering::SeqCst) {
            let _ = CGDisplay::associate_mouse_and_mouse_cursor_position(true);
            Self::refresh_pointer_shape();
        }
        Ok(())
    }

    fn list_active_apps(&self) -> Result<Vec<ActiveAppInfo>, PlatformError> {
        // `lsappinfo` answers in milliseconds and needs no Automation permission;
        // asking System Events takes seconds with many apps open.
        let run = |arg: &str| {
            Command::new("/usr/bin/lsappinfo")
                .arg(arg)
                .output()
                .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
                .map_err(|e| PlatformError::Failed(e.to_string()))
        };
        let front = run("front")?;
        let visible = run("visibleProcessList")?;
        Ok(parse_app_list(&run("list")?, front.trim(), visible.trim()))
    }

    fn activate_app(&self, pid: u32) -> Result<(), PlatformError> {
        // LaunchServices brings an app forward reliably: it also unhides it and
        // asks an app with no window to open one.
        let opened = app_bundle_of(pid).is_some_and(|bundle| {
            Command::new("/usr/bin/open")
                .arg(bundle)
                .status()
                .is_ok_and(|s| s.success())
        });
        // Restores a window if every one is minimised.
        let script = format!(
            r#"tell application "System Events" to tell (first application process whose unix id is {pid})
                set frontmost to true
                set allMinimised to (count of windows) > 0
                repeat with w in windows
                    try
                        if value of attribute "AXMinimized" of w is false then set allMinimised to false
                    end try
                end repeat
                if allMinimised then set value of attribute "AXMinimized" of window 1 to false
            end tell"#
        );
        let raised = Command::new("osascript")
            .arg("-e")
            .arg(&script)
            .status()
            .is_ok_and(|s| s.success());
        if opened || raised {
            Ok(())
        } else {
            Err(PlatformError::Failed(format!(
                "failed to activate pid {pid}"
            )))
        }
    }

    fn app_action(&self, pid: u32, action: u8) -> Result<(), PlatformError> {
        let script = match action {
            0 | 1 => format!(
                "tell application \"System Events\" to set visible of (first application process whose unix id is {pid}) to false"
            ),
            2 => format!("do shell script \"kill -TERM {pid}\""),
            _ => return Ok(()),
        };
        let _ = Command::new("osascript").arg("-e").arg(&script).status();
        Ok(())
    }

    fn inject_mouse_rel(&self, dx: i16, dy: i16) -> Result<(), PlatformError> {
        let cur = Self::current_cursor_point()?;
        // One unit of movement is one point, so Retina needs no correction here.
        // The pointer speed setting is applied by the core before this.
        Self::post_move(Self::clamp_to_displays(
            cur.x + f64::from(dx),
            cur.y + f64::from(dy),
        ))
    }

    fn inject_mouse_abs(&self, x_norm: u16, y_norm: u16) -> Result<(), PlatformError> {
        let bounds = CGDisplay::main().bounds();
        let x = bounds.origin.x + (f64::from(x_norm) / 65535.0) * bounds.size.width;
        let y = bounds.origin.y + (f64::from(y_norm) / 65535.0) * bounds.size.height;
        Self::post_move(Self::clamp_to_displays(x, y))
    }

    fn inject_mouse_button(&self, button: u8, down: bool) -> Result<(), PlatformError> {
        let cur = Self::current_cursor_point()?;
        let src = Self::event_source()?;
        let (ev_type, btn) = match (button, down) {
            (0, true) => (CGEventType::LeftMouseDown, CGMouseButton::Left),
            (0, false) => (CGEventType::LeftMouseUp, CGMouseButton::Left),
            (1, true) => (CGEventType::RightMouseDown, CGMouseButton::Right),
            (1, false) => (CGEventType::RightMouseUp, CGMouseButton::Right),
            (_, true) => (CGEventType::OtherMouseDown, CGMouseButton::Center),
            (_, false) => (CGEventType::OtherMouseUp, CGMouseButton::Center),
        };
        let bit = 1u8 << button.min(7);
        if down {
            HELD_BUTTONS.fetch_or(bit, Ordering::SeqCst);
            // Without a click count macOS never sees a double click.
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64;
            if now.saturating_sub(LAST_CLICK_MS.swap(now, Ordering::SeqCst)) <= 500 {
                CLICK_COUNT.fetch_add(1, Ordering::SeqCst);
            } else {
                CLICK_COUNT.store(1, Ordering::SeqCst);
            }
        } else {
            HELD_BUTTONS.fetch_and(!bit, Ordering::SeqCst);
        }
        let ev = CGEvent::new_mouse_event(src, ev_type, cur, btn)
            .map_err(|_| PlatformError::Failed("CGEvent mouse button failed".into()))?;
        ev.set_integer_value_field(
            EventField::MOUSE_EVENT_CLICK_STATE,
            CLICK_COUNT.load(Ordering::SeqCst),
        );
        if button > 1 {
            ev.set_integer_value_field(EventField::MOUSE_EVENT_BUTTON_NUMBER, i64::from(button));
        }
        Self::post(&ev);
        Ok(())
    }

    fn inject_wheel(&self, dx: i16, dy: i16) -> Result<(), PlatformError> {
        let src = Self::event_source()?;
        let ev = CGEvent::new_scroll_event(
            src,
            ScrollEventUnit::PIXEL,
            2,
            i32::from(dy),
            i32::from(dx),
            0,
        )
        .map_err(|_| PlatformError::Failed("CGEvent scroll failed".into()))?;
        Self::post(&ev);
        Ok(())
    }

    fn inject_key(&self, hid_usage: u16, modifiers: u8, down: bool) -> Result<(), PlatformError> {
        let Some(keycode) = Self::hid_to_macos_keycode(hid_usage) else {
            return Ok(());
        };
        let src = Self::event_source()?;
        let ev = CGEvent::new_keyboard_event(src, keycode, down)
            .map_err(|_| PlatformError::Failed("CGEvent keyboard failed".into()))?;
        ev.set_flags(Self::map_modifiers(modifiers));
        Self::post(&ev);
        Ok(())
    }

    fn inject_text(&self, text: &str) -> Result<(), PlatformError> {
        let src = Self::event_source()?;
        let down = CGEvent::new_keyboard_event(src.clone(), 0, true)
            .map_err(|_| PlatformError::Failed("CGEvent text down failed".into()))?;
        down.set_string(text);
        Self::post(&down);

        let up = CGEvent::new_keyboard_event(src, 0, false)
            .map_err(|_| PlatformError::Failed("CGEvent text up failed".into()))?;
        Self::post(&up);
        Ok(())
    }

    fn capture_screen(
        &self,
        max_width: u16,
        region: ScreenRegion,
        after: u64,
    ) -> Result<Option<ScreenShot>, PlatformError> {
        crate::screen_mac::capture(max_width, region, after)
    }

    fn main_screen_size(&self) -> (i32, i32) {
        let bounds = CGDisplay::main().bounds();
        (bounds.size.width as i32, bounds.size.height as i32)
    }

    fn extract_active_browser_handoff(&self) -> Option<AppHandoffRequest> {
        // The browser whose window is closest to the front. Only that one is
        // asked, so that a private window never gives way to another browser.
        let shown = window_owners_front_to_back()
            .into_iter()
            .find_map(|owner| BROWSERS.iter().find(|(_, name)| *name == owner));
        let candidates: Vec<_> = match shown {
            Some(browser) => vec![browser],
            None => BROWSERS.iter().collect(),
        };
        for (key, name) in candidates {
            let running = Command::new("pgrep").args(["-x", name]).status().ok()?;
            if !running.success() {
                continue;
            }
            // Safari has no `mode`, and cannot say that a window is private.
            let tab = if *key == "safari" {
                "current tab"
            } else {
                "active tab"
            };
            let private = if *key == "safari" {
                String::new()
            } else {
                "try\nif mode of front window is \"incognito\" then return \"\"\nend try\n".into()
            };
            let script = format!(
                "tell application \"{name}\"\n{private}return URL of {tab} of front window\nend tell"
            );
            if let Ok(out) = Command::new("osascript").args(["-e", &script]).output() {
                let url = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if out.status.success() && crate::is_web_url(&url) {
                    return Some(AppHandoffRequest {
                        app_key: (*key).into(),
                        app_name: (*name).into(),
                        url,
                        open_new_window: true,
                        id: 0,
                    });
                }
            }
        }
        None
    }

    fn handoff_open_url(&self, req: &AppHandoffRequest) -> HandoffOutcome {
        if req.url.is_empty() {
            return HandoffOutcome {
                status: HandoffStatus::UrlUnavailable,
                message: "No active URL was available to hand off.".into(),
            };
        }

        let Some(bundle_id) = Self::bundle_id_for_key(&req.app_key) else {
            return HandoffOutcome {
                status: HandoffStatus::AppNotFound,
                message: format!("{} was not found on this device", req.app_name),
            };
        };

        let Some(app_path) = Self::find_app_path(bundle_id) else {
            return HandoffOutcome {
                status: HandoffStatus::AppNotFound,
                message: format!("{} was not found on this device", req.app_name),
            };
        };

        let res = if bundle_id == "com.apple.Safari" {
            Command::new("open")
                .args(["-a", &app_path, &req.url])
                .status()
        } else {
            let mut cmd = Command::new("open");
            cmd.args(["-na", &app_path, "--args"]);
            if req.open_new_window {
                cmd.arg(if req.app_key == "firefox" {
                    "-new-window"
                } else {
                    "--new-window"
                });
            }
            cmd.arg(&req.url).status()
        };

        match res {
            Ok(s) if s.success() => HandoffOutcome {
                status: HandoffStatus::Opened,
                message: format!("Opened {} in {}", req.url, req.app_name),
            },
            Ok(_) | Err(_) => HandoffOutcome {
                status: HandoffStatus::Error,
                message: format!("Failed to launch {}", req.app_name),
            },
        }
    }

    fn open_in_default_browser(&self, url: &str) -> Result<(), PlatformError> {
        if !crate::is_web_url(url) {
            return Err(PlatformError::Failed(
                "Only http and https links can be opened".into(),
            ));
        }
        let status = Command::new("open")
            .arg(url)
            .status()
            .map_err(|e| PlatformError::Failed(e.to_string()))?;
        if status.success() {
            Ok(())
        } else {
            Err(PlatformError::Failed("open failed".into()))
        }
    }

    fn play_warp_sound(&self, volume: u8) {
        crate::WARP_VOLUME.store(volume.min(100), std::sync::atomic::Ordering::SeqCst);
        crate::trigger_warp_sound_async(play_warp_wind);
    }
}

/// The characters a key event types. An event keeps either a string set by its
/// app, or only the plain character of its key, whatever its modifiers; in the
/// second case the keyboard layout says what it types.
fn typed_text(ev: &CGEvent, keycode: u16, modifiers: u8) -> Option<String> {
    let mut units = [0u16; 256];
    let mut length = 0;
    unsafe {
        CGEventKeyboardGetUnicodeString(
            ev.as_ptr().cast(),
            units.len(),
            &mut length,
            units.as_mut_ptr(),
        )
    };
    let carried = String::from_utf16_lossy(&units[..length.min(units.len())]);
    let text = match layout_text(keycode, 0) {
        Some(plain) if plain == carried => layout_text(keycode, modifiers)?,
        _ => carried,
    };
    // Return, Tab, Delete and the arrows are keys, not text.
    let printable = |c: char| !c.is_control() && !('\u{F700}'..='\u{F8FF}').contains(&c);
    (!text.is_empty() && text.chars().all(printable)).then_some(text)
}

struct Translation {
    keycode: u16,
    modifiers: u8,
    text: Option<String>,
}

/// What the current keyboard layout types. The input source services may only
/// be used on the main thread, so this waits for it: never call it from there.
fn layout_text(keycode: u16, modifiers: u8) -> Option<String> {
    let mut request = Translation {
        keycode,
        modifiers,
        text: None,
    };
    unsafe {
        dispatch_sync_f(
            std::ptr::addr_of!(_dispatch_main_q).cast(),
            std::ptr::addr_of_mut!(request).cast(),
            translate_on_main,
        )
    };
    request.text
}

unsafe extern "C" fn translate_on_main(context: *mut c_void) {
    let request = &mut *context.cast::<Translation>();
    let source = TISCopyCurrentKeyboardLayoutInputSource();
    if source.is_null() {
        return;
    }
    let data = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData);
    if !data.is_null() {
        // Carbon's Shift and Option bits.
        let mut state = 0;
        if request.modifiers & 2 != 0 {
            state |= 0x02;
        }
        if request.modifiers & 4 != 0 {
            state |= 0x08;
        }
        let mut dead = 0;
        let mut units = [0u16; 4];
        let mut length = 0;
        let status = UCKeyTranslate(
            CFDataGetBytePtr(data).cast(),
            request.keycode,
            0, // key down
            state,
            u32::from(LMGetKbdType()),
            1, // no dead keys
            &mut dead,
            units.len(),
            &mut length,
            units.as_mut_ptr(),
        );
        if status == 0 {
            request.text = Some(String::from_utf16_lossy(&units[..length.min(units.len())]));
        }
    }
    CFRelease(source);
}

#[link(name = "Carbon", kind = "framework")]
extern "C" {
    static kTISPropertyUnicodeKeyLayoutData: *const c_void;
    fn TISCopyCurrentKeyboardLayoutInputSource() -> *const c_void;
    fn TISGetInputSourceProperty(source: *const c_void, key: *const c_void) -> *const c_void;
    fn LMGetKbdType() -> u8;
    fn UCKeyTranslate(
        layout: *const c_void,
        keycode: u16,
        action: u16,
        modifiers: u32,
        keyboard: u32,
        options: u32,
        dead_keys: *mut u32,
        max: usize,
        length: *mut usize,
        units: *mut u16,
    ) -> i32;
}

extern "C" {
    static _dispatch_main_q: c_void;
    fn dispatch_sync_f(
        queue: *const c_void,
        context: *mut c_void,
        work: unsafe extern "C" fn(*mut c_void),
    );
    fn CGEventKeyboardGetUnicodeString(
        event: *const c_void,
        max: usize,
        length: *mut usize,
        units: *mut u16,
    );
    fn CFDataGetBytePtr(data: *const c_void) -> *const u8;
    fn CFRelease(value: *const c_void);
}

#[cfg(test)]
mod app_tests {
    #[test]
    fn a_just_placed_pointer_is_trusted_only_briefly() {
        let now = std::time::Instant::now();
        let placed = Some((super::CGPoint::new(5.0, 6.0), now));
        assert!(super::recently_placed(placed, now).is_some());
        assert!(super::recently_placed(placed, now + super::PLACED_FOR).is_none());
        assert!(super::recently_placed(None, now).is_none());
    }

    use super::*;

    #[test]
    fn a_pointer_is_reparked_only_once_it_has_strayed() {
        let spot = CGPoint::new(735.0, 478.0);
        assert!(!has_drifted(CGPoint::new(735.5, 478.9), spot));
        assert!(has_drifted(CGPoint::new(738.0, 478.0), spot));
        assert!(has_drifted(CGPoint::new(735.0, 470.0), spot));
    }

    #[test]
    fn lists_only_apps_with_a_dock_icon_and_marks_the_front_one() {
        let list = r#"
31) "Finder" ASN:0x0-0x31031:
    bundleID="com.apple.finder"
    pid = 862 token=[uid:501] type="Foreground" flavor=3
32) "Siri" ASN:0x0-0x33033:
    bundleID="com.apple.Siri"
    pid = 900 token=[uid:501] type="UIElement" flavor=3
33) "Google Chrome" ASN:0x0-0xa80a8:
    bundleID="com.google.Chrome"
    parentASN="Dock" ASN:0x0-0x2f02f:
    pid = 5198 token=[uid:501] type="Foreground" flavor=3
"#;
        // Finder is hidden here, so it is missing from the visible list.
        let apps = parse_app_list(
            list,
            "ASN:0x0-0xa80a8:",
            r#"ASN:0x0-0xa80a8-"Google_Chrome":"#,
        );
        assert!(apps[0].is_hidden && !apps[1].is_hidden);
        let found: Vec<_> = apps
            .iter()
            .map(|a| (a.pid, a.name.as_str(), a.is_active))
            .collect();
        assert_eq!(
            found,
            [(862, "Finder", false), (5198, "Google Chrome", true)]
        );
        assert_eq!(apps[1].bundle_or_exe, "com.google.Chrome");
    }

    #[test]
    fn finds_the_app_bundle_of_an_executable() {
        assert_eq!(
            app_bundle_path("/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"),
            Some("/Applications/Google Chrome.app")
        );
        assert_eq!(app_bundle_path("/usr/bin/ssh"), None);
    }
}
