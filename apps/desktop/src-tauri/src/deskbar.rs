//! The desk bar: a small window summoned from anywhere with Option-Space (or the menu's Show Desk
//! Bar). It shows one page of HQ's web app, `/bar`, through the same loopback proxy and with the
//! same sign-in as the main window's web view, and like that view it can call nothing in the app
//! (no capability file names it). What may go where is decided in `hq_desktop::deskbar`; this file
//! makes the window and registers the key. `docs/security/DESKTOP.md`, "The desk bar".

use hq_desktop::Desktop;
use hq_desktop::deskbar::{self, LABEL};
use hq_desktop::window_place::Rect;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::webview::{DownloadEvent, NewWindowResponse, PageLoadEvent};
use tauri::{
    AppHandle, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, WindowEvent,
};

/// Set while a summon waits for the page to finish loading, so a first summon shows the bar once
/// it has something to draw instead of a blank white panel.
static SHOW_WHEN_LOADED: AtomicBool = AtomicBool::new(false);
/// Set while the bar is showing (or about to) because something new waits, not because the person
/// asked for it. Such a bar never takes the keyboard, and goes when nothing waits.
static PEEKING: AtomicBool = AtomicBool::new(false);

/// Shows the bar on the screen with the mouse, or hides it when it is already showing.
pub async fn toggle(app: AppHandle) {
    if let Some(window) = app.get_webview_window(LABEL)
        && window.is_visible().unwrap_or(false)
    {
        dismiss(&app);
        return;
    }
    let desktop = app.state::<Arc<Desktop>>().inner().clone();
    PEEKING.store(false, Ordering::SeqCst);
    if let Err(e) = summon(&app, &desktop).await {
        eprintln!("desk bar: could not show it: {e}");
    }
}

/// Shows the bar by itself, leaving the keyboard with whatever the person is typing in. Does
/// nothing when it is already showing.
pub async fn peek(app: &AppHandle, desktop: &Desktop) {
    if app
        .get_webview_window(LABEL)
        .is_some_and(|w| w.is_visible().unwrap_or(false))
    {
        return;
    }
    PEEKING.store(true, Ordering::SeqCst);
    if let Err(e) = summon(app, desktop).await {
        eprintln!("desk bar: could not show it: {e}");
    }
}

/// Puts away a bar that showed by itself, unless the person has since clicked into it.
pub fn unpeek(app: &AppHandle) {
    if !PEEKING.swap(false, Ordering::SeqCst) {
        return;
    }
    // One still loading must not come up after all.
    SHOW_WHEN_LOADED.store(false, Ordering::SeqCst);
    if let Some(window) = app.get_webview_window(LABEL)
        && !window.is_focused().unwrap_or(false)
    {
        let _ = window.hide();
    }
}

/// Hides the bar. Quiet when it was never made.
pub fn hide(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.hide();
    }
}

/// Puts the bar away because the person asked (its key, Esc, Cmd W, or after a send), and gives the
/// keyboard back to the program it came up over. Hiding alone leaves HQ the active app, so the next
/// words typed would go to HQ's window, or nowhere. A bar without the keyboard has none to give.
pub fn dismiss(app: &AppHandle) {
    let had_keyboard = app
        .get_webview_window(LABEL)
        .is_some_and(|w| w.is_focused().unwrap_or(false));
    hide(app);
    #[cfg(target_os = "macos")]
    if had_keyboard {
        let _ = app.run_on_main_thread(crate::native::return_to_app_before);
    }
    #[cfg(not(target_os = "macos"))]
    let _ = had_keyboard;
}

/// Hides the bar when it loses the keyboard, which is what a click outside it does.
pub fn on_focus_lost(app: &AppHandle) {
    hide(app);
}

async fn summon(app: &AppHandle, desktop: &Desktop) -> Result<(), String> {
    if let Some(window) = app.get_webview_window(LABEL) {
        return reveal(app, &window);
    }
    // The page loads first (it asks the proxy, which starts on first use), then it is shown.
    SHOW_WHEN_LOADED.store(true, Ordering::SeqCst);
    build(app, desktop).await.map(|_| ())
}

/// Puts the bar on the screen with the mouse and gives it the keyboard.
fn reveal(app: &AppHandle, window: &WebviewWindow) -> Result<(), String> {
    let scale = window.scale_factor().map_err(|e| e.to_string())?;
    if let Some(at) = spot(app, scale) {
        let _ = window.set_size(PhysicalSize::new(at.w, at.h));
        let _ = window.set_position(PhysicalPosition::new(at.x, at.y));
    }
    window.show().map_err(|e| e.to_string())?;
    if PEEKING.load(Ordering::SeqCst) {
        return Ok(());
    }
    // Before the bar takes the keyboard: which program had it.
    #[cfg(target_os = "macos")]
    let _ = app.run_on_main_thread(crate::native::remember_app_in_front);
    window.set_focus().map_err(|e| e.to_string())?;
    if let Some(view) = app.get_webview(LABEL) {
        let _ = view.set_focus();
    }
    Ok(())
}

/// Where the panel goes, in physical pixels: on the screen the mouse is on, else the first one.
/// Physical so two screens of different density each get a panel of the right size.
fn spot(app: &AppHandle, scale: f64) -> Option<Rect> {
    let screens: Vec<Rect> = app
        .available_monitors()
        .ok()?
        .iter()
        .map(|m| Rect {
            x: f64::from(m.position().x),
            y: f64::from(m.position().y),
            w: f64::from(m.size().width),
            h: f64::from(m.size().height),
        })
        .collect();
    let mouse = app.cursor_position().ok()?;
    let screen = deskbar::screen_at(&screens, mouse.x, mouse.y)?;
    let size = (deskbar::SIZE.0 * scale, deskbar::SIZE.1 * scale);
    Some(deskbar::place_on(screen, size))
}

async fn build(app: &AppHandle, desktop: &Desktop) -> Result<WebviewWindow, String> {
    let origin = desktop
        .proxy_origin()
        .await
        .map_err(|e| hq_desktop::plain::words(&format!("{e:#}")))?;
    let url: tauri::Url = desktop
        .desk_bar_url()
        .await
        .map_err(|e| hq_desktop::plain::words(&format!("{e:#}")))?
        .parse()
        .map_err(|_| "the proxy address is not a URL".to_string())?;
    let handle = app.clone();
    let loaded = app.clone();
    let window = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::External(url))
        .title("HQ")
        .inner_size(deskbar::SIZE.0, deskbar::SIZE.1)
        .decorations(false)
        .shadow(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .minimizable(false)
        .maximizable(false)
        .visible_on_all_workspaces(true)
        .visible(false)
        .on_navigation(move |url| {
            // The page's Esc asks to be hidden by moving to a fixed address; the move is never made.
            if deskbar::is_hide_request(url.as_str()) {
                dismiss(&handle);
                return false;
            }
            deskbar::navigation_allowed(url.as_str(), &origin)
        })
        .on_new_window(|_, _| NewWindowResponse::Deny)
        .on_download(|_, event| !matches!(event, DownloadEvent::Requested { .. }))
        .on_page_load(move |_, payload| {
            if payload.event() == PageLoadEvent::Finished
                && SHOW_WHEN_LOADED.swap(false, Ordering::SeqCst)
                && let Some(window) = loaded.get_webview_window(LABEL)
                && let Err(e) = reveal(&loaded, &window)
            {
                eprintln!("desk bar: could not show it: {e}");
            }
        })
        .build()
        .map_err(|e| e.to_string())?;
    // Closing it only hides it, so the next summon is instant.
    let closing = window.clone();
    window.on_window_event(move |event| {
        if let WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            let _ = closing.hide();
        }
    });
    #[cfg(target_os = "macos")]
    round_corners(&window);
    Ok(window)
}

/// Rounds the panel's corners: an undecorated macOS window is square, and a transparent window needs
/// the private API this app leaves off (`macOSPrivateApi`). The content view's layer clips to a radius.
#[cfg(target_os = "macos")]
fn round_corners(window: &WebviewWindow) {
    use objc2::msg_send;
    use objc2::runtime::AnyObject;
    /// Matches the panel's `--radius-lg` in the web app.
    const CORNER_RADIUS: f64 = 20.0;
    let Ok(ns_window) = window.ns_window() else {
        return;
    };
    // SAFETY: `ns_window` is the live NSWindow of this window, and the calls are made while the
    // shell builds it on the main thread (`build` runs inside the app's setup and run-loop tasks);
    // each selector is a plain AppKit or Core Animation setter with the argument types given.
    unsafe {
        let window = &*(ns_window as *const AnyObject);
        let view: *mut AnyObject = msg_send![window, contentView];
        if view.is_null() {
            return;
        }
        let _: () = msg_send![view, setWantsLayer: true];
        let layer: *mut AnyObject = msg_send![view, layer];
        if layer.is_null() {
            return;
        }
        let _: () = msg_send![layer, setCornerRadius: CORNER_RADIUS];
        let _: () = msg_send![layer, setMasksToBounds: true];
    }
}

/// The Option-Space hotkey. Carbon's `RegisterEventHotKey` hears only its own combination and is
/// delivered to the app that registered it, so it needs no Accessibility permission and reads no
/// other key. No other app's keys, no event tap, no polling.
#[cfg(target_os = "macos")]
pub mod hotkey {
    use super::toggle;
    use std::ffi::c_void;
    use std::sync::OnceLock;
    use tauri::AppHandle;

    /// `kEventClassKeyboard` ('keyb') and `kEventHotKeyPressed`.
    const EVENT_CLASS_KEYBOARD: u32 = 0x6B65_7962;
    const EVENT_HOT_KEY_PRESSED: u32 = 5;
    /// The space bar's virtual key code, and `optionKey`.
    const KEY_CODE_SPACE: u32 = 49;
    const OPTION_KEY: u32 = 1 << 11;
    /// Names this registration ('HQDB'); the id is ours alone.
    const SIGNATURE: u32 = 0x4851_4442;
    const HOTKEY_ID: u32 = 1;
    const NO_ERR: i32 = 0;

    static APP: OnceLock<AppHandle> = OnceLock::new();

    #[repr(C)]
    struct EventTypeSpec {
        event_class: u32,
        event_kind: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct EventHotKeyId {
        signature: u32,
        id: u32,
    }

    type Handler = extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i32;

    #[link(name = "Carbon", kind = "framework")]
    unsafe extern "C" {
        fn GetApplicationEventTarget() -> *mut c_void;
        fn InstallEventHandler(
            target: *mut c_void,
            handler: Handler,
            count: u32,
            types: *const EventTypeSpec,
            user_data: *mut c_void,
            out: *mut *mut c_void,
        ) -> i32;
        fn RegisterEventHotKey(
            code: u32,
            modifiers: u32,
            id: EventHotKeyId,
            target: *mut c_void,
            options: u32,
            out: *mut *mut c_void,
        ) -> i32;
    }

    extern "C" fn on_pressed(_: *mut c_void, _: *mut c_void, _: *mut c_void) -> i32 {
        if let Some(app) = APP.get() {
            tauri::async_runtime::spawn(toggle(app.clone()));
        }
        NO_ERR
    }

    /// Registers Option-Space for the life of the app. When another program holds the combination
    /// the menu item still works, and the reason is printed.
    pub fn register(app: &AppHandle) {
        if APP.set(app.clone()).is_err() {
            return;
        }
        let spec = EventTypeSpec {
            event_class: EVENT_CLASS_KEYBOARD,
            event_kind: EVENT_HOT_KEY_PRESSED,
        };
        let id = EventHotKeyId {
            signature: SIGNATURE,
            id: HOTKEY_ID,
        };
        let mut handler = std::ptr::null_mut();
        let mut key = std::ptr::null_mut();
        // SAFETY: plain Carbon calls with valid pointers that live through the call; the handler is
        // an `extern "C"` function with the signature Carbon expects and no state of its own.
        let status = unsafe {
            let target = GetApplicationEventTarget();
            let installed = InstallEventHandler(
                target,
                on_pressed,
                1,
                &spec,
                std::ptr::null_mut(),
                &mut handler,
            );
            if installed != NO_ERR {
                installed
            } else {
                RegisterEventHotKey(KEY_CODE_SPACE, OPTION_KEY, id, target, 0, &mut key)
            }
        };
        if status != NO_ERR {
            eprintln!("desk bar: Option-Space is not available (status {status}); use the menu");
        }
    }
}
