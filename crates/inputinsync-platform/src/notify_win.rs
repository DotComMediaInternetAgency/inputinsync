//! Toast notifications with buttons.

use std::sync::{Mutex, OnceLock};

use windows::core::{IInspectable, Interface, Ref, HSTRING};
use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{
    ToastActivatedEventArgs, ToastNotification, ToastNotificationManager,
};

use crate::{GameChoice, GameChoiceHandler, GameNotice};

/// The identifier in `tauri.conf.json`, which the installer's shortcut carries.
const APP_ID: &str = "com.inputinsync.app";

static HANDLER: OnceLock<GameChoiceHandler> = OnceLock::new();
/// A toast must outlive its buttons' handler.
static SHOWN: Mutex<Option<ToastNotification>> = Mutex::new(None);

pub(crate) fn set_handler(handler: GameChoiceHandler) {
    let _ = HANDLER.set(handler);
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn toast(notice: &GameNotice) -> windows::core::Result<()> {
    let actions: String = notice
        .buttons()
        .iter()
        .map(|&(choice, title)| {
            format!(
                r#"<action content="{title}" arguments="{}" activationType="foreground"/>"#,
                choice.id()
            )
        })
        .collect();
    let xml = XmlDocument::new()?;
    xml.LoadXml(&HSTRING::from(format!(
        r#"<toast><visual><binding template="ToastGeneric"><text>{}</text><text>{}</text></binding></visual><actions>{actions}</actions></toast>"#,
        escape(&notice.title()),
        escape(notice.body()),
    )))?;
    let toast = ToastNotification::CreateToastNotification(&xml)?;
    toast.Activated(&TypedEventHandler::new(|_, args: Ref<'_, IInspectable>| {
        if let Some(args) = args.as_ref() {
            let pressed = args.cast::<ToastActivatedEventArgs>()?.Arguments()?;
            let choice = GameChoice::from_id(&pressed.to_string());
            if let (Some(choice), Some(handler)) = (choice, HANDLER.get()) {
                handler(choice);
            }
        }
        Ok(())
    }))?;
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_ID))?.Show(&toast)?;
    *SHOWN.lock().unwrap() = Some(toast);
    Ok(())
}

pub(crate) fn show(notice: &GameNotice) {
    if let Err(error) = toast(notice) {
        tracing::warn!("Could not show a notification: {error}");
    }
}
