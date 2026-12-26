//! Notifications with buttons, through `UNUserNotificationCenter`.

use std::sync::{Once, OnceLock};

use block2::{DynBlock, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{Bool, ProtocolObject};
use objc2::{define_class, msg_send, AnyThread};
use objc2_foundation::{NSArray, NSBundle, NSError, NSObject, NSObjectProtocol, NSSet, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotification, UNNotificationAction,
    UNNotificationActionOptions, UNNotificationCategory, UNNotificationCategoryOptions,
    UNNotificationPresentationOptions, UNNotificationRequest, UNNotificationResponse,
    UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};

use crate::{GameChoice, GameChoiceHandler, GameNotice};

static HANDLER: OnceLock<GameChoiceHandler> = OnceLock::new();

define_class!(
    #[unsafe(super(NSObject))]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl UNUserNotificationCenterDelegate for Delegate {
        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(
            &self,
            _center: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            done: &DynBlock<dyn Fn()>,
        ) {
            let action = response.actionIdentifier().to_string();
            if let (Some(choice), Some(handler)) = (GameChoice::from_id(&action), HANDLER.get()) {
                handler(choice);
            }
            done.call(());
        }

        // Without this, nothing shows while the app is in front.
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _center: &UNUserNotificationCenter,
            _notification: &UNNotification,
            done: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            done.call((
                UNNotificationPresentationOptions::Banner | UNNotificationPresentationOptions::List,
            ));
        }
    }
);

/// `None` outside an app bundle, where asking for the centre would crash.
fn center() -> Option<Retained<UNUserNotificationCenter>> {
    NSBundle::mainBundle().bundleIdentifier()?;
    Some(UNUserNotificationCenter::currentNotificationCenter())
}

fn category(id: &str, notice: &GameNotice) -> Retained<UNNotificationCategory> {
    let actions: Vec<_> = notice
        .buttons()
        .iter()
        .map(|&(choice, title)| {
            UNNotificationAction::actionWithIdentifier_title_options(
                &NSString::from_str(choice.id()),
                &NSString::from_str(title),
                UNNotificationActionOptions::empty(),
            )
        })
        .collect();
    UNNotificationCategory::categoryWithIdentifier_actions_intentIdentifiers_options(
        &NSString::from_str(id),
        &NSArray::from_retained_slice(&actions),
        &NSArray::new(),
        UNNotificationCategoryOptions::empty(),
    )
}

fn category_id(notice: &GameNotice) -> &'static str {
    match notice {
        GameNotice::Ask(_) => "game-ask",
        GameNotice::Paused(_) => "game-paused",
    }
}

pub(crate) fn set_handler(handler: GameChoiceHandler) {
    let _ = HANDLER.set(handler);
    static SETUP: Once = Once::new();
    SETUP.call_once(|| {
        let Some(center) = center() else {
            return;
        };
        let this = Delegate::alloc().set_ivars(());
        let delegate: Retained<Delegate> = unsafe { msg_send![super(this), init] };
        center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        // The centre does not keep its delegate alive.
        std::mem::forget(delegate);
        let categories = [
            GameNotice::Ask(String::new()),
            GameNotice::Paused(String::new()),
        ]
        .map(|notice| category(category_id(&notice), &notice));
        center.setNotificationCategories(&NSSet::from_retained_slice(&categories));
    });
}

pub(crate) fn show(notice: &GameNotice) {
    let Some(center) = center() else {
        return;
    };
    let notice = notice.clone();
    // macOS asks the user once; later calls answer at once.
    let allowed = RcBlock::new(move |granted: Bool, _error: *mut NSError| {
        if !granted.as_bool() {
            return;
        }
        let Some(center) = self::center() else {
            return;
        };
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str(&notice.title()));
        content.setBody(&NSString::from_str(notice.body()));
        content.setCategoryIdentifier(&NSString::from_str(category_id(&notice)));
        // One identifier: a new notice replaces the last.
        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
            &NSString::from_str("game"),
            &content,
            None,
        );
        center.addNotificationRequest_withCompletionHandler(&request, None);
    });
    center
        .requestAuthorizationWithOptions_completionHandler(UNAuthorizationOptions::Alert, &allowed);
}
