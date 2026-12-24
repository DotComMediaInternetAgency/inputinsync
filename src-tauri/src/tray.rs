//! The Menu Bar (macOS) and System Tray (Windows) menu, the same on both.

use std::sync::Mutex;

use inputinsync_core::{HubSnapshot, PeerDevice};
use inputinsync_protocol::ScreenEdge;
use tauri::menu::{IsMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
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
    BringBack,
    Devices,
    Permission,
    Update,
    Open,
    Settings,
    Quit,
    Separator,
}

/// Everything the menu shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Model {
    /// The device the pointer is on, if it is not this one.
    away: Option<String>,
    devices: Vec<DeviceRow>,
    permission_needed: bool,
    update_available: bool,
}

impl Model {
    fn new(snap: &HubSnapshot, update_available: bool) -> Self {
        let away = snap.active_pointer_peer_id.as_ref().map(|id| {
            let peer = snap.peers.iter().find(|p| &p.id == id);
            peer.map_or_else(|| "the other computer".into(), |p| p.name.clone())
        });
        Self {
            away,
            devices: device_rows(&snap.peers),
            // Screen Recording is optional, so it is not asked for here.
            permission_needed: !snap.permissions.accessibility
                || !snap.permissions.input_monitoring,
            update_available,
        }
    }

    fn entries(&self) -> Vec<Entry> {
        let mut entries = Vec::new();
        if self.away.is_some() {
            entries.extend([Entry::BringBack, Entry::Separator]);
        }
        entries.extend([Entry::Devices, Entry::Separator]);
        if self.permission_needed {
            entries.push(Entry::Permission);
        }
        if self.update_available {
            entries.push(Entry::Update);
        }
        if self.permission_needed || self.update_available {
            entries.push(Entry::Separator);
        }
        entries.extend([Entry::Open, Entry::Settings, Entry::Separator, Entry::Quit]);
        entries
    }
}

/// One row per paired device, or per free position on the left and right.
fn device_rows(peers: &[PeerDevice]) -> Vec<DeviceRow> {
    let mut rows = Vec::new();
    for (edge, side) in [
        (ScreenEdge::Left, "Left"),
        (ScreenEdge::Right, "Right"),
        (ScreenEdge::Top, "Top"),
        (ScreenEdge::Bottom, "Bottom"),
    ] {
        let here = |paired| {
            peers
                .iter()
                .filter(move |p| p.edge == edge && !p.share_only && p.paired == paired)
        };
        let before = rows.len();
        rows.extend(here(true).map(|p| DeviceRow {
            label: format!(
                "{side}: {} · {}",
                p.name,
                if p.connected { "Connected" } else { "Standby" }
            ),
            action: if p.connected {
                RowAction::Jump(p.id.clone())
            } else {
                RowAction::None
            },
        }));
        if rows.len() == before {
            rows.extend(here(false).map(|p| DeviceRow {
                label: format!("{side}: {} · Not paired", p.name),
                action: RowAction::Pair,
            }));
        }
        if rows.len() == before && matches!(edge, ScreenEdge::Left | ScreenEdge::Right) {
            rows.push(DeviceRow {
                label: format!("{side}: Searching…"),
                action: RowAction::None,
            });
        }
    }
    rows
}

struct Shown {
    model: Model,
    rows: Vec<MenuItem<Wry>>,
}

pub struct Tray {
    menu: Menu<Wry>,
    devices: Submenu<Wry>,
    bring_back: MenuItem<Wry>,
    permission: MenuItem<Wry>,
    update: MenuItem<Wry>,
    open: MenuItem<Wry>,
    settings: MenuItem<Wry>,
    quit: MenuItem<Wry>,
    /// Only touched on the main thread, so menu clicks never wait for it.
    shown: Mutex<Shown>,
}

impl Tray {
    fn new(app: &AppHandle) -> tauri::Result<Self> {
        let item =
            |id: &str, text: &str, key: Option<&str>| MenuItem::with_id(app, id, text, true, key);
        Ok(Self {
            menu: Menu::new(app)?,
            devices: Submenu::new(app, "Devices", true)?,
            bring_back: item("bring_back", "", None)?,
            permission: item("permission", "Permission needed…", None)?,
            update: item("update", "Update available…", None)?,
            open: item("open", "Open InputInSync", None)?,
            settings: item("settings", "Settings…", Some("CmdOrCtrl+,"))?,
            quit: item("quit", "Quit InputInSync", Some("CmdOrCtrl+Q"))?,
            shown: Mutex::new(Shown {
                model: Model::default(),
                rows: Vec::new(),
            }),
        })
    }

    /// Changes only what differs, so that an open menu stays usable.
    fn apply(&self, app: &AppHandle, model: Model) -> tauri::Result<()> {
        let mut shown = self.shown.lock().unwrap();
        if shown.model == model {
            return Ok(());
        }
        if let Some(name) = &model.away {
            self.bring_back
                .set_text(format!("Bring pointer back from {name}"))?;
        }
        if shown.rows.len() == model.devices.len() {
            for (item, row) in shown.rows.iter().zip(&model.devices) {
                item.set_text(&row.label)?;
                item.set_enabled(row.action != RowAction::None)?;
            }
        } else {
            while self.devices.remove_at(0)?.is_some() {}
            shown.rows.clear();
            for (index, row) in model.devices.iter().enumerate() {
                let enabled = row.action != RowAction::None;
                let id = format!("{DEVICE}{index}");
                let item = MenuItem::with_id(app, id, &row.label, enabled, None::<&str>)?;
                self.devices.append(&item)?;
                shown.rows.push(item);
            }
            self.devices.append(&PredefinedMenuItem::separator(app)?)?;
            let add = MenuItem::with_id(app, "add_device", "Add device…", true, None::<&str>)?;
            self.devices.append(&add)?;
        }
        let entries = model.entries();
        if self.menu.items()?.is_empty() || shown.model.entries() != entries {
            while self.menu.remove_at(0)?.is_some() {}
            for entry in entries {
                let item: &dyn IsMenuItem<Wry> = match entry {
                    Entry::BringBack => &self.bring_back,
                    Entry::Devices => &self.devices,
                    Entry::Permission => &self.permission,
                    Entry::Update => &self.update,
                    Entry::Open => &self.open,
                    Entry::Settings => &self.settings,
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
    let tray = Tray::new(app)?;
    tray.apply(app, Model::new(snap, false))?;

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
    let model = Model::new(snap, updates.available());
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Err(error) = handle.state::<Tray>().apply(&handle, model) {
            eprintln!("InputInSync: failed to update the tray menu: {error}");
        }
    });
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
        "bring_back" => refresh(app, &engine.bring_pointer_back()),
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

    fn peer(name: &str, edge: &str, paired: bool, connected: bool, share: bool) -> PeerDevice {
        serde_json::from_value(serde_json::json!({
            "id": format!("id-{name}"), "name": name, "os": "windows", "edge": edge,
            "connected": connected, "paired": paired, "address": "", "latencyMs": 0,
            "resolution": "", "shareOnly": share,
        }))
        .unwrap()
    }

    fn rows(peers: &[PeerDevice]) -> Vec<(String, RowAction)> {
        let rows = device_rows(peers).into_iter();
        rows.map(|r| (r.label, r.action)).collect()
    }

    #[test]
    fn device_rows_show_status_and_only_connected_ones_move_the_pointer() {
        assert_eq!(
            rows(&[
                peer("ASUS", "Left", true, false, false),
                // Tabs and text only, so it is no place for the pointer.
                peer("ONUR", "Right", true, true, true),
            ]),
            [
                ("Left: ASUS · Standby".into(), RowAction::None),
                ("Right: Searching…".into(), RowAction::None),
            ]
        );
        assert_eq!(
            rows(&[
                peer("ASUS", "Left", true, true, false),
                peer("New", "Right", false, false, false),
                peer("Shelf", "Top", true, false, false),
            ]),
            [
                (
                    "Left: ASUS · Connected".into(),
                    RowAction::Jump("id-ASUS".into())
                ),
                ("Right: New · Not paired".into(), RowAction::Pair),
                ("Top: Shelf · Standby".into(), RowAction::None),
            ]
        );
    }

    #[test]
    fn optional_items_appear_only_when_needed() {
        use Entry::*;
        let mut model = Model::default();
        assert_eq!(
            model.entries(),
            [Devices, Separator, Open, Settings, Separator, Quit]
        );
        model.away = Some("ASUS".into());
        model.permission_needed = true;
        model.update_available = true;
        assert_eq!(
            model.entries(),
            [
                BringBack, Separator, Devices, Separator, Permission, Update, Separator, Open,
                Settings, Separator, Quit
            ]
        );
    }
}
