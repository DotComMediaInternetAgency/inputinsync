mod tab_window;
mod update;
mod warp;

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use inputinsync_core::{
    serve_kvm_peer_network, serve_mobile_controller, CoreEngine, EdgeResistance, HubSnapshot,
    SavedSeconds, ShortcutCheck, ShortcutSlot, StatsSnapshot, TabPicker, TabSettings,
    TransportMode, UpdateSettings,
};
use inputinsync_platform::PermissionGuideContext;
use inputinsync_protocol::{default_switch_presets, AppHandoffRequest, ScreenEdge, SwitchTrigger};
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, LogicalPosition, Manager, State, WindowEvent};

struct AppState(Arc<CoreEngine>);

struct TrayHandles {
    pointer: MenuItem<tauri::Wry>,
    left: MenuItem<tauri::Wry>,
    right: MenuItem<tauri::Wry>,
    preset_items: Vec<(String, SwitchTrigger, CheckMenuItem<tauri::Wry>)>,
    launch_login: CheckMenuItem<tauri::Wry>,
}

fn format_edge_label(snap: &HubSnapshot, edge: ScreenEdge, prefix: &str) -> String {
    match snap.peers.iter().find(|p| p.edge == edge && !p.share_only) {
        Some(p) if p.connected => format!("{prefix}: {} (Connected)", p.name),
        Some(p) => format!("{prefix}: {} (Standby)", p.name),
        None => format!("{prefix}: Searching for devices..."),
    }
}

fn refresh_tray(handles: &TrayHandles, snap: &HubSnapshot) {
    let pointer_label = match snap
        .active_pointer_peer_id
        .as_ref()
        .and_then(|id| snap.peers.iter().find(|p| &p.id == id))
    {
        Some(p) => format!("Pointer on {}", p.name),
        None => format!(
            "Pointer on this {}",
            if snap.host_os == "macos" { "Mac" } else { "PC" }
        ),
    };
    let _ = handles.pointer.set_text(pointer_label);
    let _ = handles
        .left
        .set_text(format_edge_label(snap, ScreenEdge::Left, "Left"));
    let _ = handles
        .right
        .set_text(format_edge_label(snap, ScreenEdge::Right, "Right"));
    for (_, trigger, item) in &handles.preset_items {
        let _ = item.set_checked(trigger == &snap.switch_trigger);
    }
    let _ = handles.launch_login.set_checked(snap.launch_at_login);
}

#[tauri::command]
fn get_stats(day_starts: Vec<u64>, state: State<'_, AppState>) -> StatsSnapshot {
    state.0.stats(&day_starts)
}

#[tauri::command]
fn set_saved_seconds(values: SavedSeconds, state: State<'_, AppState>) {
    state.0.set_saved_seconds(values);
}

#[tauri::command]
fn reset_stats(state: State<'_, AppState>) {
    state.0.reset_stats();
}

#[tauri::command]
fn get_hub_state(state: State<'_, AppState>) -> HubSnapshot {
    state.0.snapshot()
}

#[tauri::command]
fn scan_network(state: State<'_, AppState>) -> HubSnapshot {
    state.0.start_scan(false)
}

#[tauri::command]
fn set_transport(mode: TransportMode, state: State<'_, AppState>) -> HubSnapshot {
    state.0.set_transport(mode)
}

#[tauri::command]
fn select_lan_ip(ip: String, state: State<'_, AppState>) -> HubSnapshot {
    state.0.select_lan_ip(&ip)
}

#[tauri::command]
fn rotate_token(state: State<'_, AppState>) -> HubSnapshot {
    state.0.rotate_token()
}

#[tauri::command]
async fn toggle_peer(peer_id: String, state: State<'_, AppState>) -> Result<HubSnapshot, String> {
    state.0.connect_peer(&peer_id).await
}

#[tauri::command]
async fn add_manual_peer(
    address: String,
    state: State<'_, AppState>,
) -> Result<HubSnapshot, String> {
    state.0.add_manual_peer(&address).await
}

#[tauri::command]
async fn remove_peer(peer_id: String, state: State<'_, AppState>) -> Result<HubSnapshot, String> {
    Ok(state.0.remove_peer(&peer_id).await)
}

#[tauri::command]
async fn request_pairing(
    peer_id: String,
    share_only: Option<bool>,
    state: State<'_, AppState>,
) -> Result<HubSnapshot, String> {
    state
        .0
        .request_pairing_as(&peer_id, share_only.unwrap_or(false))
        .await
}

#[tauri::command]
async fn make_share_only(
    peer_id: String,
    state: State<'_, AppState>,
) -> Result<HubSnapshot, String> {
    Ok(state.0.make_share_only(&peer_id).await)
}

#[tauri::command]
async fn send_text(
    peer_id: String,
    text: String,
    state: State<'_, AppState>,
) -> Result<TabPicker, String> {
    Ok(state.0.send_text(&peer_id, text).await)
}

#[tauri::command]
fn dismiss_text(copy: bool, state: State<'_, AppState>) {
    state.0.dismiss_text(copy);
}

#[tauri::command]
fn cancel_pairing(state: State<'_, AppState>) -> HubSnapshot {
    state.0.cancel_pairing()
}

#[tauri::command]
fn respond_pairing(request_id: u64, approve: bool, state: State<'_, AppState>) -> HubSnapshot {
    state.0.respond_pairing(request_id, approve)
}

#[tauri::command]
fn dismiss_error(state: State<'_, AppState>) -> HubSnapshot {
    state.0.dismiss_error()
}

#[tauri::command]
fn flip_peer_edge(peer_id: String, state: State<'_, AppState>) -> HubSnapshot {
    state.0.flip_peer_edge(&peer_id)
}

#[tauri::command]
fn apply_switch_preset(preset_id: String, state: State<'_, AppState>) -> HubSnapshot {
    state.0.apply_switch_preset(&preset_id)
}

#[tauri::command]
fn set_shortcut(
    slot: ShortcutSlot,
    trigger: SwitchTrigger,
    replace: bool,
    state: State<'_, AppState>,
) -> Result<HubSnapshot, String> {
    state.0.set_shortcut(slot, trigger, replace)
}

#[tauri::command]
fn check_shortcut(
    slot: ShortcutSlot,
    trigger: SwitchTrigger,
    state: State<'_, AppState>,
) -> ShortcutCheck {
    state.0.check_shortcut(slot, trigger)
}

#[tauri::command]
fn shortcut_suggestions(slot: ShortcutSlot, state: State<'_, AppState>) -> Vec<SwitchTrigger> {
    state.0.shortcut_suggestions(slot)
}

#[tauri::command]
fn set_shortcut_recording(recording: bool, state: State<'_, AppState>) {
    state.0.set_shortcut_recording(recording)
}

#[tauri::command]
fn set_double_click_window(ms: u16, state: State<'_, AppState>) -> HubSnapshot {
    state.0.set_double_click_window(ms)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn set_preferences(
    remote_unlock: bool,
    launch_at_login: bool,
    clipboard_sync: Option<bool>,
    warp_sound: Option<bool>,
    shared_control: Option<bool>,
    edge_resistance: Option<EdgeResistance>,
    warp_volume: Option<u8>,
    match_pointer_speed: Option<bool>,
    state: State<'_, AppState>,
) -> HubSnapshot {
    state.0.set_preferences(
        remote_unlock,
        launch_at_login,
        clipboard_sync,
        warp_sound,
        shared_control,
        edge_resistance,
        warp_volume,
        match_pointer_speed,
    )
}

#[tauri::command]
fn set_scroll_settings(
    peer_id: String,
    local_direction: bool,
    percent: Option<u16>,
    state: State<'_, AppState>,
) -> HubSnapshot {
    state
        .0
        .set_scroll_settings(&peer_id, local_direction, percent)
}

#[tauri::command]
fn set_pointer_speed(
    peer_id: String,
    percent: Option<u16>,
    state: State<'_, AppState>,
) -> HubSnapshot {
    state.0.set_pointer_speed(&peer_id, percent)
}

#[tauri::command]
fn set_tab_settings(settings: TabSettings, state: State<'_, AppState>) -> HubSnapshot {
    state.0.set_tab_settings(settings)
}

#[tauri::command]
fn set_update_settings(settings: UpdateSettings, state: State<'_, AppState>) -> HubSnapshot {
    state.0.set_update_settings(settings)
}

#[tauri::command]
fn get_update_status(app: AppHandle, updates: State<'_, update::Updates>) -> update::UpdateStatus {
    updates.status(&app)
}

#[tauri::command]
async fn check_for_updates(app: AppHandle) {
    update::check(app, true).await;
}

#[tauri::command]
async fn install_update(app: AppHandle) {
    update::apply(app).await;
}

#[tauri::command]
fn get_tab_picker(state: State<'_, AppState>) -> TabPicker {
    state.0.tab_picker()
}

#[tauri::command]
async fn send_tab(peer_id: String, state: State<'_, AppState>) -> Result<TabPicker, String> {
    Ok(state.0.send_tab(&peer_id).await)
}

#[tauri::command]
fn answer_tab(accept: bool, state: State<'_, AppState>) {
    state.0.answer_tab(accept);
}

#[tauri::command]
fn close_tab_picker(state: State<'_, AppState>) {
    state.0.close_tab_picker();
}

fn position_guide_window(app: &AppHandle, ctx: &PermissionGuideContext) {
    if let Some(win) = app.get_webview_window("permissions-guide") {
        let x = ctx.settings_x.map(|sx| (sx - 332).max(24)).unwrap_or(48);
        let y = ctx.settings_y.unwrap_or(140);
        let _ = win.set_position(LogicalPosition::new(x, y));
    }
}

#[tauri::command]
fn open_accessibility_settings(state: State<'_, AppState>) -> Result<(), String> {
    state
        .0
        .driver
        .open_accessibility_settings()
        .map_err(|e| e.to_string())
}

/// Asks macOS for one permission and opens its System Settings pane.
#[tauri::command]
fn request_permission(kind: String, state: State<'_, AppState>) -> Result<(), String> {
    state
        .0
        .driver
        .request_permissions(&kind)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn open_permission_guide(
    kind: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<PermissionGuideContext, String> {
    let _ = state.0.driver.request_permissions(&kind);
    let ctx = state.0.driver.permission_guide_context();
    position_guide_window(&app, &ctx);
    restore_window_logged(&app, "permissions-guide", "permission guide command");
    Ok(ctx)
}

#[tauri::command]
fn get_permission_guide_context(
    app: AppHandle,
    state: State<'_, AppState>,
) -> PermissionGuideContext {
    let ctx = state.0.driver.permission_guide_context();
    if ctx.system_settings_open {
        position_guide_window(&app, &ctx);
    }
    ctx
}

fn restore_window(app: &AppHandle, label: &str) -> Result<(), String> {
    let win = app
        .get_webview_window(label)
        .ok_or_else(|| format!("window '{label}' is not registered"))?;
    let mut errors = Vec::new();

    // Restore the Dock entry before showing a background app window.
    #[cfg(target_os = "macos")]
    if let Err(error) = app.set_dock_visibility(true) {
        errors.push(format!("show Dock icon: {error}"));
    }
    // After Hide (Cmd+H) the whole app is hidden, and its windows cannot show.
    #[cfg(target_os = "macos")]
    if let Err(error) = app.show() {
        errors.push(format!("unhide app: {error}"));
    }
    if let Err(error) = win.unminimize() {
        errors.push(format!("unminimize: {error}"));
    }
    if let Err(error) = win.show() {
        errors.push(format!("show: {error}"));
    }
    if let Err(error) = win.set_focus() {
        errors.push(format!("focus: {error}"));
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

/// Hide the Dock icon while the app has no primary window on screen.
/// Auxiliary tab and warp windows do not keep the app in the Dock.
fn update_dock_visibility(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    {
        let any_primary_window_visible = ["main", "settings", "permissions-guide"]
            .into_iter()
            .filter_map(|label| app.get_webview_window(label))
            .any(|window| window.is_visible().unwrap_or(false));
        if !any_primary_window_visible {
            if let Err(error) = app.set_dock_visibility(false) {
                eprintln!("InputInSync: failed to hide Dock icon for background app: {error}");
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = app;
}

#[cfg(target_os = "macos")]
fn hide_app_to_menu_bar(app: &AppHandle) {
    if let Err(error) = app.hide() {
        eprintln!("InputInSync: failed to hide app to menu bar: {error}");
        return;
    }
    #[cfg(target_os = "macos")]
    if let Err(error) = app.set_dock_visibility(false) {
        eprintln!("InputInSync: failed to hide Dock icon for background app: {error}");
    }
}

fn restore_window_logged(app: &AppHandle, label: &str, source: &str) {
    if let Err(error) = restore_window(app, label) {
        eprintln!("InputInSync: failed to restore {label} window from {source}: {error}");
    }
}

/// Keeps the hub in front while someone is waiting for an answer. Windows may
/// refuse to focus a background app, so it is also kept on top.
fn show_pairing_request(app: &AppHandle, pending: bool) {
    if pending {
        restore_window_logged(app, "main", "pairing request");
    }
    let Some(window) = app.get_webview_window("main") else {
        return;
    };
    if let Err(error) = window.set_always_on_top(pending) {
        eprintln!("InputInSync: failed to raise the pairing request: {error}");
    }
    if pending {
        let _ = window.request_user_attention(Some(tauri::UserAttentionType::Critical));
    }
}

fn show_settings_window(app: &AppHandle) {
    restore_window_logged(app, "settings", "settings action");
}

#[tauri::command]
fn open_settings(app: AppHandle) {
    show_settings_window(&app);
}

#[tauri::command]
fn close_permission_guide(app: AppHandle) {
    if let Some(win) = app.get_webview_window("permissions-guide") {
        if let Err(error) = win.hide() {
            eprintln!("InputInSync: failed to hide permission guide: {error}");
        }
        update_dock_visibility(&app);
    }
}

#[tauri::command]
async fn handoff_active_browser(state: State<'_, AppState>) -> Result<HubSnapshot, String> {
    Ok(state.0.send_active_browser_to_peer().await)
}

#[tauri::command]
fn test_app_handoff(
    app_key: String,
    app_name: String,
    url: String,
    state: State<'_, AppState>,
) -> HubSnapshot {
    let _ = state.0.handle_app_handoff(AppHandoffRequest {
        app_key,
        app_name,
        url,
        open_new_window: true,
        id: 0,
    });
    state.0.snapshot()
}

#[tauri::command]
fn open_default_browser(url: String, state: State<'_, AppState>) -> HubSnapshot {
    let _ = state.0.driver.open_in_default_browser(&url);
    state.0.dismiss_warning()
}

#[tauri::command]
fn dismiss_warning(state: State<'_, AppState>) -> HubSnapshot {
    state.0.dismiss_warning()
}

pub fn run() {
    let engine = CoreEngine::new(7444);
    let mobile_engine = Arc::clone(&engine);
    let kvm_engine = Arc::clone(&engine);
    let poll_engine = Arc::clone(&engine);

    tauri::Builder::default()
        // Two copies would fight over the input hooks and ports.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            restore_window_logged(app, "main", "second launch");
        }))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(AppState(engine))
        .manage(update::Updates::default())
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                // Closing the picker also declines what it was showing.
                if window.label() == tab_window::LABEL {
                    window.state::<AppState>().0.close_tab_picker();
                } else {
                    if let Err(error) = window.hide() {
                        eprintln!(
                            "InputInSync: failed to hide {} window after close request: {error}",
                            window.label()
                        );
                    }
                    update_dock_visibility(window.app_handle());
                }
            }
        })
        .setup(move |app| {
            match warp::create(app.handle()) {
                Ok(()) => {
                    let warp_app = app.handle().clone();
                    poll_engine.set_effect_handler(move |effect| warp::play(&warp_app, effect));
                }
                Err(error) => eprintln!("InputInSync: warp effect unavailable: {error}"),
            }
            match tab_window::create(app.handle()) {
                Ok(()) => {
                    let tab_app = app.handle().clone();
                    poll_engine
                        .set_tab_window_handler(move |show| tab_window::show(&tab_app, show));
                }
                Err(error) => eprintln!("InputInSync: tab picker unavailable: {error}"),
            }
            let mobile_addr: SocketAddr = ([0, 0, 0, 0], 7444).into();
            tauri::async_runtime::spawn(async move {
                serve_mobile_controller(mobile_engine, mobile_addr).await;
            });

            tauri::async_runtime::spawn(async move {
                serve_kvm_peer_network(kvm_engine, 7445, 7446).await;
            });

            let snap = poll_engine.snapshot();
            let pointer =
                MenuItem::with_id(app, "pointer", "Pointer on this Mac", false, None::<&str>)?;
            let left = MenuItem::with_id(
                app,
                "jump_left",
                "Left: Searching for devices...",
                true,
                None::<&str>,
            )?;
            let right = MenuItem::with_id(
                app,
                "jump_right",
                "Right: Searching for devices...",
                true,
                None::<&str>,
            )?;

            let mut preset_items = Vec::new();
            for preset in default_switch_presets() {
                let checked = preset.trigger == snap.switch_trigger;
                let item = CheckMenuItem::with_id(
                    app,
                    format!("preset:{}", preset.id),
                    &preset.label,
                    true,
                    checked,
                    None::<&str>,
                )?;
                preset_items.push((preset.id, preset.trigger, item));
            }
            let preset_refs: Vec<&dyn tauri::menu::IsMenuItem<tauri::Wry>> = preset_items
                .iter()
                .map(|(_, _, item)| item as &dyn tauri::menu::IsMenuItem<tauri::Wry>)
                .collect();
            let switch_submenu = Submenu::with_items(app, "Switch Shortcut", true, &preset_refs)?;

            let launch_login = CheckMenuItem::with_id(
                app,
                "launch_login",
                "Launch at Login",
                true,
                snap.launch_at_login,
                None::<&str>,
            )?;
            let pair_list =
                MenuItem::with_id(app, "pair_list", "Pair List & Hub...", true, None::<&str>)?;
            let settings_item =
                MenuItem::with_id(app, "settings", "Settings...", true, Some("CmdOrCtrl+,"))?;
            let perm_guide =
                MenuItem::with_id(app, "perm_guide", "Permission Guide...", true, None::<&str>)?;
            let copy_link = MenuItem::with_id(
                app,
                "copy_link",
                "Copy Mobile Share Link",
                true,
                None::<&str>,
            )?;
            let rotate_item =
                MenuItem::with_id(app, "rotate", "Rotate Mobile QR Token", true, None::<&str>)?;
            let updates_item =
                MenuItem::with_id(app, "updates", "Check for Updates...", true, None::<&str>)?;
            let about_item = MenuItem::with_id(
                app,
                "about",
                format!("About InputInSync (v{})", app.package_info().version),
                false,
                None::<&str>,
            )?;
            let quit_item = MenuItem::with_id(app, "quit", "Quit", true, Some("CmdOrCtrl+Q"))?;

            let sep1 = PredefinedMenuItem::separator(app)?;
            let sep2 = PredefinedMenuItem::separator(app)?;
            let sep3 = PredefinedMenuItem::separator(app)?;

            let menu = Menu::with_items(
                app,
                &[
                    &pointer,
                    &left,
                    &right,
                    &sep1,
                    &switch_submenu,
                    &launch_login,
                    &sep2,
                    &pair_list,
                    &settings_item,
                    &perm_guide,
                    &copy_link,
                    &rotate_item,
                    &updates_item,
                    &about_item,
                    &sep3,
                    &quit_item,
                ],
            )?;

            let handles = Arc::new(Mutex::new(TrayHandles {
                pointer,
                left,
                right,
                preset_items,
                launch_login,
            }));
            refresh_tray(&handles.lock().unwrap(), &snap);

            let tray = TrayIconBuilder::new()
                .menu(&menu)
                .tooltip("InputInSync — KVM & Mobile Remote");

            #[cfg(target_os = "macos")]
            let tray = tray.icon_templated(tauri::include_image!("./icons/tray-template.png"));
            #[cfg(not(target_os = "macos"))]
            let tray = tray.icon(tauri::include_image!("./icons/tray-windows.png"));

            let event_handles = Arc::clone(&handles);
            tray.on_menu_event(move |app, event| {
                let state = app.state::<AppState>();
                let id = event.id.as_ref();
                if let Some(preset_id) = id.strip_prefix("preset:") {
                    let s = state.0.apply_switch_preset(preset_id);
                    refresh_tray(&event_handles.lock().unwrap(), &s);
                    return;
                }
                match id {
                    "settings" => {
                        show_settings_window(app);
                    }
                    "perm_guide" => {
                        let _ = state.0.driver.request_permissions("all");
                        let ctx = state.0.driver.permission_guide_context();
                        position_guide_window(app, &ctx);
                        restore_window_logged(app, "permissions-guide", "tray menu");
                    }
                    "pair_list" | "updates" => {
                        restore_window_logged(app, "main", "tray menu");
                        if id == "updates" {
                            tauri::async_runtime::spawn(update::check(app.clone(), true));
                        }
                    }
                    "jump_left" => {
                        let s = state.0.jump_pointer_to_edge(ScreenEdge::Left);
                        refresh_tray(&event_handles.lock().unwrap(), &s);
                    }
                    "jump_right" => {
                        let s = state.0.jump_pointer_to_edge(ScreenEdge::Right);
                        refresh_tray(&event_handles.lock().unwrap(), &s);
                    }
                    "launch_login" => {
                        let s = state.0.toggle_launch_at_login();
                        refresh_tray(&event_handles.lock().unwrap(), &s);
                    }
                    "copy_link" => {
                        let url = state.0.snapshot().share_url;
                        let _ = state.0.driver.set_clipboard_text(&url);
                    }
                    "rotate" => {
                        let _ = state.0.rotate_token();
                    }
                    "quit" => app.exit(0),
                    _ => {}
                }
            })
            .build(app)?;

            #[cfg(target_os = "macos")]
            {
                let app_about = PredefinedMenuItem::about(app, Some("About InputInSync"), None)?;
                let app_sep1 = PredefinedMenuItem::separator(app)?;
                let app_settings = MenuItem::with_id(
                    app,
                    "app_settings",
                    "Settings...",
                    true,
                    Some("CmdOrCtrl+,"),
                )?;
                let app_sep2 = PredefinedMenuItem::separator(app)?;
                let app_hide = MenuItem::with_id(
                    app,
                    "app_hide",
                    "Hide InputInSync",
                    true,
                    Some("CmdOrCtrl+H"),
                )?;
                let app_sep3 = PredefinedMenuItem::separator(app)?;
                let app_quit = PredefinedMenuItem::quit(app, Some("Quit InputInSync"))?;
                let app_sub = Submenu::with_items(
                    app,
                    "InputInSync",
                    true,
                    &[
                        &app_about,
                        &app_sep1,
                        &app_settings,
                        &app_sep2,
                        &app_hide,
                        &app_sep3,
                        &app_quit,
                    ],
                )?;
                let app_menu = Menu::with_items(app, &[&app_sub])?;
                app.set_menu(app_menu)?;
                app.on_menu_event(|app, event| match event.id.as_ref() {
                    "app_settings" => show_settings_window(app),
                    "app_hide" => hide_app_to_menu_bar(app),
                    _ => {}
                });
            }

            let sync_handles = Arc::clone(&handles);
            let sync_app = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let mut tick = tokio::time::interval(Duration::from_secs(1));
                let mut shown_request = None;
                loop {
                    tick.tick().await;
                    let s = poll_engine.snapshot();
                    // Bring the hub forward once for each new pairing request.
                    let request = s.pairing_request.as_ref().map(|r| r.id);
                    if request != shown_request {
                        show_pairing_request(&sync_app, request.is_some());
                    }
                    shown_request = request;
                    refresh_tray(&sync_handles.lock().unwrap(), &s);
                }
            });

            update::start(app.handle().clone());

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_hub_state,
            get_stats,
            set_saved_seconds,
            reset_stats,
            set_transport,
            select_lan_ip,
            rotate_token,
            toggle_peer,
            request_pairing,
            respond_pairing,
            cancel_pairing,
            add_manual_peer,
            scan_network,
            remove_peer,
            dismiss_error,
            flip_peer_edge,
            apply_switch_preset,
            set_shortcut,
            check_shortcut,
            shortcut_suggestions,
            set_shortcut_recording,
            set_double_click_window,
            set_preferences,
            set_pointer_speed,
            set_scroll_settings,
            open_accessibility_settings,
            open_permission_guide,
            request_permission,
            get_permission_guide_context,
            close_permission_guide,
            open_settings,
            handoff_active_browser,
            test_app_handoff,
            open_default_browser,
            dismiss_warning,
            set_tab_settings,
            get_tab_picker,
            send_tab,
            answer_tab,
            close_tab_picker,
            make_share_only,
            send_text,
            dismiss_text,
            set_update_settings,
            get_update_status,
            check_for_updates,
            install_update,
        ])
        .build(tauri::generate_context!())
        .expect("error while building InputInSync")
        .run(|_app, _event| {
            if let tauri::RunEvent::Exit = _event {
                _app.state::<AppState>().0.flush_stats();
            }
            // Clicking the Dock icon or opening the app again brings a window back.
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = _event {
                let visible = |label| {
                    _app.get_webview_window(label)
                        .is_some_and(|w| w.is_visible().unwrap_or(false))
                };
                let label = if visible("settings") && !visible("main") {
                    "settings"
                } else {
                    "main"
                };
                restore_window_logged(_app, label, "reopen");
            }
        });
}
