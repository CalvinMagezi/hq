//! What is on a Mac's screen by name, from the accessibility interface: the front app's focused
//! window and its menu bar. Needs the same Accessibility permission clicking does.
//!
//! The system-wide question "which app is in front" can fail while that app itself answers, so
//! the owner of the front window, from the window list, is asked directly then.

use std::ffi::c_void;
use std::ptr::NonNull;
use std::time::{Duration, Instant};

use objc2_application_services::{AXError, AXUIElement, AXValue, AXValueType};
use objc2_core_foundation::{
    CFArray, CFBoolean, CFNumber, CFRetained, CFString, CFType, CGPoint, CGSize,
};

use crate::Fail;
use crate::elements::{self, Element, Tree};

/// How long one app gets to answer one question.
const ANSWER_SECS: f32 = 1.0;
/// How long one read of the screen takes at most, and how much of the tree it looks at.
const READ_LIMIT: Duration = Duration::from_secs(6);
const MAX_NODES: usize = 4000;
/// Web pages nest deep: a browser's window holds its page some twenty levels down.
const MAX_DEPTH: usize = 80;
/// How long a browser gets to build the tree of a page it had not been asked about, and the
/// latest a read may have run for that to be worth a second try.
const BUILD_WAIT: Duration = Duration::from_millis(500);
const BUILT_BY: Duration = Duration::from_secs(2);

/// One element of the last read, to press it by.
pub(crate) type Handle = CFRetained<AXUIElement>;

fn ask(of: &AXUIElement, name: &str) -> Result<CFRetained<CFType>, AXError> {
    let name = CFString::from_str(name);
    let mut value: *const CFType = std::ptr::null();
    // SAFETY: `value` is a valid place for one pointer, which the call fills on success.
    let result = unsafe { of.copy_attribute_value(&name, NonNull::from(&mut value)) };
    if result != AXError::Success {
        return Err(result);
    }
    // SAFETY: a copy function hands over one reference, taken here once.
    NonNull::new(value.cast_mut())
        .map(|v| unsafe { CFRetained::from_raw(v) })
        .ok_or(AXError::NoValue)
}

fn attr(of: &AXUIElement, name: &str) -> Option<CFRetained<CFType>> {
    ask(of, name).ok()
}

fn text(of: &AXUIElement, name: &str) -> String {
    let Some(value) = attr(of, name) else {
        return String::new();
    };
    if let Some(s) = value.downcast_ref::<CFString>() {
        return s.to_string();
    }
    value
        .downcast_ref::<CFNumber>()
        .and_then(CFNumber::as_i64)
        .map(|n| n.to_string())
        .unwrap_or_default()
}

fn yes(of: &AXUIElement, name: &str) -> Option<bool> {
    attr(of, name)?
        .downcast_ref::<CFBoolean>()
        .map(CFBoolean::as_bool)
}

fn element(of: &AXUIElement, name: &str) -> Option<Handle> {
    attr(of, name)?.downcast::<AXUIElement>().ok()
}

fn elements_of(of: &AXUIElement, name: &str) -> Vec<Handle> {
    let Some(value) = attr(of, name) else {
        return Vec::new();
    };
    let Ok(list) = value.downcast::<CFArray>() else {
        return Vec::new();
    };
    // SAFETY: these attributes are arrays of accessibility elements, and each is checked below.
    let list = unsafe { list.cast_unchecked::<CFType>() };
    list.iter()
        .filter_map(|item| item.downcast::<AXUIElement>().ok())
        .collect()
}

fn geometry<T: Default>(of: &AXUIElement, name: &str, kind: AXValueType) -> Option<T> {
    let value = attr(of, name)?.downcast::<AXValue>().ok()?;
    let mut out = T::default();
    // SAFETY: `kind` says which plain struct the value holds, and `out` is one of those.
    let read = unsafe { value.value(kind, NonNull::from(&mut out).cast::<c_void>()) };
    read.then_some(out)
}

fn role_of(role: &str, subrole: &str) -> &'static str {
    match role {
        "AXButton" | "AXMenuButton" | "AXDisclosureTriangle" => "button",
        "AXLink" => "link",
        "AXTextField" | "AXTextArea" | "AXComboBox" => "field",
        "AXCheckBox" | "AXSwitch" => "checkbox",
        "AXRadioButton" if subrole == "AXTabButton" => "tab",
        "AXRadioButton" => "radio",
        "AXPopUpButton" | "AXMenuItem" | "AXMenuBarItem" => "menu",
        "AXStaticText" | "AXHeading" => "text",
        _ => "other",
    }
}

fn read_one(of: &AXUIElement) -> (Element, String) {
    let raw = text(of, "AXRole");
    let subrole = text(of, "AXSubrole");
    let role = role_of(&raw, &subrole);
    let secret = subrole == "AXSecureTextField";
    let mut name = [text(of, "AXTitle"), text(of, "AXDescription")]
        .into_iter()
        .find(|s| !s.trim().is_empty())
        .unwrap_or_default();
    // A field is often named by the label beside it, or by its grey hint.
    if name.is_empty() && matches!(role, "field" | "checkbox" | "radio" | "menu") {
        name = element(of, "AXTitleUIElement")
            .map(|label| {
                let value = text(&label, "AXValue");
                if value.is_empty() {
                    text(&label, "AXTitle")
                } else {
                    value
                }
            })
            .unwrap_or_default();
    }
    if name.is_empty() && role == "field" {
        name = text(of, "AXPlaceholderValue");
    }
    if name.is_empty() && role == "text" {
        name = text(of, "AXValue");
    }
    let value = match role {
        "field" | "checkbox" | "radio" | "menu" if !secret => text(of, "AXValue"),
        _ => String::new(),
    };
    let at: CGPoint = geometry(of, "AXPosition", AXValueType::CGPoint).unwrap_or_default();
    let size: CGSize = geometry(of, "AXSize", AXValueType::CGSize).unwrap_or_default();
    let element = Element {
        role: role.to_string(),
        name,
        value,
        x: at.x as i32,
        y: at.y as i32,
        width: size.width.max(0.0) as u32,
        height: size.height.max(0.0) as u32,
        disabled: yes(of, "AXEnabled") == Some(false),
        focused: yes(of, "AXFocused") == Some(true),
    };
    (element, raw)
}

struct Walk {
    started: Instant,
    seen: usize,
    /// A web page with nothing in it: the browser has not built its tree yet.
    unbuilt: bool,
}

impl Walk {
    fn tree(&mut self, of: Handle, depth: usize) -> Option<Tree<Handle>> {
        if self.seen >= MAX_NODES || self.started.elapsed() > READ_LIMIT {
            return None;
        }
        self.seen += 1;
        let (element, raw) = read_one(&of);
        // A closed menu still lists its items. Only an open one is on the screen.
        let closed = raw == "AXMenuBarItem" && yes(&of, "AXSelected") != Some(true);
        let children = if depth >= MAX_DEPTH || closed {
            Vec::new()
        } else {
            let inside = elements_of(&of, "AXChildren");
            self.unbuilt |= raw == "AXWebArea" && inside.is_empty();
            inside
                .into_iter()
                .filter_map(|child| self.tree(child, depth + 1))
                .collect()
        };
        Some(Tree {
            element,
            handle: of,
            children,
        })
    }
}

/// Why nothing could be read.
pub(crate) enum Unread {
    /// The accessibility interface is switched off for hq.
    NotAllowed,
    /// No app would say it is in front; the number is the interface's own error.
    NoFrontApp(i32),
}

/// What one read found.
pub(crate) struct Read {
    pub elements: Vec<(Element, Handle)>,
    /// The name of the app it was read from.
    pub app: Option<String>,
}

/// The app in front: what the system says, or else the owner of the front window.
fn front_app(window_owner: Option<i32>) -> Result<Handle, Unread> {
    // SAFETY: creating the system-wide object and setting how long it waits take no pointers.
    // Set on the system-wide object, the wait holds for every element of this process.
    let system = unsafe { AXUIElement::new_system_wide() };
    unsafe { system.set_messaging_timeout(ANSWER_SECS) };
    let mut error = match ask(&system, "AXFocusedApplication") {
        Ok(app) => match app.downcast::<AXUIElement>() {
            Ok(app) => return Ok(app),
            Err(_) => AXError::NoValue,
        },
        Err(error) => error,
    };
    if error != AXError::APIDisabled
        && let Some(pid) = window_owner
    {
        // SAFETY: any process number is accepted; one that is gone answers with errors.
        let app = unsafe { AXUIElement::new_application(pid) };
        match ask(&app, "AXRole") {
            Ok(_) => return Ok(app),
            Err(why) => error = why,
        }
    }
    match error {
        AXError::APIDisabled => Err(Unread::NotAllowed),
        other => Err(Unread::NoFrontApp(other.0)),
    }
}

/// The front app's window and menu bar, as a flat list with a handle for each. `window_owner` is
/// the process of the front window, asked when the system names no app.
pub(crate) fn read(window_owner: Option<i32>) -> Result<Read, Unread> {
    let app = front_app(window_owner)?;
    // Chrome and Electron apps build their tree only for a program that asks for it.
    let manual = CFString::from_str("AXManualAccessibility");
    // SAFETY: a CFBoolean is a valid value; an app without the attribute just says no.
    unsafe { app.set_attribute_value(&manual, CFBoolean::new(true)) };
    let elements = built(&app, true);
    let name = text(&app, "AXTitle");
    Ok(Read {
        elements,
        app: (!name.is_empty()).then_some(name),
    })
}

/// That process's own window, for a read limited to one app. Not the menu bar: the Apple menu in
/// it lists other apps and documents.
pub(crate) fn read_app(pid: u32) -> Result<Vec<(Element, Handle)>, Fail> {
    let app = app_of(pid).ok_or((
        "screen_failed",
        "macOS did not say what is in that app: look at the picture instead".to_string(),
    ))?;
    let manual = CFString::from_str("AXManualAccessibility");
    // SAFETY: a CFBoolean is a valid value; an app without the attribute just says no.
    unsafe { app.set_attribute_value(&manual, CFBoolean::new(true)) };
    Ok(built(&app, false))
}

/// Brings that process's app to the front, its main window with it.
pub(crate) fn bring(pid: u32) -> bool {
    let Some(app) = app_of(pid) else {
        return false;
    };
    let front = CFString::from_str("AXFrontmost");
    // SAFETY: a CFBoolean is a valid value for this attribute.
    let done = unsafe { app.set_attribute_value(&front, CFBoolean::new(true)) };
    if let Some(window) = windows_of(&app).first() {
        let raise = CFString::from_str("AXRaise");
        // SAFETY: a window without the action answers with an error.
        unsafe { window.perform_action(&raise) };
    }
    done == AXError::Success
}

fn app_of(pid: u32) -> Option<Handle> {
    let pid = i32::try_from(pid).ok().filter(|p| *p > 0)?;
    // SAFETY: takes a process number and answers with an element, also for one that has gone.
    let app = unsafe { AXUIElement::new_application(pid) };
    unsafe { app.set_messaging_timeout(ANSWER_SECS) };
    Some(app)
}

/// Its focused window, or all of them when none is.
fn windows_of(app: &AXUIElement) -> Vec<Handle> {
    let focused: Vec<Handle> = element(app, "AXFocusedWindow").into_iter().collect();
    match focused.is_empty() {
        true => elements_of(app, "AXWindows"),
        false => focused,
    }
}

/// What the app shows, asked once more where a web page in it had not been built yet.
fn built(app: &AXUIElement, menu: bool) -> Vec<(Element, Handle)> {
    let started = Instant::now();
    let (elements, unbuilt) = walk(app, menu);
    if unbuilt && started.elapsed() < BUILT_BY {
        std::thread::sleep(BUILD_WAIT);
        return walk(app, menu).0;
    }
    elements
}

fn walk(app: &AXUIElement, menu: bool) -> (Vec<(Element, Handle)>, bool) {
    let mut roots = windows_of(app);
    if menu {
        roots.extend(element(app, "AXMenuBar"));
    }
    let mut walk = Walk {
        started: Instant::now(),
        seen: 0,
        unbuilt: false,
    };
    let mut out = Vec::new();
    for root in roots {
        if let Some(tree) = walk.tree(root, 0) {
            elements::flatten(tree, false, &mut out);
        }
    }
    (out, walk.unbuilt)
}

/// Presses it as an assistive program does, without moving the pointer. `false` when it has no
/// such action (plain text, for one). An app that has not answered in time took the press all the
/// same: one that opens a dialog answers only when the dialog closes, and clicking as well would
/// press twice, or press whatever the dialog put there.
pub(crate) fn press(of: &AXUIElement) -> bool {
    let action = CFString::from_str("AXPress");
    // SAFETY: the action is a valid string; an element that has none answers with an error.
    let result = unsafe { of.perform_action(&action) };
    matches!(result, AXError::Success | AXError::CannotComplete)
}
