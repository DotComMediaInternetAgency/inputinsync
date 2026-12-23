//! The small window that asks where to send a tab, or whether to open one.

use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};

pub const LABEL: &str = "tab";

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("index.html?view=tab".into()))
        .title("InputInSync Share")
        .inner_size(380.0, 420.0)
        .resizable(false)
        .minimizable(false)
        .maximizable(false)
        .always_on_top(true)
        .visible_on_all_workspaces(true)
        .center()
        .visible(false)
        .build()?;
    Ok(())
}

/// Safe to call from any thread.
pub fn show(app: &AppHandle, show: bool) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if show {
            if let Some(window) = handle.get_webview_window(LABEL) {
                let _ = window.center();
            }
            crate::restore_window_logged(&handle, LABEL, "send tab");
        } else if let Some(window) = handle.get_webview_window(LABEL) {
            if let Err(error) = window.hide() {
                eprintln!("InputInSync: failed to hide the tab picker: {error}");
            }
        }
    });
}
