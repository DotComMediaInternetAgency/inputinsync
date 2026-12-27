//! The Menu Bar (macOS) and System Tray (Windows) menu, the same on both.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use inputinsync_core::{HubSnapshot, PeerDevice};
use inputinsync_platform::LoginItemStatus;
use tauri::menu::{CheckMenuItem, IsMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Manager, Wry};

use crate::{restore_window_logged, show_settings_window, update, AppState};

const DEVICE: &str = "device:";

#[derive(Debug, Clone, PartialEq, Eq)]
enum RowAction {
    /// Move the pointer to this peer.
    Jump(String),
    /// Show the devices, to pair this one.
    Pair,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DeviceRow {
    label: String,
    action: RowAction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Entry {
    /// Why InputInSync is paused.
    Paused,
    Resume,
    GameMode,
    BringBack,
    /// The row with this index.
    Device(usize),
    AddDevice,
    Permission,
    Update,
    Open,
    QuickSettings,
    MobileRemote,
    Settings,
    Help,
    Quit,
    Separator,
}

/// The switches under Quick Settings.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Switches {
    shared_control: bool,
    clipboard_sync: bool,
    warp_sound: bool,
    launch_at_login: bool,
}

/// Everything the menu shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Model {
    /// The device the pointer is on, if it is not this one.
    away: Option<String>,
    devices: Vec<DeviceRow>,
    permission_needed: bool,
    update_available: bool,
    /// The line saying InputInSync is paused.
    paused: Option<String>,
    game_mode: bool,
    switches: Switches,
}

impl Model {
    fn new(snap: &HubSnapshot, update_available: bool, launch_at_login: bool) -> Self {
        let away = snap.active_pointer_peer_id.as_ref().map(|id| {
            let peer = snap.peers.iter().find(|p| &p.id == id);
            peer.map_or_else(|| "the other computer".into(), |p| p.name.clone())
        });
        let paused = if snap.game_mode {
            Some("Paused: Game mode".to_string())
        } else {
            snap.paused_game.as_ref().map(|g| format!("Paused: {g}"))
        };
        Self {
            away,
            devices: device_rows(&snap.peers, paused.is_some()),
            paused,
            game_mode: snap.game_mode,
            // Screen Recording is optional, so it is not asked for here.
            permission_needed: !snap.permissions.accessibility
                || !snap.permissions.input_monitoring,
            update_available,
            switches: Switches {
                shared_control: snap.shared_control,
                clipboard_sync: snap.clipboard_sync,
                warp_sound: snap.warp_sound,
                launch_at_login,
            },
        }
    }

    fn entries(&self) -> Vec<Entry> {
        let mut entries = Vec::new();
        if self.paused.is_some() {
            entries.extend([Entry::Paused, Entry::Resume, Entry::Separator]);
        }
        if self.away.is_some() {
            entries.extend([Entry::BringBack, Entry::Separator]);
        }
        entries.extend((0..self.devices.len()).map(Entry::Device));
        entries.extend([Entry::GameMode, Entry::AddDevice, Entry::Separator]);
        if self.permission_needed {
            entries.push(Entry::Permission);
        }
        if self.update_available {
            entries.push(Entry::Update);
        }
        if self.permission_needed || self.update_available {
            entries.push(Entry::Separator);
        }
        entries.extend([
            Entry::Open,
            Entry::QuickSettings,
            Entry::MobileRemote,
            Entry::Separator,
            Entry::Settings,
            Entry::Help,
            Entry::Separator,
            Entry::Quit,
        ]);
        entries
    }
}

/// One row per paired device, or what was found while there is none.
fn device_rows(peers: &[PeerDevice], paused: bool) -> Vec<DeviceRow> {
    let row = |peer: &PeerDevice, status: &str, action| DeviceRow {
        label: format!("{} · {status}", peer.name),
        action,
    };
    // Devices for tabs and text only are no place for the pointer.
    let (paired, new): (Vec<_>, Vec<_>) = peers
        .iter()
        .filter(|p| !p.share_only)
        .partition(|p| p.paired);
    let mut rows: Vec<_> = paired
        .into_iter()
        .map(|p| {
            if p.connected && paused {
                row(p, "Connected, paused", RowAction::None)
            } else if p.connected {
                row(p, "Connected", RowAction::Jump(p.id.clone()))
            } else {
                row(p, "Standby", RowAction::None)
            }
        })
        .collect();
    if rows.is_empty() {
        rows.extend(
            new.into_iter()
                .map(|p| row(p, "Not paired", RowAction::Pair)),
        );
    }
    if rows.is_empty() {
        rows.push(DeviceRow {
            label: "Searching for devices…".into(),
            action: RowAction::None,
        });
    }
    rows
}

struct Shown {
    model: Model,
    rows: Vec<MenuItem<Wry>>,
}

pub struct Tray {
    menu: Menu<Wry>,
    quick_settings: Submenu<Wry>,
    mobile_remote: Submenu<Wry>,
    help: Submenu<Wry>,
    shared_control: CheckMenuItem<Wry>,
    clipboard_sync: CheckMenuItem<Wry>,
    warp_sound: CheckMenuItem<Wry>,
    launch_at_login: CheckMenuItem<Wry>,
    paused: MenuItem<Wry>,
    resume: MenuItem<Wry>,
    game_mode: CheckMenuItem<Wry>,
    bring_back: MenuItem<Wry>,
    add_device: MenuItem<Wry>,
    permission: MenuItem<Wry>,
    update: MenuItem<Wry>,
    open: MenuItem<Wry>,
    settings: MenuItem<Wry>,
    quit: MenuItem<Wry>,
    /// What the system last said about launch at login. Asking takes a moment,
    /// so that is never done on the main thread.
    login: AtomicBool,
    /// Only touched on the main thread, so menu clicks never wait for it.
    shown: Mutex<Shown>,
}

impl Tray {
    fn new(app: &AppHandle, login: bool) -> tauri::Result<Self> {
        let item =
            |id: &str, text: &str, key: Option<&str>| MenuItem::with_id(app, id, text, true, key);
        let switch =
            |id: &str, text: &str| CheckMenuItem::with_id(app, id, text, true, false, None::<&str>);
        let shared_control = switch("shared_control", "Shared keyboard and mouse")?;
        let clipboard_sync = switch("clipboard_sync", "Clipboard sync")?;
        let warp_sound = switch("warp_sound", "Border warp sound")?;
        let launch_at_login = switch("launch_at_login", "Launch at login")?;
        let version = format!("Version {}", app.package_info().version);
        Ok(Self {
            menu: Menu::new(app)?,
            quick_settings: Submenu::with_items(
                app,
                "Quick Settings",
                true,
                &[
                    &shared_control,
                    &clipboard_sync,
                    &warp_sound,
                    &PredefinedMenuItem::separator(app)?,
                    &launch_at_login,
                ],
            )?,
            mobile_remote: Submenu::with_items(
                app,
                "Mobile Remote",
                true,
                &[
                    &item("copy_link", "Copy share link", None)?,
                    &item("rotate_token", "Rotate QR token", None)?,
                ],
            )?,
            help: Submenu::with_items(
                app,
                "Help",
                true,
                &[
                    &item("permission_guide", "Permission Guide…", None)?,
                    &item("check_updates", "Check for Updates…", None)?,
                    &PredefinedMenuItem::separator(app)?,
                    &MenuItem::with_id(app, "version", version, false, None::<&str>)?,
                ],
            )?,
            shared_control,
            clipboard_sync,
            warp_sound,
            launch_at_login,
            paused: MenuItem::with_id(app, "paused", "", false, None::<&str>)?,
            resume: item("resume_game", "Resume now", None)?,
            game_mode: switch("game_mode", "Game mode")?,
            bring_back: item("bring_back", "", None)?,
            add_device: item("add_device", "Add device…", None)?,
            permission: item("permission", "Permission needed…", None)?,
            update: item("update", "Update available…", None)?,
            open: item("open", "Open InputInSync", None)?,
            settings: item("settings", "Settings…", Some("CmdOrCtrl+,"))?,
            quit: item("quit", "Quit InputInSync", Some("CmdOrCtrl+Q"))?,
            login: AtomicBool::new(login),
            shown: Mutex::new(Shown {
                model: Model::default(),
                rows: Vec::new(),
            }),
        })
    }

    /// Changes only what differs, so that an open menu stays usable.
    fn apply(&self, app: &AppHandle, model: Model) -> tauri::Result<()> {
        // A click flips the check mark by itself, even if the change then fails,
        // so these are compared with the menu and not with the last model.
        for (item, on) in [
            (&self.shared_control, model.switches.shared_control),
            (&self.clipboard_sync, model.switches.clipboard_sync),
            (&self.warp_sound, model.switches.warp_sound),
            (&self.launch_at_login, model.switches.launch_at_login),
            (&self.game_mode, model.game_mode),
        ] {
            if item.is_checked()? != on {
                item.set_checked(on)?;
            }
        }
        let mut shown = self.shown.lock().unwrap();
        if shown.model == model {
            return Ok(());
        }
        if let Some(line) = &model.paused {
            self.paused.set_text(line)?;
        }
        if let Some(name) = &model.away {
            self.bring_back
                .set_text(format!("Bring pointer back from {name}"))?;
        }
        for (index, row) in model.devices.iter().enumerate() {
            let enabled = row.action != RowAction::None;
            if let Some(item) = shown.rows.get(index) {
                item.set_text(&row.label)?;
                item.set_enabled(enabled)?;
            } else {
                let id = format!("{DEVICE}{index}");
                let item = MenuItem::with_id(app, id, &row.label, enabled, None::<&str>)?;
                shown.rows.push(item);
            }
        }
        let entries = model.entries();
        if shown.model.entries() != entries {
            while self.menu.remove_at(0)?.is_some() {}
            for entry in entries {
                let item: &dyn IsMenuItem<Wry> = match entry {
                    Entry::Paused => &self.paused,
                    Entry::Resume => &self.resume,
                    Entry::GameMode => &self.game_mode,
                    Entry::BringBack => &self.bring_back,
                    Entry::Device(index) => &shown.rows[index],
                    Entry::AddDevice => &self.add_device,
                    Entry::Permission => &self.permission,
                    Entry::Update => &self.update,
                    Entry::Open => &self.open,
                    Entry::QuickSettings => &self.quick_settings,
                    Entry::MobileRemote => &self.mobile_remote,
                    Entry::Settings => &self.settings,
                    Entry::Help => &self.help,
                    Entry::Quit => &self.quit,
                    Entry::Separator => &PredefinedMenuItem::separator(app)?,
                };
                self.menu.append(item)?;
            }
        }
        shown.model = model;
        Ok(())
    }

    fn row_action(&self, index: usize) -> RowAction {
        let shown = self.shown.lock().unwrap();
        let row = shown.model.devices.get(index);
        row.map_or(RowAction::None, |row| row.action.clone())
    }
}

/// Builds the icon and its menu. Call it on the main thread.
pub fn create(app: &AppHandle, snap: &HubSnapshot) -> tauri::Result<()> {
    let tray = Tray::new(app, snap.launch_at_login)?;
    tray.apply(app, Model::new(snap, false, snap.launch_at_login))?;

    let icon = TrayIconBuilder::new()
        .menu(&tray.menu)
        .tooltip("InputInSync — KVM & Mobile Remote");
    #[cfg(target_os = "macos")]
    let icon = icon.icon_templated(tauri::include_image!("./icons/tray-template.png"));
    #[cfg(not(target_os = "macos"))]
    let icon = icon.icon(tauri::include_image!("./icons/tray-windows.png"));

    app.manage(tray);
    icon.on_menu_event(|app, event| on_click(app, event.id.as_ref()))
        .build(app)?;
    Ok(())
}

/// Safe to call from any thread.
pub fn refresh(app: &AppHandle, snap: &HubSnapshot) {
    let updates = app.state::<update::Updates>();
    let login = app.state::<Tray>().login.load(Ordering::Relaxed);
    let model = Model::new(snap, updates.available(), login);
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Err(error) = handle.state::<Tray>().apply(&handle, model) {
            eprintln!("InputInSync: failed to update the tray menu: {error}");
        }
    });
}

/// Asks the system about launch at login. Not for the main thread.
pub fn refresh_login(app: &AppHandle) {
    let status = app.state::<AppState>().0.login_item().status;
    let tray = app.state::<Tray>();
    tray.login
        .store(status == LoginItemStatus::On, Ordering::Relaxed);
}

/// Switches launch at login, and shows where to fix it if that did not work.
fn toggle_login(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let engine = &app.state::<AppState>().0;
        let enable = engine.login_item().status != LoginItemStatus::On;
        let item = engine.set_launch_at_login(enable);
        refresh_login(&app);
        refresh(&app, &engine.snapshot());
        if item.error.is_some() || item.status == LoginItemStatus::NeedsApproval {
            let handle = app.clone();
            let _ = app.run_on_main_thread(move || show_settings_window(&handle));
        }
    });
}

/// Flips one preference and leaves the others as they are.
fn toggle_preference(app: &AppHandle, id: &str) {
    let engine = &app.state::<AppState>().0;
    let now = engine.snapshot();
    let flip = |name: &str, on: bool| (id == name).then_some(!on);
    let next = engine.set_preferences(
        now.remote_unlock,
        flip("clipboard_sync", now.clipboard_sync),
        flip("warp_sound", now.warp_sound),
        flip("shared_control", now.shared_control),
        None,
        None,
        None,
    );
    refresh(app, &next);
}

fn on_click(app: &AppHandle, id: &str) {
    let engine = &app.state::<AppState>().0;
    if let Some(index) = id.strip_prefix(DEVICE).and_then(|i| i.parse().ok()) {
        match app.state::<Tray>().row_action(index) {
            RowAction::Jump(peer_id) => refresh(app, &engine.jump_pointer_to_peer(&peer_id)),
            RowAction::Pair => open_hub(app, Some("addDevice")),
            RowAction::None => {}
        }
        return;
    }
    match id {
        "resume_game" => refresh(app, &engine.resume_from_game()),
        "game_mode" => {
            let on = !engine.snapshot().game_mode;
            refresh(app, &engine.set_game_mode(on));
        }
        "bring_back" => refresh(app, &engine.bring_pointer_back()),
        "shared_control" | "clipboard_sync" | "warp_sound" => toggle_preference(app, id),
        "launch_at_login" => toggle_login(app),
        "copy_link" => {
            let url = engine.snapshot().share_url;
            if let Err(error) = engine.driver.set_clipboard_text(&url) {
                eprintln!("InputInSync: failed to copy the share link: {error}");
            }
        }
        "rotate_token" => {
            engine.rotate_token();
        }
        "permission_guide" => crate::show_permission_guide(app),
        "check_updates" => {
            open_hub(app, Some("showUpdate"));
            tauri::async_runtime::spawn(update::check(app.clone(), true));
        }
        "add_device" => open_hub(app, Some("addDevice")),
        "permission" => crate::ask_for_missing_permission(app),
        "update" => open_hub(app, Some("showUpdate")),
        "open" => open_hub(app, None),
        "settings" => show_settings_window(app),
        "quit" => app.exit(0),
        _ => {}
    }
}

/// Shows the main window, and may tell it what to show there.
fn open_hub(app: &AppHandle, action: Option<&str>) {
    restore_window_logged(app, "main", "tray menu");
    let (Some(action), Some(window)) = (action, app.get_webview_window("main")) else {
        return;
    };
    if let Err(error) = window.eval(format!("window.__hub && window.__hub('{action}')")) {
        eprintln!("InputInSync: failed to open {action} from the tray menu: {error}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peer(name: &str, paired: bool, connected: bool, share_only: bool) -> PeerDevice {
        serde_json::from_value(serde_json::json!({
            "id": format!("id-{name}"), "name": name, "os": "windows", "edge": "Left",
            "connected": connected, "paired": paired, "address": "", "latencyMs": 0,
            "resolution": "", "shareOnly": share_only,
        }))
        .unwrap()
    }

    fn rows(peers: &[PeerDevice]) -> Vec<(String, RowAction)> {
        let rows = device_rows(peers, false).into_iter();
        rows.map(|r| (r.label, r.action)).collect()
    }

    #[test]
    fn device_rows_show_status_and_only_connected_ones_move_the_pointer() {
        let shared = peer("ONUR", true, true, true);
        let new = peer("New", false, false, false);
        assert_eq!(
            rows(&[
                peer("ASUS", true, false, false),
                peer("Shelf", true, true, false),
                shared.clone(),
                new.clone(),
            ]),
            [
                ("ASUS · Standby".into(), RowAction::None),
                (
                    "Shelf · Connected".into(),
                    RowAction::Jump("id-Shelf".into())
                ),
            ]
        );
        assert_eq!(
            rows(&[shared.clone(), new]),
            [("New · Not paired".into(), RowAction::Pair)]
        );
        assert_eq!(
            rows(&[shared]),
            [("Searching for devices…".into(), RowAction::None)]
        );
    }

    #[test]
    fn optional_items_appear_only_when_needed() {
        use Entry::*;
        let mut model = Model {
            devices: device_rows(&[], false),
            ..Model::default()
        };
        let usual = [
            Device(0),
            GameMode,
            AddDevice,
            Separator,
            Open,
            QuickSettings,
            MobileRemote,
            Separator,
            Settings,
            Help,
            Separator,
            Quit,
        ];
        assert_eq!(model.entries(), usual);
        model.away = Some("ASUS".into());
        model.permission_needed = true;
        model.update_available = true;
        model.paused = Some("Paused: Example Game".into());
        let mut all = vec![Paused, Resume, Separator, BringBack, Separator];
        all.extend([Device(0), GameMode, AddDevice, Separator]);
        all.extend([Permission, Update, Separator]);
        all.extend(&usual[4..]);
        assert_eq!(model.entries(), all);
    }
}
