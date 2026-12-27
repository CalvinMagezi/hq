//! The two keys that work from any app: Option-Space for the desk bar and Option-Shift-Space for the
//! talk window. Carbon's `RegisterEventHotKey` hears only its own combinations and is delivered to
//! the app that registered them, so it needs no Accessibility permission and reads no other key. No
//! other app's keys, no event tap, no polling.

use std::ffi::c_void;
use std::sync::OnceLock;
use tauri::AppHandle;

/// `kEventClassKeyboard` ('keyb') and `kEventHotKeyPressed`.
const EVENT_CLASS_KEYBOARD: u32 = 0x6B65_7962;
const EVENT_HOT_KEY_PRESSED: u32 = 5;
/// `kEventParamDirectObject` ('----') and `typeEventHotKeyID` ('hkid'): which key it was.
const DIRECT_OBJECT: u32 = 0x2D2D_2D2D;
const TYPE_HOT_KEY_ID: u32 = 0x686B_6964;
/// The space bar's virtual key code, `shiftKey` and `optionKey`.
const KEY_CODE_SPACE: u32 = 49;
const SHIFT_KEY: u32 = 1 << 9;
const OPTION_KEY: u32 = 1 << 11;
/// Names this app's registrations ('HQDB'); the ids are ours alone.
const SIGNATURE: u32 = 0x4851_4442;
const DESK_BAR: u32 = 1;
const TALK: u32 = 2;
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
    fn GetEventParameter(
        event: *mut c_void,
        name: u32,
        desired_type: u32,
        actual_type: *mut u32,
        size: usize,
        actual_size: *mut usize,
        data: *mut c_void,
    ) -> i32;
}

extern "C" fn on_pressed(_: *mut c_void, event: *mut c_void, _: *mut c_void) -> i32 {
    let mut pressed = EventHotKeyId {
        signature: 0,
        id: DESK_BAR,
    };
    // SAFETY: `event` is the event Carbon called this handler with, alive for the call, and
    // `pressed` is a plain struct of the size given, which the call fills in.
    unsafe {
        GetEventParameter(
            event,
            DIRECT_OBJECT,
            TYPE_HOT_KEY_ID,
            std::ptr::null_mut(),
            size_of::<EventHotKeyId>(),
            std::ptr::null_mut(),
            (&raw mut pressed).cast(),
        );
    }
    if let Some(app) = APP.get() {
        if pressed.id == TALK {
            crate::talk_window::open(app);
        } else {
            tauri::async_runtime::spawn(crate::deskbar::toggle(app.clone()));
        }
    }
    NO_ERR
}

/// Registers both keys for the life of the app. When another program holds one of them the menu
/// item still works, and the reason is printed.
pub fn register(app: &AppHandle) {
    if APP.set(app.clone()).is_err() {
        return;
    }
    let spec = EventTypeSpec {
        event_class: EVENT_CLASS_KEYBOARD,
        event_kind: EVENT_HOT_KEY_PRESSED,
    };
    let mut handler = std::ptr::null_mut();
    // SAFETY: plain Carbon calls with valid pointers that live through the call; the handler is an
    // `extern "C"` function with the signature Carbon expects and no state of its own.
    unsafe {
        let target = GetApplicationEventTarget();
        let status = InstallEventHandler(
            target,
            on_pressed,
            1,
            &spec,
            std::ptr::null_mut(),
            &mut handler,
        );
        if status != NO_ERR {
            eprintln!("hotkeys: none are available (status {status}); use the menu");
            return;
        }
        for (id, modifiers, name) in [
            (DESK_BAR, OPTION_KEY, "Option-Space"),
            (TALK, OPTION_KEY | SHIFT_KEY, "Option-Shift-Space"),
        ] {
            let mut key = std::ptr::null_mut();
            let id = EventHotKeyId {
                signature: SIGNATURE,
                id,
            };
            let status = RegisterEventHotKey(KEY_CODE_SPACE, modifiers, id, target, 0, &mut key);
            if status != NO_ERR {
                eprintln!("hotkeys: {name} is not available (status {status}); use the menu");
            }
        }
    }
}
