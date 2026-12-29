use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::Instant;

use inputinsync_protocol::{ActiveAppInfo, AppHandoffRequest, HandoffStatus, ScreenRegion};
use windows_sys::Win32::Foundation::{
    CloseHandle, BOOL, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HWND, LPARAM, LRESULT, POINT, RECT,
    WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, EnumDisplayMonitors, GetDC,
    GetDIBits, ReleaseDC, SelectObject, SetBrushOrgEx, SetStretchBltMode, StretchBlt, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, CAPTUREBLT, DIB_RGB_COLORS, HALFTONE, HDC, HMONITOR, SRCCOPY,
};
use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::System::Ole::CF_UNICODETEXT;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegDeleteKeyValueW, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, RegSetKeyValueW,
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, REG_SZ, RRF_RT_REG_SZ,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentThread, GetCurrentThreadId, OpenProcess, ProcessPowerThrottling,
    QueryFullProcessImageNameW, SetProcessInformation, SetThreadPriority, CREATE_NO_WINDOW,
    PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
    PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION, PROCESS_POWER_THROTTLING_STATE,
    PROCESS_QUERY_LIMITED_INFORMATION, THREAD_PRIORITY_HIGHEST,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE,
    KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC,
    MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN,
    MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEEVENTF_XDOWN,
    MOUSEEVENTF_XUP, MOUSEINPUT, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, CallNextHookEx, EnumWindows, GetCursorPos, GetForegroundWindow,
    GetMessageW, GetSystemMetrics, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
    IsIconic, IsWindowVisible, PostThreadMessageW, SetForegroundWindow, SetTimer,
    SetWindowsHookExW, ShowWindow, UnhookWindowsHookEx, ASFW_ANY, HHOOK, KBDLLHOOKSTRUCT, MSG,
    MSLLHOOKSTRUCT, SM_CXSCREEN, SM_CXVIRTUALSCREEN, SM_CYSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_MINIMIZE, SW_RESTORE, SW_SHOWNORMAL, WH_KEYBOARD_LL,
    WH_MOUSE_LL, WM_APP, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN,
    WM_MBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_RBUTTONUP,
    WM_SYSKEYDOWN, WM_SYSKEYUP, WM_TIMER, WM_XBUTTONDOWN, WM_XBUTTONUP,
};

use crate::hook_watch::HookWatch;
use crate::{
    encode_jpeg, games, notify_win, Game, GameChoiceHandler, GameNotice, HandoffOutcome,
    KvmHookCallback, KvmHookEvent, PermissionGuideContext, PermissionsStatus, PlatformDriver,
    PlatformError, Rect, ScreenShot, TailnetPeer,
};

static WIN_HOOK_CB: OnceLock<KvmHookCallback> = OnceLock::new();
static WIN_HOOK_STARTED: AtomicBool = AtomicBool::new(false);
static WIN_CURSOR_LOCKED: AtomicBool = AtomicBool::new(false);
/// Both hooks are removed while this is set.
static WIN_HOOKS_PAUSED: AtomicBool = AtomicBool::new(false);
/// Mouse events the hook has been handed, to notice when Windows drops it.
static WIN_MOUSE_EVENTS: AtomicU64 = AtomicU64::new(0);
/// Set while Windows refuses injected input, so it is logged once.
static WIN_INPUT_BLOCKED: AtomicBool = AtomicBool::new(false);
/// The thread that owns the hooks, or zero.
static WIN_HOOK_THREAD: AtomicU32 = AtomicU32::new(0);

/// Marks input injected by InputInSync so that its own hooks ignore it.
const INPUT_MARK: usize = 0x4949_5359;
/// Wire scroll units per wheel notch (`WHEEL_DELTA` is 120).
const WHEEL_SCALE: i32 = 12;

const TAILSCALE_BINS: [&str; 2] = ["tailscale", r"C:\Program Files\Tailscale\tailscale.exe"];

/// Console programs started by this GUI app open a terminal window unless
/// `CREATE_NO_WINDOW` is set. Every console child process must use this.
fn hidden_command(program: &str) -> Command {
    let mut command = Command::new(program);
    command.creation_flags(CREATE_NO_WINDOW);
    command
}

fn wide_null(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn steam_path() -> Option<PathBuf> {
    let key = wide_null(r"Software\Valve\Steam");
    let value = wide_null("SteamPath");
    let mut data = [0u16; 1024];
    let mut size = std::mem::size_of_val(&data) as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            data.as_mut_ptr().cast(),
            &mut size,
        )
    };
    let len = data.iter().position(|&c| c == 0)?;
    (status == ERROR_SUCCESS).then(|| PathBuf::from(String::from_utf16_lossy(&data[..len])))
}

/// A registry text value, or empty.
fn registry_text(root: HKEY, key: &str, value: &str) -> String {
    let key = wide_null(key);
    let value = wide_null(value);
    let mut data = [0u16; 1024];
    let mut size = std::mem::size_of_val(&data) as u32;
    let status = unsafe {
        RegGetValueW(
            root,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            data.as_mut_ptr().cast(),
            &mut size,
        )
    };
    let len = data.iter().position(|&c| c == 0).unwrap_or(0);
    if status == ERROR_SUCCESS {
        String::from_utf16_lossy(&data[..len])
    } else {
        String::new()
    }
}

fn registry_subkeys(root: HKEY, key: &str) -> Vec<String> {
    let mut names = Vec::new();
    unsafe {
        let mut handle: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(root, wide_null(key).as_ptr(), 0, KEY_READ, &mut handle) != ERROR_SUCCESS {
            return names;
        }
        let mut name = [0u16; 256];
        for index in 0.. {
            let mut len = name.len() as u32;
            let status = RegEnumKeyExW(
                handle,
                index,
                name.as_mut_ptr(),
                &mut len,
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            if status != ERROR_SUCCESS {
                break;
            }
            names.push(String::from_utf16_lossy(&name[..len as usize]));
        }
        RegCloseKey(handle);
    }
    names
}

fn folder_name(path: &str) -> &str {
    let path = path.trim_end_matches(['\\', '/']);
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// Games that the registry knows: GOG, Ubisoft and Rockstar's own keys, and the
/// installed programs of game publishers (EA, Battle.net, Riot and others).
fn registry_games() -> Vec<games::Installed> {
    let mut found = Vec::new();
    let machine = HKEY_LOCAL_MACHINE;
    for software in [r"SOFTWARE\WOW6432Node", "SOFTWARE"] {
        for (parent, name, location) in [
            (r"GOG.com\Games", "gameName", "path"),
            (r"Ubisoft\Launcher\Installs", "", "InstallDir"),
            ("Rockstar Games", "", "InstallFolder"),
        ] {
            let parent = format!(r"{software}\{parent}");
            for id in registry_subkeys(machine, &parent) {
                let key = format!(r"{parent}\{id}");
                let dir = registry_text(machine, &key, location);
                let mut title = match name {
                    "" => folder_name(&dir).to_string(),
                    value => registry_text(machine, &key, value),
                };
                // Rockstar names its keys after the game.
                if parent.ends_with("Rockstar Games") {
                    title = id;
                }
                found.extend(games::recorded(&title, &dir));
            }
        }
    }
    let uninstall = r"Microsoft\Windows\CurrentVersion\Uninstall";
    for (root, software) in [
        (machine, "SOFTWARE"),
        (machine, r"SOFTWARE\WOW6432Node"),
        (HKEY_CURRENT_USER, "SOFTWARE"),
    ] {
        let parent = format!(r"{software}\{uninstall}");
        for id in registry_subkeys(root, &parent) {
            let key = format!(r"{parent}\{id}");
            found.extend(games::uninstall_entry(
                &registry_text(root, &key, "DisplayName"),
                &registry_text(root, &key, "Publisher"),
                &registry_text(root, &key, "InstallLocation"),
            ));
        }
    }
    found
}

unsafe extern "system" fn window_owner_cb(hwnd: HWND, list: LPARAM) -> BOOL {
    if IsWindowVisible(hwnd) != 0 {
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        let pids = &mut *(list as *mut Vec<u32>);
        if !pids.contains(&pid) {
            pids.push(pid);
        }
    }
    1
}

fn process_path(pid: u32) -> Option<PathBuf> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let mut name = [0u16; 1024];
        let mut len = name.len() as u32;
        let ok = QueryFullProcessImageNameW(process, 0, name.as_mut_ptr(), &mut len);
        CloseHandle(process);
        (ok != 0).then(|| PathBuf::from(String::from_utf16_lossy(&name[..len as usize])))
    }
}

/// Where EA, Amazon Games and itch.io install by default.
fn game_folders() -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> = ('C'..='Z')
        .flat_map(|drive| {
            [
                r"EA Games",
                r"Program Files\EA Games",
                r"Amazon Games\Library",
            ]
            .map(|folder| PathBuf::from(format!(r"{drive}:\{folder}")))
        })
        .collect();
    folders.extend(std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join(r"itch\apps")));
    folders
}

/// Installed games that own a window.
fn running_games() -> Vec<Game> {
    let installed = games::installed(|| {
        let data = std::env::var_os("ProgramData").map(PathBuf::from);
        games::Sources {
            steam: steam_path(),
            epic: data.map(|d| d.join(r"Epic\EpicGamesLauncher\Data\Manifests")),
            xbox: ('C'..='Z')
                .map(|drive| PathBuf::from(format!(r"{drive}:\XboxGames")))
                .collect(),
            folders: game_folders(),
            records: registry_games(),
        }
    });
    let mut pids: Vec<u32> = Vec::new();
    unsafe {
        EnumWindows(
            Some(window_owner_cb),
            (&mut pids as *mut Vec<u32>) as LPARAM,
        )
    };
    let mut found: Vec<Game> = Vec::new();
    for exe in pids.into_iter().filter_map(process_path) {
        if let Some(game) = games::owner(&exe, &installed) {
            if !found.iter().any(|g| g.id == game.id) {
                found.push(game);
            }
        }
    }
    found
}

fn current_win_modifiers() -> u8 {
    let mut mods = 0u8;
    unsafe {
        if GetAsyncKeyState(VK_CONTROL as i32) < 0 {
            mods |= 1;
        }
        if GetAsyncKeyState(VK_SHIFT as i32) < 0 {
            mods |= 2;
        }
        if GetAsyncKeyState(VK_MENU as i32) < 0 {
            mods |= 4;
        }
        if GetAsyncKeyState(VK_LWIN as i32) < 0 || GetAsyncKeyState(VK_RWIN as i32) < 0 {
            mods |= 8;
        }
    }
    mods
}

fn cursor_point() -> POINT {
    let mut point = POINT { x: 0, y: 0 };
    unsafe {
        GetCursorPos(&mut point);
    }
    point
}

/// Part of the primary screen, at most `max_width` wide, as top-down BGRA rows.
/// The pointer is not included, as it is sent separately.
fn grab_primary_screen(max_width: u16, region: ScreenRegion) -> Option<(u16, u16, Vec<u8>)> {
    unsafe {
        let source_w = GetSystemMetrics(SM_CXSCREEN);
        let source_h = GetSystemMetrics(SM_CYSCREEN);
        if source_w <= 0 || source_h <= 0 {
            return None;
        }
        let (x, y, source_w, source_h) = region.pixels(source_w as usize, source_h as usize);
        let (x, y) = (x as i32, y as i32);
        let (source_w, source_h) = (source_w as i32, source_h as i32);
        let width = i32::from(max_width.max(320)).min(source_w);
        let height = (source_h * width / source_w).max(1);

        let screen = GetDC(std::ptr::null_mut());
        if screen.is_null() {
            return None;
        }
        let memory = CreateCompatibleDC(screen);
        let bitmap = CreateCompatibleBitmap(screen, width, height);
        let mut pixels = vec![0u8; width as usize * height as usize * 4];
        let mut copied = false;
        if !memory.is_null() && !bitmap.is_null() {
            let previous = SelectObject(memory, bitmap);
            SetStretchBltMode(memory, HALFTONE);
            SetBrushOrgEx(memory, 0, 0, std::ptr::null_mut());
            copied = StretchBlt(
                memory,
                0,
                0,
                width,
                height,
                screen,
                x,
                y,
                source_w,
                source_h,
                SRCCOPY | CAPTUREBLT,
            ) != 0;
            // A bitmap must not be selected while its bits are read.
            SelectObject(memory, previous);

            let mut header: BITMAPINFO = std::mem::zeroed();
            header.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            header.bmiHeader.biWidth = width;
            header.bmiHeader.biHeight = -height;
            header.bmiHeader.biPlanes = 1;
            header.bmiHeader.biBitCount = 32;
            header.bmiHeader.biCompression = BI_RGB;
            copied = copied
                && GetDIBits(
                    memory,
                    bitmap,
                    0,
                    height as u32,
                    pixels.as_mut_ptr().cast(),
                    &mut header,
                    DIB_RGB_COLORS,
                ) != 0;
        }
        if !bitmap.is_null() {
            DeleteObject(bitmap);
        }
        if !memory.is_null() {
            DeleteDC(memory);
        }
        ReleaseDC(std::ptr::null_mut(), screen);
        copied.then_some((width as u16, height as u16, pixels))
    }
}

/// Windows drops input aimed at an elevated window or the secure desktop.
fn note_injection(sent: u32) {
    let blocked = sent == 0;
    if WIN_INPUT_BLOCKED.swap(blocked, Ordering::Relaxed) != blocked && blocked {
        tracing::warn!("Windows blocked injected input; an administrator window may be in front");
    }
}

/// Keeps the hooks answering quickly while InputInSync is in the background:
/// Windows removes a low-level hook that is too slow.
unsafe fn stay_responsive() {
    SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED
            | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
        // Zero turns both kinds of throttling off.
        StateMask: 0,
    };
    SetProcessInformation(
        GetCurrentProcess(),
        ProcessPowerThrottling,
        (&state as *const PROCESS_POWER_THROTTLING_STATE).cast(),
        std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
    );
}

fn send_mouse(dx: i32, dy: i32, data: u32, flags: u32) {
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: INPUT_MARK,
            },
        },
    };
    unsafe {
        note_injection(SendInput(1, &input, std::mem::size_of::<INPUT>() as i32));
    }
}

fn send_key(vk: u16, scan: u16, flags: u32) {
    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: INPUT_MARK,
            },
        },
    };
    unsafe {
        note_injection(SendInput(1, &input, std::mem::size_of::<INPUT>() as i32));
    }
}

/// Moves the pointer to an exact pixel on the virtual desktop. Unlike a relative
/// move this is not affected by the Windows pointer acceleration.
fn move_cursor_to(x: i32, y: i32) {
    let (left, top, width, height) = unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN).max(2),
            GetSystemMetrics(SM_CYVIRTUALSCREEN).max(2),
        )
    };
    let normalize = |value: i32, start: i32, size: i32| {
        let offset = i64::from((value - start).clamp(0, size - 1));
        // Round up so that the OS maps the value back to the same pixel.
        ((offset * 65536 + i64::from(size) - 1) / i64::from(size)) as i32
    };
    send_mouse(
        normalize(x, left, width),
        normalize(y, top, height),
        0,
        MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
    );
}

fn vk_to_hid(vk: u32) -> Option<u16> {
    match vk {
        0x41..=0x5A => Some(0x04 + (vk - 0x41) as u16),
        0x31..=0x39 => Some(0x1E + (vk - 0x31) as u16),
        0x30 => Some(0x27),
        0x0D => Some(0x28),
        0x1B => Some(0x29),
        0x08 => Some(0x2A),
        0x09 => Some(0x2B),
        0x20 => Some(0x2C),
        0xBD => Some(0x2D),
        0xBB => Some(0x2E),
        0xDB => Some(0x2F),
        0xDD => Some(0x30),
        0xDC => Some(0x31),
        0xBA => Some(0x33),
        0xDE => Some(0x34),
        0xC0 => Some(0x35),
        0xBC => Some(0x36),
        0xBE => Some(0x37),
        0xBF => Some(0x38),
        0x14 => Some(0x39),
        0x70..=0x7B => Some(0x3A + (vk - 0x70) as u16),
        0x2D => Some(0x49),
        0x24 => Some(0x4A),
        0x21 => Some(0x4B),
        0x2E => Some(0x4C),
        0x23 => Some(0x4D),
        0x22 => Some(0x4E),
        0x27 => Some(0x4F),
        0x25 => Some(0x50),
        0x28 => Some(0x51),
        0x26 => Some(0x52),
        0x11 | 0xA2 => Some(0xE0),
        0x10 | 0xA0 => Some(0xE1),
        0x12 | 0xA4 => Some(0xE2),
        0x5B => Some(0xE3),
        0xA3 => Some(0xE4),
        0xA1 => Some(0xE5),
        0xA5 => Some(0xE6),
        0x5C => Some(0xE7),
        _ => None,
    }
}

unsafe extern "system" fn win_mouse_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        WIN_MOUSE_EVENTS.fetch_add(1, Ordering::Relaxed);
        if let Some(cb) = WIN_HOOK_CB.get() {
            let info = &*(lparam as *const MSLLHOOKSTRUCT);
            if info.dwExtraInfo != INPUT_MARK {
                let message = wparam as u32;
                let high_word = ((info.mouseData >> 16) & 0xFFFF) as u16;
                let button = |button: u8, down: bool| KvmHookEvent::Button {
                    button,
                    modifiers: current_win_modifiers(),
                    down,
                };
                let event = match message {
                    WM_LBUTTONDOWN => Some(button(0, true)),
                    WM_LBUTTONUP => Some(button(0, false)),
                    WM_RBUTTONDOWN => Some(button(1, true)),
                    WM_RBUTTONUP => Some(button(1, false)),
                    WM_MBUTTONDOWN => Some(button(2, true)),
                    WM_MBUTTONUP => Some(button(2, false)),
                    WM_XBUTTONDOWN | WM_XBUTTONUP => Some(button(
                        if high_word == 1 { 3 } else { 4 },
                        message == WM_XBUTTONDOWN,
                    )),
                    WM_MOUSEWHEEL => Some(KvmHookEvent::Wheel {
                        dx: 0,
                        dy: (i32::from(high_word as i16) / WHEEL_SCALE) as i16,
                    }),
                    WM_MOUSEHWHEEL => Some(KvmHookEvent::Wheel {
                        dx: (i32::from(high_word as i16) / WHEEL_SCALE) as i16,
                        dy: 0,
                    }),
                    WM_MOUSEMOVE => {
                        // `pt` is where the pointer would go, before clipping to
                        // the screen; the pointer has not moved there yet.
                        let current = cursor_point();
                        Some(KvmHookEvent::PointerMove {
                            x: info.pt.x,
                            y: info.pt.y,
                            dx: info.pt.x - current.x,
                            dy: info.pt.y - current.y,
                        })
                    }
                    _ => None,
                };
                if event.is_some_and(|event| cb(event)) {
                    return 1;
                }
            }
        }
    }
    CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
}

unsafe extern "system" fn win_kb_hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        if let Some(cb) = WIN_HOOK_CB.get() {
            let info = &*(lparam as *const KBDLLHOOKSTRUCT);
            let down = matches!(wparam as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
            let up = matches!(wparam as u32, WM_KEYUP | WM_SYSKEYUP);
            if (down || up) && info.dwExtraInfo != INPUT_MARK {
                if let Some(hid_usage) = vk_to_hid(info.vkCode) {
                    if cb(KvmHookEvent::Key {
                        hid_usage,
                        modifiers: current_win_modifiers(),
                        down,
                    }) {
                        return 1;
                    }
                }
            }
        }
    }
    CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
}

unsafe extern "system" fn monitor_cb(
    _monitor: HMONITOR,
    _hdc: HDC,
    rect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let list = &mut *(lparam as *mut Vec<Rect>);
    let r = &*rect;
    list.push(Rect {
        x: r.left,
        y: r.top,
        w: r.right - r.left,
        h: r.bottom - r.top,
    });
    1
}

/// Reading the page of the front browser through UI Automation.
mod browser {
    use super::*;
    use windows::core::Interface;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_MULTITHREADED,
    };
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationValuePattern,
        TreeScope_Descendants, UIA_ControlTypePropertyId, UIA_DocumentControlTypeId,
        UIA_EditControlTypeId, UIA_ValuePatternId, UIA_CONTROLTYPE_ID,
    };
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    const BROWSERS: [(&str, &str, &str); 7] = [
        ("chrome.exe", "chrome", "Google Chrome"),
        ("msedge.exe", "edge", "Microsoft Edge"),
        ("firefox.exe", "firefox", "Firefox"),
        ("brave.exe", "brave", "Brave Browser"),
        ("vivaldi.exe", "vivaldi", "Vivaldi"),
        ("opera.exe", "opera", "Opera"),
        ("arc.exe", "arc", "Arc"),
    ];

    type Browser = (&'static str, &'static str, &'static str);

    fn browser_of(window: HWND) -> Option<Browser> {
        let mut pid = 0;
        // SAFETY: plain queries; the process handle is closed before returning.
        let path = unsafe {
            GetWindowThreadProcessId(window, &mut pid);
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if process.is_null() {
                return None;
            }
            let mut buffer = [0u16; 512];
            let mut len = buffer.len() as u32;
            let ok = QueryFullProcessImageNameW(process, 0, buffer.as_mut_ptr(), &mut len);
            CloseHandle(process);
            if ok == 0 {
                return None;
            }
            String::from_utf16_lossy(&buffer[..len as usize])
        };
        let exe = path.rsplit('\\').next()?.to_lowercase();
        BROWSERS.iter().copied().find(|b| b.0 == exe)
    }

    unsafe extern "system" fn first_browser(window: HWND, found: LPARAM) -> BOOL {
        if IsWindowVisible(window) != 0 && GetWindowTextLengthW(window) > 0 {
            if let Some(browser) = browser_of(window) {
                *(found as *mut Option<(HWND, Browser)>) = Some((window, browser));
                return 0;
            }
        }
        1
    }

    /// The browser window in front, or else the one closest to it.
    fn front_window() -> Option<(HWND, Browser)> {
        // SAFETY: the callback only writes to `found`, which outlives the call.
        unsafe {
            let front = GetForegroundWindow();
            if let Some(browser) = browser_of(front) {
                return Some((front, browser));
            }
            let mut found: Option<(HWND, Browser)> = None;
            EnumWindows(Some(first_browser), (&mut found as *mut _) as LPARAM);
            found
        }
    }

    pub(super) fn front_page() -> Option<AppHandoffRequest> {
        let (window, (_, key, name)) = front_window()?;
        // SAFETY: COM is initialised for this thread while its objects live.
        let url = unsafe {
            let initialised = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
            let url = read_url(window);
            if initialised {
                CoUninitialize();
            }
            url
        }?;
        Some(AppHandoffRequest {
            app_key: key.into(),
            app_name: name.into(),
            url,
            open_new_window: true,
            id: 0,
        })
    }

    unsafe fn read_url(window: HWND) -> Option<String> {
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
        let root = automation
            .ElementFromHandle(windows::Win32::Foundation::HWND(window.cast()))
            .ok()?;
        // Browsers name their private windows; English titles only.
        let title = root.CurrentName().ok()?.to_string();
        if ["(Incognito)", "InPrivate", "Private Browsing"]
            .iter()
            .any(|mark| title.contains(mark))
        {
            return None;
        }
        // The page itself knows its full address. The address bar is the
        // fallback, and leaves out the scheme.
        value_of(&automation, &root, UIA_DocumentControlTypeId)
            .filter(|url| crate::is_web_url(url))
            .or_else(|| {
                value_of(&automation, &root, UIA_EditControlTypeId)
                    .and_then(|text| crate::url_from_address_bar(&text))
            })
    }

    unsafe fn value_of(
        automation: &IUIAutomation,
        root: &IUIAutomationElement,
        kind: UIA_CONTROLTYPE_ID,
    ) -> Option<String> {
        let condition = automation
            .CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(kind.0))
            .ok()?;
        let element = root.FindFirst(TreeScope_Descendants, &condition).ok()?;
        let pattern: IUIAutomationValuePattern = element
            .GetCurrentPattern(UIA_ValuePatternId)
            .ok()?
            .cast()
            .ok()?;
        Some(pattern.CurrentValue().ok()?.to_string())
    }
}

#[derive(Default)]
pub struct WindowsDriver;

impl WindowsDriver {
    fn exe_for_key(app_key: &str) -> Option<&'static str> {
        match app_key.to_lowercase().as_str() {
            "chrome" => Some("chrome.exe"),
            "edge" => Some("msedge.exe"),
            "firefox" => Some("firefox.exe"),
            "brave" => Some("brave.exe"),
            "arc" => Some("Arc.exe"),
            "vivaldi" => Some("vivaldi.exe"),
            "opera" => Some("opera.exe"),
            _ => None,
        }
    }

    fn find_exe_path(exe: &str) -> Option<PathBuf> {
        let candidates = [
            format!(r"C:\Program Files\Google\Chrome\Application\{exe}"),
            format!(r"C:\Program Files (x86)\Microsoft\Edge\Application\{exe}"),
            format!(r"C:\Program Files\Mozilla Firefox\{exe}"),
            format!(r"C:\Program Files\BraveSoftware\Brave-Browser\Application\{exe}"),
        ];
        candidates
            .into_iter()
            .map(PathBuf::from)
            .find(|p| p.exists())
    }

    fn hid_to_vk(hid: u16) -> Option<u16> {
        match hid {
            0x04..=0x1D => Some(0x41 + (hid - 0x04)),
            0x1E..=0x26 => Some(0x31 + (hid - 0x1E)),
            0x27 => Some(0x30),
            0x28 => Some(0x0D), // Enter
            0x29 => Some(0x1B), // Esc
            0x2A => Some(0x08), // Backspace
            0x2B => Some(0x09), // Tab
            0x2C => Some(0x20), // Space
            0x2D => Some(0xBD),
            0x2E => Some(0xBB),
            0x2F => Some(0xDB),
            0x30 => Some(0xDD),
            0x31 => Some(0xDC),
            0x33 => Some(0xBA),
            0x34 => Some(0xDE),
            0x35 => Some(0xC0),
            0x36 => Some(0xBC),
            0x37 => Some(0xBE),
            0x38 => Some(0xBF),
            0x39 => Some(0x14),
            0x3A..=0x45 => Some(0x70 + (hid - 0x3A)),
            0x49 => Some(0x2D), // Insert
            0x4A => Some(0x24), // Home
            0x4B => Some(0x21), // PageUp
            0x4C => Some(0x2E), // Delete
            0x4D => Some(0x23), // End
            0x4E => Some(0x22), // PageDown
            0x4F => Some(0x27), // Right
            0x50 => Some(0x25), // Left
            0x51 => Some(0x28), // Down
            0x52 => Some(0x26), // Up
            0xE0 => Some(0xA2), // Left Ctrl
            0xE1 => Some(0xA0), // Left Shift
            0xE2 => Some(0xA4), // Left Alt
            0xE3 => Some(0x5B), // Left Win
            0xE4 => Some(0xA3), // Right Ctrl
            0xE5 => Some(0xA1), // Right Shift
            0xE6 => Some(0xA5), // Right Alt
            0xE7 => Some(0x5C), // Right Win
            _ => None,
        }
    }
}

unsafe extern "system" fn enum_windows_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if IsWindowVisible(hwnd) == 0 {
        return 1;
    }
    let mut title_buf = [0u16; 256];
    let len = GetWindowTextW(hwnd, title_buf.as_mut_ptr(), title_buf.len() as i32);
    if len <= 0 {
        return 1;
    }
    let title = String::from_utf16_lossy(&title_buf[..len as usize]);
    let mut pid: u32 = 0;
    GetWindowThreadProcessId(hwnd, &mut pid);
    let fg = GetForegroundWindow();
    let list = &mut *(lparam as *mut Vec<ActiveAppInfo>);
    list.push(ActiveAppInfo {
        pid,
        name: title.clone(),
        bundle_or_exe: format!("hwnd:{hwnd:?}"),
        title,
        is_active: hwnd == fg,
        is_hidden: IsIconic(hwnd) != 0,
        icon_png_base64: None,
    });
    1
}

struct FindWindowArg {
    target_pid: u32,
    found: HWND,
}

unsafe extern "system" fn find_hwnd_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if IsWindowVisible(hwnd) == 0 {
        return 1;
    }
    let arg = &mut *(lparam as *mut FindWindowArg);
    let mut pid: u32 = 0;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if pid == arg.target_pid {
        arg.found = hwnd;
        return 0;
    }
    1
}

impl PlatformDriver for WindowsDriver {
    fn host_os(&self) -> &'static str {
        "windows"
    }

    fn hostname(&self) -> String {
        std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Windows-PC".into())
    }

    fn display_resolution(&self) -> String {
        unsafe {
            let w = GetSystemMetrics(SM_CXSCREEN);
            let h = GetSystemMetrics(SM_CYSCREEN);
            format!("{w}×{h}")
        }
    }

    fn list_lan_ips(&self) -> Vec<String> {
        crate::lan_ipv4_addresses()
    }

    fn tailscale_address(&self) -> Option<String> {
        for bin in TAILSCALE_BINS {
            if let Ok(out) = hidden_command(bin)
                .args(["status", "--self", "--json"])
                .output()
            {
                if out.status.success() {
                    if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&out.stdout) {
                        if let Some(dns) = val
                            .get("Self")
                            .and_then(|s| s.get("DNSName"))
                            .and_then(|v| v.as_str())
                        {
                            let trimmed = dns.trim_end_matches('.');
                            if !trimmed.is_empty() {
                                return Some(trimmed.to_string());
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
        for bin in TAILSCALE_BINS {
            if let Ok(out) = hidden_command(bin).args(["status", "--json"]).output() {
                if out.status.success() {
                    peers = crate::parse_tailscale_peers_json(&out.stdout);
                    break;
                }
            }
        }
        peers
    }

    fn permissions_status(&self) -> PermissionsStatus {
        PermissionsStatus {
            accessibility: true,
            screen_recording: true,
            input_monitoring: true,
        }
    }

    fn open_accessibility_settings(&self) -> Result<(), PlatformError> {
        Ok(())
    }

    fn request_permissions(&self, _kind: &str) -> Result<(), PlatformError> {
        Ok(())
    }

    fn permission_guide_context(&self) -> PermissionGuideContext {
        PermissionGuideContext {
            accessibility: true,
            screen_recording: true,
            input_monitoring: true,
            system_settings_open: false,
            auth_prompt_visible: false,
            settings_x: None,
            settings_y: None,
        }
    }

    fn set_launch_at_login(&self, enabled: bool) -> Result<(), PlatformError> {
        let key = wide_null(r"Software\Microsoft\Windows\CurrentVersion\Run");
        let name = wide_null("InputInSync");
        let status = if enabled {
            let exe = std::env::current_exe().map_err(|e| PlatformError::Failed(e.to_string()))?;
            // Quoted so that a path with spaces is not split at startup.
            let value = wide_null(&format!("\"{}\"", exe.display()));
            unsafe {
                RegSetKeyValueW(
                    HKEY_CURRENT_USER,
                    key.as_ptr(),
                    name.as_ptr(),
                    REG_SZ,
                    value.as_ptr().cast(),
                    std::mem::size_of_val(value.as_slice()) as u32,
                )
            }
        } else {
            unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) }
        };
        match status {
            ERROR_SUCCESS => Ok(()),
            ERROR_FILE_NOT_FOUND if !enabled => Ok(()),
            code => Err(PlatformError::Failed(format!(
                "Could not update the Windows startup entry (error {code})"
            ))),
        }
    }

    fn get_clipboard_text(&self) -> Option<String> {
        unsafe {
            if OpenClipboard(std::ptr::null_mut()) == 0 {
                return None;
            }
            let result = if IsClipboardFormatAvailable(CF_UNICODETEXT as u32) != 0 {
                let handle = GetClipboardData(CF_UNICODETEXT as u32);
                if handle.is_null() {
                    None
                } else {
                    let data = GlobalLock(handle).cast::<u16>();
                    if data.is_null() {
                        None
                    } else {
                        let mut len = 0;
                        while *data.add(len) != 0 {
                            len += 1;
                        }
                        let value = String::from_utf16_lossy(std::slice::from_raw_parts(data, len));
                        GlobalUnlock(handle);
                        Some(value)
                    }
                }
            } else {
                None
            };
            CloseClipboard();
            result
        }
    }

    fn set_clipboard_text(&self, text: &str) -> Result<(), PlatformError> {
        let wide = text
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect::<Vec<_>>();
        unsafe {
            if OpenClipboard(std::ptr::null_mut()) == 0 {
                return Err(PlatformError::Failed(
                    "Could not open Windows clipboard".into(),
                ));
            }
            EmptyClipboard();
            let handle = GlobalAlloc(GMEM_MOVEABLE, wide.len() * std::mem::size_of::<u16>());
            if handle.is_null() {
                CloseClipboard();
                return Err(PlatformError::Failed(
                    "Could not allocate clipboard data".into(),
                ));
            }
            let data = GlobalLock(handle).cast::<u16>();
            if data.is_null() {
                CloseClipboard();
                return Err(PlatformError::Failed(
                    "Could not lock clipboard data".into(),
                ));
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), data, wide.len());
            GlobalUnlock(handle);
            if SetClipboardData(CF_UNICODETEXT as u32, handle).is_null() {
                CloseClipboard();
                return Err(PlatformError::Failed(
                    "Could not set Windows clipboard".into(),
                ));
            }
            CloseClipboard();
        }
        Ok(())
    }

    fn start_kvm_hook(&self, callback: KvmHookCallback) -> Result<(), PlatformError> {
        let _ = WIN_HOOK_CB.set(callback);
        if WIN_HOOK_STARTED.swap(true, Ordering::SeqCst) {
            return Ok(());
        }
        let (ready, started) = std::sync::mpsc::channel();
        std::thread::spawn(move || unsafe {
            WIN_HOOK_THREAD.store(GetCurrentThreadId(), Ordering::SeqCst);
            let install = || {
                let mouse =
                    SetWindowsHookExW(WH_MOUSE_LL, Some(win_mouse_hook), std::ptr::null_mut(), 0);
                let keys =
                    SetWindowsHookExW(WH_KEYBOARD_LL, Some(win_kb_hook), std::ptr::null_mut(), 0);
                (mouse, keys)
            };
            let remove = |(mouse, keys): (HHOOK, HHOOK)| {
                UnhookWindowsHookEx(mouse);
                UnhookWindowsHookEx(keys);
            };
            let mut hooks = (!WIN_HOOKS_PAUSED.load(Ordering::SeqCst)).then(install);
            let ok = hooks.is_none_or(|(mouse, keys)| !mouse.is_null() && !keys.is_null());
            let _ = ready.send(ok);
            stay_responsive();
            // Windows removes a slow hook without saying so, so check on it.
            SetTimer(std::ptr::null_mut(), 0, 1000, None);
            let mut watch = HookWatch::new();
            let mut msg: MSG = std::mem::zeroed();
            while ok && GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                if msg.message == WM_TIMER {
                    let point = cursor_point();
                    let lost = watch.lost(
                        (point.x, point.y),
                        WIN_MOUSE_EVENTS.load(Ordering::Relaxed),
                        Instant::now(),
                    );
                    if let Some(installed) = hooks.filter(|_| lost) {
                        tracing::warn!("Installing the input hooks again");
                        remove(installed);
                        hooks = Some(install());
                    }
                } else if msg.message == WM_APP {
                    match (WIN_HOOKS_PAUSED.load(Ordering::SeqCst), hooks) {
                        (true, Some(installed)) => {
                            remove(installed);
                            hooks = None;
                        }
                        (false, None) => {
                            hooks = Some(install());
                            watch = HookWatch::new();
                        }
                        _ => {}
                    }
                }
            }
        });
        if !started.recv().unwrap_or(false) {
            WIN_HOOK_STARTED.store(false, Ordering::SeqCst);
            return Err(PlatformError::Failed(
                "Could not install the Windows input hooks".into(),
            ));
        }
        tracing::info!("Windows WH_MOUSE_LL / WH_KEYBOARD_LL KVM hook started");
        Ok(())
    }

    fn screens(&self) -> Vec<Rect> {
        let mut list: Vec<Rect> = Vec::new();
        unsafe {
            EnumDisplayMonitors(
                std::ptr::null_mut(),
                std::ptr::null(),
                Some(monitor_cb),
                (&mut list as *mut Vec<Rect>) as LPARAM,
            );
        }
        list
    }

    fn cursor_position(&self) -> (i32, i32) {
        let point = cursor_point();
        (point.x, point.y)
    }

    fn set_cursor_position(&self, x: i32, y: i32) -> Result<(), PlatformError> {
        move_cursor_to(x, y);
        Ok(())
    }

    fn set_cursor_locked(&self, locked: bool) -> Result<(), PlatformError> {
        let was_locked = WIN_CURSOR_LOCKED.swap(locked, Ordering::SeqCst);
        if was_locked != locked && locked {
            // Park away from the edges; the hooks swallow all further movement.
            let (w, h) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
            move_cursor_to(w / 2, h / 2);
        }
        Ok(())
    }

    fn set_input_hooks_paused(&self, paused: bool) {
        WIN_HOOKS_PAUSED.store(paused, Ordering::SeqCst);
        let thread = WIN_HOOK_THREAD.load(Ordering::SeqCst);
        if thread != 0 {
            unsafe { PostThreadMessageW(thread, WM_APP, 0, 0) };
        }
    }

    fn running_games(&self) -> Vec<Game> {
        running_games()
    }

    fn set_game_choice_handler(&self, handler: GameChoiceHandler) {
        notify_win::set_handler(handler);
    }

    fn show_game_notice(&self, notice: &GameNotice) {
        notify_win::show(notice);
    }

    fn list_active_apps(&self) -> Result<Vec<ActiveAppInfo>, PlatformError> {
        let mut list: Vec<ActiveAppInfo> = Vec::new();
        unsafe {
            EnumWindows(
                Some(enum_windows_cb),
                (&mut list as *mut Vec<ActiveAppInfo>) as LPARAM,
            );
        }
        Ok(list)
    }

    fn activate_app(&self, pid: u32) -> Result<(), PlatformError> {
        let mut arg = FindWindowArg {
            target_pid: pid,
            found: std::ptr::null_mut(),
        };
        unsafe {
            EnumWindows(
                Some(find_hwnd_cb),
                (&mut arg as *mut FindWindowArg) as LPARAM,
            );
            if !arg.found.is_null() {
                if IsIconic(arg.found) != 0 {
                    ShowWindow(arg.found, SW_RESTORE);
                }
                AllowSetForegroundWindow(ASFW_ANY);
                SetForegroundWindow(arg.found);
            }
        }
        Ok(())
    }

    fn app_action(&self, pid: u32, action: u8) -> Result<(), PlatformError> {
        if action == 0 || action == 1 {
            let mut arg = FindWindowArg {
                target_pid: pid,
                found: std::ptr::null_mut(),
            };
            unsafe {
                EnumWindows(
                    Some(find_hwnd_cb),
                    (&mut arg as *mut FindWindowArg) as LPARAM,
                );
                if !arg.found.is_null() {
                    ShowWindow(arg.found, SW_MINIMIZE);
                }
            }
        } else if action == 2 {
            // End task, as in Task Manager.
            let status = hidden_command("taskkill")
                .args(["/PID", &pid.to_string(), "/F"])
                .status()
                .map_err(|e| PlatformError::Failed(e.to_string()))?;
            if !status.success() {
                return Err(PlatformError::Failed(format!("failed to end pid {pid}")));
            }
        }
        Ok(())
    }

    fn inject_mouse_rel(&self, dx: i16, dy: i16) -> Result<(), PlatformError> {
        // The sender's OS already applied pointer acceleration.
        let point = cursor_point();
        move_cursor_to(point.x + i32::from(dx), point.y + i32::from(dy));
        Ok(())
    }

    fn inject_mouse_abs(&self, x_norm: u16, y_norm: u16) -> Result<(), PlatformError> {
        // Positions are on the mirrored screen, which is the primary one.
        let along =
            |norm: u16, size: i32| (i64::from(norm) * i64::from((size - 1).max(0)) / 65535) as i32;
        let (width, height) =
            unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
        move_cursor_to(along(x_norm, width), along(y_norm, height));
        Ok(())
    }

    fn inject_mouse_button(&self, button: u8, down: bool) -> Result<(), PlatformError> {
        let (flags, data) = match (button, down) {
            (0, true) => (MOUSEEVENTF_LEFTDOWN, 0),
            (0, false) => (MOUSEEVENTF_LEFTUP, 0),
            (1, true) => (MOUSEEVENTF_RIGHTDOWN, 0),
            (1, false) => (MOUSEEVENTF_RIGHTUP, 0),
            (2, true) => (MOUSEEVENTF_MIDDLEDOWN, 0),
            (2, false) => (MOUSEEVENTF_MIDDLEUP, 0),
            // Side buttons: XBUTTON1 is back, XBUTTON2 is forward.
            (side, true) => (MOUSEEVENTF_XDOWN, if side == 3 { 1 } else { 2 }),
            (side, false) => (MOUSEEVENTF_XUP, if side == 3 { 1 } else { 2 }),
        };
        send_mouse(0, 0, data, flags);
        Ok(())
    }

    fn inject_wheel(&self, dx: i16, dy: i16) -> Result<(), PlatformError> {
        if dy != 0 {
            let data = (i32::from(dy) * WHEEL_SCALE) as u32;
            send_mouse(0, 0, data, MOUSEEVENTF_WHEEL);
        }
        if dx != 0 {
            let data = (i32::from(dx) * WHEEL_SCALE) as u32;
            send_mouse(0, 0, data, MOUSEEVENTF_HWHEEL);
        }
        Ok(())
    }

    fn inject_key(&self, hid_usage: u16, _modifiers: u8, down: bool) -> Result<(), PlatformError> {
        let Some(vk) = Self::hid_to_vk(hid_usage) else {
            return Ok(());
        };
        let scan = unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC) } as u16;
        let mut flags = if down { 0 } else { KEYEVENTF_KEYUP };
        // Navigation keys and the right-hand and Windows keys are "extended".
        if matches!(hid_usage, 0x49..=0x52 | 0xE3 | 0xE4 | 0xE6 | 0xE7) {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        send_key(vk, scan, flags);
        Ok(())
    }

    fn inject_text(&self, text: &str) -> Result<(), PlatformError> {
        for ch in text.encode_utf16() {
            send_key(0, ch, KEYEVENTF_UNICODE);
            send_key(0, ch, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP);
        }
        Ok(())
    }

    fn capture_screen(
        &self,
        max_width: u16,
        region: ScreenRegion,
        after: u64,
    ) -> Result<Option<ScreenShot>, PlatformError> {
        let (width, height, pixels) = grab_primary_screen(max_width, region)
            .ok_or_else(|| PlatformError::Failed("Screen capture failed".into()))?;
        // GDI does not say whether anything changed, so compare the pictures.
        let id = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::hash::DefaultHasher::new();
            (region, width, &pixels).hash(&mut hasher);
            hasher.finish()
        };
        if id == after {
            return Ok(None);
        }
        let (full_w, full_h) = self.main_screen_size();
        Ok(Some(ScreenShot {
            id,
            screen: (full_w as u16, full_h as u16),
            region,
            jpeg: encode_jpeg(&pixels, width, height)?,
        }))
    }

    fn main_screen_size(&self) -> (i32, i32) {
        unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
    }

    fn extract_active_browser_handoff(&self) -> Option<AppHandoffRequest> {
        browser::front_page()
    }

    fn handoff_open_url(&self, req: &AppHandoffRequest) -> HandoffOutcome {
        let Some(exe) = Self::exe_for_key(&req.app_key) else {
            return HandoffOutcome {
                status: HandoffStatus::AppNotFound,
                message: format!("{} was not found on this device", req.app_name),
            };
        };

        let Some(path) = Self::find_exe_path(exe) else {
            return HandoffOutcome {
                status: HandoffStatus::AppNotFound,
                message: format!("{} was not found on this device", req.app_name),
            };
        };

        let flag = if req.app_key == "firefox" {
            "-new-window"
        } else {
            "--new-window"
        };
        match Command::new(path).args([flag, &req.url]).spawn() {
            Ok(_) => HandoffOutcome {
                status: HandoffStatus::Opened,
                message: format!("Opened {} in {}", req.url, req.app_name),
            },
            Err(_) => HandoffOutcome {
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
        // ShellExecuteW hands the URL to the default browser without a command
        // interpreter, so characters such as `&` stay part of the URL.
        let operation = wide_null("open");
        let target = wide_null(url);
        let result = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                operation.as_ptr(),
                target.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        // Values of 32 or less are ShellExecute error codes.
        if result as usize <= 32 {
            return Err(PlatformError::Failed(format!(
                "Could not open the default browser (error {})",
                result as usize
            )));
        }
        Ok(())
    }

    fn play_warp_sound(&self, volume: u8) {
        crate::WARP_VOLUME.store(volume.min(100), std::sync::atomic::Ordering::SeqCst);
        crate::trigger_warp_sound_async(play_warp_wind);
    }
}

/// The cue at `volume`. `PlaySoundW` has no volume of its own, and it reads the
/// buffer after returning, so each loudness is built once and kept.
fn warp_wind_at(volume: u8) -> &'static [u8] {
    static SCALED: std::sync::Mutex<Vec<(u8, &'static [u8])>> = std::sync::Mutex::new(Vec::new());
    let full = crate::warp_wind_wav_bytes();
    let Ok(mut cache) = SCALED.lock() else {
        return full;
    };
    if let Some((_, wav)) = cache.iter().find(|(v, _)| *v == volume) {
        return wav;
    }
    let mut wav = full.to_vec();
    // Samples follow the 44 byte header.
    for sample in wav[44..].as_chunks_mut::<2>().0 {
        let value = i32::from(i16::from_le_bytes(*sample));
        let value = (value * i32::from(volume) / 100) as i16;
        *sample = value.to_le_bytes();
    }
    let wav: &'static [u8] = wav.leak();
    cache.push((volume, wav));
    wav
}

fn play_warp_wind() {
    let wav = warp_wind_at(crate::WARP_VOLUME.load(Ordering::SeqCst));
    unsafe {
        PlaySoundW(
            wav.as_ptr().cast::<u16>(),
            std::ptr::null_mut(),
            SND_MEMORY | SND_ASYNC | SND_NODEFAULT,
        );
    }
}
