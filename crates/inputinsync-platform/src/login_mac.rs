//! Launch at login, App Nap and how the app was started.
//!
//! macOS 13 and later register the app itself through `SMAppService`, so it is
//! listed under Open at Login. Older systems use a LaunchAgent, which earlier
//! versions wrote on every macOS.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, NSObjectProtocol, ProtocolObject};
use objc2_foundation::{
    NSActivityOptions, NSAppleEventDescriptor, NSAppleEventManager, NSProcessInfo, NSString, NSURL,
};
use objc2_service_management::{SMAppService, SMAppServiceStatus};

use crate::{login_startup, LoginItemStatus, LoginStartup, PlatformError};

const AGENT_LABEL: &str = "com.inputinsync.app";
/// Tells an app started by the LaunchAgent that this is a login. `SMAppService`
/// launches carry an Apple event instead.
const LOGIN_ARG: &str = "--login";

/// The app's own login item, or `None` before macOS 13.
fn service() -> Option<Retained<SMAppService>> {
    AnyClass::get(c"SMAppService")?;
    // SAFETY: the class exists on this system.
    Some(unsafe { SMAppService::mainAppService() })
}

fn service_status(service: &SMAppService) -> LoginItemStatus {
    // SAFETY: a plain property read.
    match unsafe { service.status() } {
        SMAppServiceStatus::Enabled => LoginItemStatus::On,
        SMAppServiceStatus::RequiresApproval => LoginItemStatus::NeedsApproval,
        _ => LoginItemStatus::Off,
    }
}

fn failed(error: impl ToString) -> PlatformError {
    PlatformError::Failed(error.to_string())
}

fn agent_path() -> Result<PathBuf, PlatformError> {
    let home = std::env::var_os("HOME").ok_or_else(|| failed("HOME is not set"))?;
    Ok(PathBuf::from(home)
        .join("Library/LaunchAgents")
        .join(format!("{AGENT_LABEL}.plist")))
}

fn agent_plist(exe: &str) -> String {
    let exe = exe
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>{AGENT_LABEL}</string>
  <key>ProgramArguments</key><array><string>{exe}</string><string>{LOGIN_ARG}</string></array>
  <key>RunAtLoad</key><true/>
</dict>
</plist>
"#
    )
}

/// Whether a LaunchAgent was written by InputInSync, so that it may be removed.
fn is_own_agent(plist: &str) -> bool {
    plist.contains(&format!("<string>{AGENT_LABEL}</string>"))
        && plist.contains("/inputinsync</string>")
}

/// The LaunchAgent, if there is one and InputInSync wrote it.
fn own_agent(path: &Path) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .filter(|plist| is_own_agent(plist))
}

fn write_agent(path: &Path) -> Result<(), PlatformError> {
    let exe = std::env::current_exe().map_err(failed)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(failed)?;
    }
    std::fs::write(path, agent_plist(&exe.to_string_lossy())).map_err(failed)
}

fn remove_agent(path: &Path) -> Result<(), PlatformError> {
    if own_agent(path).is_some() {
        std::fs::remove_file(path).map_err(failed)?;
    }
    Ok(())
}

fn register(service: &SMAppService) -> Result<(), PlatformError> {
    // SAFETY: called on the app's own service.
    match unsafe { service.registerAndReturnError() } {
        Ok(()) => Ok(()),
        // Refused for now: the status says so, and only the user can allow it.
        Err(_) if service_status(service) != LoginItemStatus::Off => Ok(()),
        Err(error) => Err(failed(error.localizedDescription())),
    }
}

pub fn status() -> LoginItemStatus {
    if let Some(service) = service() {
        return service_status(&service);
    }
    match agent_path().ok().and_then(|path| own_agent(&path)) {
        Some(_) => LoginItemStatus::On,
        None => LoginItemStatus::Off,
    }
}

pub fn set(enabled: bool) -> Result<(), PlatformError> {
    let agent = agent_path()?;
    let Some(service) = service() else {
        return if enabled {
            write_agent(&agent)
        } else {
            remove_agent(&agent)
        };
    };
    if enabled {
        return register(&service);
    }
    // SAFETY: called on the app's own service.
    match unsafe { service.unregisterAndReturnError() } {
        Ok(()) => Ok(()),
        Err(_) if service_status(&service) == LoginItemStatus::Off => Ok(()),
        Err(error) => Err(failed(error.localizedDescription())),
    }
}

/// Runs once per start. Moves an earlier version's LaunchAgent to a login item
/// and turns the default on for a new installation, but otherwise leaves the
/// user's choice in System Settings alone.
pub fn prepare(first_run: bool, wanted: bool) -> Result<(), PlatformError> {
    let agent = agent_path()?;
    let existing = own_agent(&agent);
    let Some(service) = service() else {
        // The path or arguments may be from an earlier version.
        if existing.is_some() || (first_run && wanted) {
            return write_agent(&agent);
        }
        return Ok(());
    };
    let allowed = existing.map(|_| {
        let url = NSURL::fileURLWithPath(&NSString::from_str(&agent.to_string_lossy()));
        // SAFETY: `url` is a file URL that outlives the call.
        let status = unsafe { SMAppService::statusForLegacyURL(&url) };
        status != SMAppServiceStatus::RequiresApproval
    });
    match login_startup(first_run, wanted, allowed) {
        LoginStartup::Leave => Ok(()),
        LoginStartup::Register => register(&service),
        LoginStartup::Migrate { register: on } => {
            // Removed last, so that a failure leaves the old one working.
            if on {
                register(&service)?;
            }
            remove_agent(&agent)
        }
    }
}

pub fn open_settings() -> Result<(), PlatformError> {
    if service().is_some() {
        // SAFETY: the class exists on this system.
        unsafe { SMAppService::openSystemSettingsLoginItems() };
    }
    Ok(())
}

/// Whether macOS started the app at login. Only meaningful while the app
/// finishes launching, because it reads the Apple event that opened it.
pub fn launched_at_login() -> bool {
    if std::env::args().any(|arg| arg == LOGIN_ARG) {
        return true;
    }
    let Some(event) = NSAppleEventManager::sharedAppleEventManager().currentAppleEvent() else {
        return false;
    };
    // `keyAEPropData` is `keyAELaunchedAsLogInItem` for a login item.
    let (key, login_item) = (u32::from_be_bytes(*b"prdt"), u32::from_be_bytes(*b"lgit"));
    // SAFETY: the selector takes a four-character code and returns a descriptor.
    let reason: Option<Retained<NSAppleEventDescriptor>> =
        unsafe { msg_send![&*event, paramDescriptorForKeyword: key] };
    reason.is_some_and(|reason| reason.enumCodeValue() == login_item)
}

struct Activity(#[allow(dead_code)] Retained<ProtocolObject<dyn NSObjectProtocol>>);
// SAFETY: the token is never used again; it only has to stay alive.
unsafe impl Send for Activity {}
unsafe impl Sync for Activity {}

/// Keeps App Nap away for as long as the app runs, since input arrives at any
/// time. The Mac and its display may still sleep.
pub fn prevent_app_nap() {
    static ACTIVITY: OnceLock<Activity> = OnceLock::new();
    ACTIVITY.get_or_init(|| {
        Activity(
            NSProcessInfo::processInfo().beginActivityWithOptions_reason(
                NSActivityOptions::UserInitiatedAllowingIdleSystemSleep,
                &NSString::from_str("Sharing the keyboard and mouse"),
            ),
        )
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_own_agent_is_recognised() {
        let ours = agent_plist("/Applications/InputInSync.app/Contents/MacOS/inputinsync");
        assert!(is_own_agent(&ours));
        assert!(ours.contains("<string>--login</string>"));
        // As written by 0.1.0, without the argument.
        assert!(is_own_agent(&ours.replace("<string>--login</string>", "")));
        assert!(!is_own_agent(&ours.replace("/inputinsync<", "/other<")));
        assert!(!is_own_agent(&ours.replace(AGENT_LABEL, "com.example")));
    }

    #[test]
    fn removing_the_agent_spares_files_of_others() {
        let dir = std::env::temp_dir().join(format!("inputinsync-agent-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("agent.plist");
        std::fs::write(&path, "<string>com.example</string>").unwrap();
        remove_agent(&path).unwrap();
        assert!(path.exists());
        write_agent_for_test(&path);
        remove_agent(&path).unwrap();
        assert!(!path.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn write_agent_for_test(path: &Path) {
        std::fs::write(path, agent_plist("/Applications/A & B/inputinsync")).unwrap();
        assert!(std::fs::read_to_string(path).unwrap().contains("A &amp; B"));
    }
}
