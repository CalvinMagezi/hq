//! A notice posted as HQ itself, so macOS shows HQ's name and icon on it (and lists HQ in System
//! Settings > Notifications). `osascript display notification` can only ever show as Script Editor.
//!
//! This needs the app to be a real bundle: `UNUserNotificationCenter` raises an exception for a bare
//! binary (`cargo run`, `tauri dev`), so `native_available` checks first and the caller falls back
//! to `osascript` there. Nothing leaves the computer.

use block2::RcBlock;
use hq_desktop::approval_notices::Buttons;
use hq_desktop::waiting::Answer;
use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, MainThreadMarker, define_class, msg_send};
use objc2_app_kit::NSApplication;
use objc2_foundation::{NSArray, NSError, NSSet, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNAuthorizationStatus, UNMutableNotificationContent, UNNotification,
    UNNotificationAction, UNNotificationActionOptions, UNNotificationCategory,
    UNNotificationCategoryOptions, UNNotificationPresentationOptions, UNNotificationRequest,
    UNNotificationResponse, UNNotificationSettings, UNNotificationSound, UNUserNotificationCenter,
    UNUserNotificationCenterDelegate,
};
use std::collections::HashMap;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Mutex, OnceLock};

/// The names of the two buttons and of the two sets of them a notice can carry.
const ALLOW: &str = "hq.allow";
const DECLINE: &str = "hq.decline";
const WITH_BOTH: &str = "hq.allow-decline";
const WITH_DECLINE: &str = "hq.decline-only";

/// Runs when a notice or one of its buttons is clicked, with the pane it was about (none for a
/// notice from before the app last started) and the button's answer.
type Clicked = Box<dyn Fn(Option<String>, Option<Answer>) + Send + Sync>;
static ON_CLICK: OnceLock<Clicked> = OnceLock::new();
/// Which pane each notice that is up is about, by the notice's id.
static PANES: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

/// How macOS answered the question "may HQ show notices", as last read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Permission {
    Unknown,
    NotAsked,
    Denied,
    Allowed,
}

static PERMISSION: AtomicI64 = AtomicI64::new(-1);

/// Whether this process is an `.app` bundle, the only kind the notification center accepts.
pub fn native_available() -> bool {
    std::env::current_exe()
        .ok()
        .is_some_and(|p| p.to_string_lossy().contains(".app/Contents/MacOS/"))
}

define_class!(
    // A notice raised while HQ's own window is in front (say, on the Chat page) is still shown:
    // without a delegate macOS drops a notification for the frontmost app.
    #[unsafe(super(NSObject))]
    #[name = "HqNoticeDelegate"]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl UNUserNotificationCenterDelegate for Delegate {
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _center: &UNUserNotificationCenter,
            _notification: &UNNotification,
            handler: &block2::DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            handler.call((UNNotificationPresentationOptions::Banner
                | UNNotificationPresentationOptions::List
                | UNNotificationPresentationOptions::Sound,));
        }

        // A click on a notice shows the pane it was about.
        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(
            &self,
            _center: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            handler: &block2::DynBlock<dyn Fn()>,
        ) {
            let id = response.notification().request().identifier().to_string();
            let pane = PANES
                .lock()
                .ok()
                .and_then(|p| p.as_ref().and_then(|m| m.get(&id).cloned()));
            let pressed = response.actionIdentifier().to_string();
            let answer = match pressed.as_str() {
                ALLOW => Some(Answer::Allow),
                DECLINE => Some(Answer::Decline),
                _ => None,
            };
            if let Some(on_click) = ON_CLICK.get() {
                on_click(pane, answer);
            }
            handler.call(());
        }
    }
);

/// Takes HQ as the notice's owner and asks, once, for permission to show them. Call it on the main
/// thread, early. The person's answer is remembered by macOS; "Don't allow" is respected.
pub fn install(
    on_click: impl Fn(Option<String>, Option<Answer>) + Send + Sync + 'static,
    button_words: [String; 2],
) {
    let _ = ON_CLICK.set(Box::new(on_click));
    register_buttons(button_words);
    let center = UNUserNotificationCenter::currentNotificationCenter();
    let delegate: Retained<Delegate> = unsafe { msg_send![Delegate::alloc(), init] };
    center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    // The center holds its delegate weakly, so this one has to live as long as the app does.
    std::mem::forget(delegate);
    let done = RcBlock::new(|_granted: Bool, _error: *mut NSError| refresh_permission());
    center.requestAuthorizationWithOptions_completionHandler(
        UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
        &done,
    );
}

/// Tells macOS the button sets a notice can name. Allow asks for the Mac to be unlocked first.
fn register_buttons([allow, decline]: [String; 2]) {
    let button = |id: &str, title: &str, options| {
        UNNotificationAction::actionWithIdentifier_title_options(
            &NSString::from_str(id),
            &NSString::from_str(title),
            options,
        )
    };
    let allow = button(
        ALLOW,
        &allow,
        UNNotificationActionOptions::AuthenticationRequired,
    );
    let decline = button(DECLINE, &decline, UNNotificationActionOptions::empty());
    let set = |id: &str, actions: &[Retained<UNNotificationAction>]| {
        UNNotificationCategory::categoryWithIdentifier_actions_intentIdentifiers_options(
            &NSString::from_str(id),
            &NSArray::from_retained_slice(actions),
            &NSArray::from_retained_slice(&[]),
            UNNotificationCategoryOptions::empty(),
        )
    };
    let both = set(WITH_BOTH, &[allow, decline.clone()]);
    let one = set(WITH_DECLINE, &[decline]);
    UNUserNotificationCenter::currentNotificationCenter()
        .setNotificationCategories(&NSSet::from_retained_slice(&[both, one]));
}

/// Asks macOS again whether notices may be shown; the answer lands in `permission` a moment later.
pub fn refresh_permission() {
    let read = RcBlock::new(|settings: NonNull<UNNotificationSettings>| {
        let status = unsafe { settings.as_ref() }.authorizationStatus();
        let now = match status {
            UNAuthorizationStatus::NotDetermined => 1,
            UNAuthorizationStatus::Denied => 2,
            _ => 3,
        };
        PERMISSION.store(now, Ordering::Relaxed);
    });
    UNUserNotificationCenter::currentNotificationCenter()
        .getNotificationSettingsWithCompletionHandler(&read);
}

/// What macOS last said. Call `refresh_permission` first for a fresh answer.
pub fn permission() -> Permission {
    match PERMISSION.load(Ordering::Relaxed) {
        1 => Permission::NotAsked,
        2 => Permission::Denied,
        3 => Permission::Allowed,
        _ => Permission::Unknown,
    }
}

/// Puts a number on the Dock icon, or takes it off for zero. Must run on the main thread.
pub fn set_badge(mtm: MainThreadMarker, count: usize) {
    let label = (count > 0).then(|| NSString::from_str(&count.to_string()));
    NSApplication::sharedApplication(mtm)
        .dockTile()
        .setBadgeLabel(label.as_deref());
}

/// Takes notices (by id) off the screen and out of Notification Center: the thing they said has
/// been dealt with.
pub fn withdraw(ids: &[String]) {
    if ids.is_empty() {
        return;
    }
    if let Ok(mut panes) = PANES.lock() {
        for id in ids {
            if let Some(map) = panes.as_mut() {
                map.remove(id);
            }
        }
    }
    let names: Vec<Retained<NSString>> = ids.iter().map(|i| NSString::from_str(i)).collect();
    UNUserNotificationCenter::currentNotificationCenter()
        .removeDeliveredNotificationsWithIdentifiers(&NSArray::from_retained_slice(&names));
}

/// Posts one notice. `failed` runs (on another thread) if macOS refused it, so the caller can use
/// the older way instead; a notice the person turned off is not a failure and stays quiet.
/// A notice with the same `id` replaces the one that is up; `pane` is what a click on it shows.
pub fn post(
    id: &str,
    pane: Option<&str>,
    (title, body): (&str, &str),
    sound: bool,
    buttons: Option<Buttons>,
    failed: impl Fn() + Send + Sync + 'static,
) {
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(title));
    content.setBody(&NSString::from_str(body));
    // One stack in Notification Center for everything HQ says about agents.
    content.setThreadIdentifier(&NSString::from_str("hq-agents"));
    if let Some(buttons) = buttons {
        content.setCategoryIdentifier(&NSString::from_str(match buttons {
            Buttons::AllowDecline => WITH_BOTH,
            Buttons::Decline => WITH_DECLINE,
        }));
    }
    if sound {
        content.setSound(Some(&UNNotificationSound::defaultSound()));
    }
    if let Some(pane) = pane
        && let Ok(mut panes) = PANES.lock()
    {
        panes
            .get_or_insert_with(HashMap::new)
            .insert(id.to_string(), pane.to_string());
    }
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
        &NSString::from_str(id),
        &content,
        None,
    );
    let done = RcBlock::new(move |error: *mut NSError| {
        if !error.is_null() {
            failed();
        }
    });
    UNUserNotificationCenter::currentNotificationCenter()
        .addNotificationRequest_withCompletionHandler(&request, Some(&done));
}
