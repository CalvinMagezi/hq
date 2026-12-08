//! A notice posted as HQ itself, so macOS shows HQ's name and icon on it (and lists HQ in System
//! Settings > Notifications). `osascript display notification` can only ever show as Script Editor.
//!
//! This needs the app to be a real bundle: `UNUserNotificationCenter` raises an exception for a bare
//! binary (`cargo run`, `tauri dev`), so `native_available` checks first and the caller falls back
//! to `osascript` there. Nothing leaves the computer.

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, define_class, msg_send};
use objc2_foundation::{NSError, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotification,
    UNNotificationPresentationOptions, UNNotificationRequest, UNNotificationSound,
    UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};
use std::sync::atomic::{AtomicU64, Ordering};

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
    }
);

/// Takes HQ as the notice's owner and asks, once, for permission to show them. Call it on the main
/// thread, early. The person's answer is remembered by macOS; "Don't allow" is respected.
pub fn install() {
    let center = UNUserNotificationCenter::currentNotificationCenter();
    let delegate: Retained<Delegate> = unsafe { msg_send![Delegate::alloc(), init] };
    center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    // The center holds its delegate weakly, so this one has to live as long as the app does.
    std::mem::forget(delegate);
    let done = RcBlock::new(|_granted: Bool, _error: *mut NSError| {});
    center.requestAuthorizationWithOptions_completionHandler(
        UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
        &done,
    );
}

static COUNT: AtomicU64 = AtomicU64::new(0);

/// Posts one notice. `failed` runs (on another thread) if macOS refused it, so the caller can use
/// the older way instead; a notice the person turned off is not a failure and stays quiet.
pub fn post(title: &str, body: &str, failed: impl Fn() + Send + Sync + 'static) {
    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(title));
    content.setBody(&NSString::from_str(body));
    content.setSound(Some(&UNNotificationSound::defaultSound()));
    let id = format!("hq-notice-{}", COUNT.fetch_add(1, Ordering::Relaxed));
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
        &NSString::from_str(&id),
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
