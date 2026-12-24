//! Updates from the signed releases on GitHub.
//!
//! macOS replaces the app in place while it runs, so a restart is all that is
//! left. The Windows installer closes the app, so it only runs on "Restart".

use std::sync::{Arc, Mutex};
use std::time::Duration;

use inputinsync_core::CoreEngine;
use serde::Serialize;
use tauri::{AppHandle, Manager};
use tauri_plugin_updater::{Update, UpdaterExt};

const FIRST_CHECK: Duration = Duration::from_secs(20);
const INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Stage {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available,
    Downloading,
    Ready,
    Failed,
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
    pub current: String,
    pub stage: Stage,
    pub version: Option<String>,
    pub notes: Option<String>,
    pub message: Option<String>,
}

struct Pending {
    update: Update,
    /// Downloaded and verified, but not yet installed.
    bytes: Option<Vec<u8>>,
}

#[derive(Default)]
pub struct Updates {
    status: Mutex<UpdateStatus>,
    pending: Mutex<Option<Pending>>,
}

impl Updates {
    pub fn status(&self, app: &AppHandle) -> UpdateStatus {
        let mut status = self.status.lock().unwrap().clone();
        status.current = app.package_info().version.to_string();
        status
    }

    /// Whether there is a newer version, ready or on its way.
    pub fn available(&self) -> bool {
        matches!(
            self.status.lock().unwrap().stage,
            Stage::Available | Stage::Downloading | Stage::Ready
        )
    }

    fn set(&self, stage: Stage, message: Option<String>) {
        let mut status = self.status.lock().unwrap();
        status.stage = stage;
        status.message = message;
    }

    /// Claims the updater, unless a step is already running or an update waits.
    fn begin(&self) -> bool {
        let mut status = self.status.lock().unwrap();
        if matches!(
            status.stage,
            Stage::Checking | Stage::Downloading | Stage::Ready
        ) {
            return false;
        }
        status.stage = Stage::Checking;
        status.message = None;
        true
    }
}

fn engine(app: &AppHandle) -> Arc<CoreEngine> {
    Arc::clone(&app.state::<crate::AppState>().0)
}

/// Waits until no keyboard or mouse is being shared either way.
async fn wait_until_idle(app: &AppHandle) {
    while !engine(app).input_idle() {
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}

/// Looks for a newer release. `manual` also reports that there is none, or why
/// the check failed; background checks stay quiet.
pub async fn check(app: AppHandle, manual: bool) {
    let updates = app.state::<Updates>();
    if !updates.begin() {
        return;
    }
    let found = match app.updater() {
        Ok(updater) => updater.check().await,
        Err(error) => Err(error),
    };
    match found {
        Ok(Some(update)) => {
            {
                let mut status = updates.status.lock().unwrap();
                status.version = Some(update.version.clone());
                status.notes = update.body.clone();
                status.stage = Stage::Available;
            }
            *updates.pending.lock().unwrap() = Some(Pending {
                update,
                bytes: None,
            });
            if engine(&app).update_settings().install {
                download(app.clone()).await;
            } else {
                prompt(&app).await;
            }
        }
        Ok(None) => updates.set(if manual { Stage::UpToDate } else { Stage::Idle }, None),
        Err(error) => {
            eprintln!("InputInSync: update check failed: {error}");
            if manual {
                updates.set(Stage::Failed, Some(format!("Could not check: {error}")));
            } else {
                updates.set(Stage::Idle, None);
            }
        }
    }
}

async fn download(app: AppHandle) {
    let updates = app.state::<Updates>();
    let Some(update) = updates
        .pending
        .lock()
        .unwrap()
        .as_ref()
        .map(|p| p.update.clone())
    else {
        return;
    };
    updates.set(Stage::Downloading, None);
    let bytes = match update.download(|_, _| {}, || {}).await {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("InputInSync: update download failed: {error}");
            updates.set(Stage::Failed, Some(format!("Could not download: {error}")));
            return;
        }
    };
    let keep = if cfg!(target_os = "macos") {
        wait_until_idle(&app).await;
        if let Err(error) = update.install(&bytes) {
            eprintln!("InputInSync: update install failed: {error}");
            updates.set(Stage::Failed, Some(format!("Could not install: {error}")));
            return;
        }
        None
    } else {
        Some(bytes)
    };
    if let Some(pending) = updates.pending.lock().unwrap().as_mut() {
        pending.bytes = keep;
    }
    updates.set(Stage::Ready, None);
    prompt(&app).await;
}

/// Shows the hub once, but never while the pointer is on another device.
async fn prompt(app: &AppHandle) {
    wait_until_idle(app).await;
    crate::restore_window_logged(app, "main", "update");
}

/// "Update" on an available release, or "Restart now" on a prepared one.
pub async fn apply(app: AppHandle) {
    let updates = app.state::<Updates>();
    let stage = updates.status.lock().unwrap().stage;
    match stage {
        Stage::Available | Stage::Failed => download(app.clone()).await,
        Stage::Ready => {
            engine(&app).flush_stats();
            let waiting = updates
                .pending
                .lock()
                .unwrap()
                .as_ref()
                .and_then(|p| p.bytes.clone().map(|b| (p.update.clone(), b)));
            // On Windows the installer closes and reopens the app itself.
            if let Some((update, bytes)) = waiting {
                if let Err(error) = update.install(bytes) {
                    updates.set(Stage::Ready, Some(format!("Could not install: {error}")));
                    return;
                }
            }
            app.restart();
        }
        _ => {}
    }
}

pub fn start(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(FIRST_CHECK).await;
        loop {
            if engine(&app).update_settings().check {
                check(app.clone(), false).await;
            }
            tokio::time::sleep(INTERVAL).await;
        }
    });
}
