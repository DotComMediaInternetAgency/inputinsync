//! The warp animation: a small transparent, click-through window that is shown
//! for a moment at the screen edge the pointer crosses.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use inputinsync_core::WarpEffect;
use inputinsync_protocol::ScreenEdge;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};

const LABEL: &str = "warp";
/// Size in logical pixels: across the edge, and along it.
const DEPTH: f64 = 160.0;
const LENGTH: f64 = 320.0;
const DURATION: Duration = Duration::from_millis(700);
/// With text to read, the window is deeper and stays longer.
const LABELLED_DEPTH: f64 = 280.0;
const LABELLED_DURATION: Duration = Duration::from_millis(2200);

/// Only the latest animation may hide the window.
static GENERATION: AtomicU64 = AtomicU64::new(0);

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let window =
        WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("index.html?view=warp".into()))
            .title("InputInSync Warp")
            .inner_size(DEPTH, LENGTH)
            .decorations(false)
            .transparent(true)
            .shadow(false)
            .resizable(false)
            .always_on_top(true)
            .visible_on_all_workspaces(true)
            .skip_taskbar(true)
            .focused(false)
            .focusable(false)
            .visible(false)
            .build()?;
    window.set_ignore_cursor_events(true)
}

/// Safe to call from any thread, including the input hook.
pub fn play(app: &AppHandle, effect: WarpEffect) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Err(error) = show(&handle, effect) {
            eprintln!("InputInSync: failed to show the warp effect: {error}");
        }
    });
}

fn show(app: &AppHandle, effect: WarpEffect) -> tauri::Result<()> {
    let Some(window) = app.get_webview_window(LABEL) else {
        return Ok(());
    };
    // The core reports physical pixels on Windows and logical points on macOS.
    #[cfg(target_os = "windows")]
    let scale = app
        .monitor_from_point(f64::from(effect.x), f64::from(effect.y))?
        .map_or(1.0, |m| m.scale_factor());
    #[cfg(not(target_os = "windows"))]
    let scale = 1.0;

    let screen = effect.screen;
    let (depth, duration) = if effect.label.is_some() {
        (LABELLED_DEPTH, LABELLED_DURATION)
    } else {
        (DEPTH, DURATION)
    };
    let (depth, length) = (depth * scale, LENGTH * scale);
    let vertical = matches!(effect.edge, ScreenEdge::Left | ScreenEdge::Right);
    let (width, height) = if vertical {
        (depth, length)
    } else {
        (length, depth)
    };
    let along = |point: i32, start: i32, size: i32| {
        let (start, size) = (f64::from(start), f64::from(size));
        (f64::from(point) - length / 2.0).clamp(start, (start + size - length).max(start))
    };
    let (x, y) = match effect.edge {
        ScreenEdge::Left => (f64::from(screen.x), along(effect.y, screen.y, screen.h)),
        ScreenEdge::Right => (
            f64::from(screen.x + screen.w) - width,
            along(effect.y, screen.y, screen.h),
        ),
        ScreenEdge::Top => (along(effect.x, screen.x, screen.w), f64::from(screen.y)),
        ScreenEdge::Bottom => (
            along(effect.x, screen.x, screen.w),
            f64::from(screen.y + screen.h) - height,
        ),
    };

    #[cfg(target_os = "windows")]
    {
        window.set_position(tauri::PhysicalPosition::new(x, y))?;
        window.set_size(tauri::PhysicalSize::new(width, height))?;
    }
    #[cfg(not(target_os = "windows"))]
    {
        window.set_position(tauri::LogicalPosition::new(x, y))?;
        window.set_size(tauri::LogicalSize::new(width, height))?;
    }

    let edge = match effect.edge {
        ScreenEdge::Left => "left",
        ScreenEdge::Right => "right",
        ScreenEdge::Top => "top",
        ScreenEdge::Bottom => "bottom",
    };
    window.show()?;
    let label = serde_json::to_string(&effect.label).unwrap_or_else(|_| "null".into());
    window.eval(format!(
        "window.__warp && window.__warp('{edge}', {}, {label})",
        effect.entering
    ))?;

    let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(duration).await;
        if GENERATION.load(Ordering::SeqCst) == generation {
            let _ = window.hide();
        }
    });
    Ok(())
}
