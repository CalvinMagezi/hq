//! What is on a Windows screen by name, from UI Automation: the window in front, any open menu
//! and the taskbar.

use std::time::{Duration, Instant};

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation8, IUIAutomation, IUIAutomation2, IUIAutomationCacheRequest, IUIAutomationElement,
    IUIAutomationExpandCollapsePattern, IUIAutomationInvokePattern,
    IUIAutomationSelectionItemPattern, IUIAutomationTogglePattern, IUIAutomationTreeWalker,
    IUIAutomationValuePattern, UIA_BoundingRectanglePropertyId, UIA_ControlTypePropertyId,
    UIA_ExpandCollapsePatternId, UIA_HasKeyboardFocusPropertyId, UIA_InvokePatternId,
    UIA_IsEnabledPropertyId, UIA_IsOffscreenPropertyId, UIA_IsPasswordPropertyId,
    UIA_NamePropertyId, UIA_SelectionItemPatternId, UIA_TogglePatternId,
    UIA_ToggleToggleStatePropertyId, UIA_ValuePatternId, UIA_ValueValuePropertyId,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetClassNameW, GetForegroundWindow, IsWindowVisible,
};
use windows::core::{BSTR, Interface, w};

use crate::Fail;
use crate::elements::{self, Element, Tree};

/// How long one program gets to answer one question, in milliseconds.
const ANSWER_MS: u32 = 2000;
/// How long one read of the screen takes at most, and how much of the tree it looks at.
const READ_LIMIT: Duration = Duration::from_secs(8);
const MAX_NODES: usize = 4000;
const MAX_DEPTH: usize = 40;

/// One element of the last read, to press it by.
pub(crate) type Handle = IUIAutomationElement;

fn no_names(e: windows::core::Error) -> Fail {
    (
        "screen_failed",
        format!("Windows did not say what is on the screen ({e}): look at the picture instead"),
    )
}

fn automation() -> Result<IUIAutomation, Fail> {
    // SAFETY: plain COM setup for this thread. Saying it twice is harmless, and the thread keeps
    // it, so no object made below can outlive it.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let automation: IUIAutomation =
            CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).map_err(no_names)?;
        // A hung program must not hang the read.
        if let Ok(timed) = automation.cast::<IUIAutomation2>() {
            let _ = timed.SetConnectionTimeout(ANSWER_MS);
            let _ = timed.SetTransactionTimeout(ANSWER_MS);
        }
        Ok(automation)
    }
}

/// Everything read about an element, asked for in one go.
fn request(automation: &IUIAutomation) -> Result<IUIAutomationCacheRequest, Fail> {
    // SAFETY: the ids are the system's constants.
    unsafe {
        let cache = automation.CreateCacheRequest().map_err(no_names)?;
        for property in [
            UIA_NamePropertyId,
            UIA_ControlTypePropertyId,
            UIA_BoundingRectanglePropertyId,
            UIA_IsEnabledPropertyId,
            UIA_IsOffscreenPropertyId,
            UIA_HasKeyboardFocusPropertyId,
            UIA_IsPasswordPropertyId,
            UIA_ValueValuePropertyId,
            UIA_ToggleToggleStatePropertyId,
        ] {
            cache.AddProperty(property).map_err(no_names)?;
        }
        cache.AddPattern(UIA_ValuePatternId).map_err(no_names)?;
        cache.AddPattern(UIA_TogglePatternId).map_err(no_names)?;
        Ok(cache)
    }
}

/// UI Automation's control type numbers, as the words callers use.
fn role_of(kind: i32) -> &'static str {
    match kind {
        50000 | 50031 => "button",
        50005 => "link",
        50003 | 50004 => "field",
        50002 => "checkbox",
        50013 => "radio",
        50009 | 50011 => "menu",
        50019 => "tab",
        50020 => "text",
        _ => "other",
    }
}

fn read_one(of: &IUIAutomationElement) -> Element {
    // SAFETY: reads of what `request` cached; a property a program lacks answers with an error.
    unsafe {
        let role = of
            .CachedControlType()
            .map_or("other", |kind| role_of(kind.0));
        let secret = of.CachedIsPassword().is_ok_and(|b| b.as_bool());
        let name = of.CachedName().map(|s| s.to_string()).unwrap_or_default();
        let value = match role {
            "field" if !secret => of
                .GetCachedPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                .and_then(|p| p.CachedValue())
                .map(|s| s.to_string())
                .unwrap_or_default(),
            "checkbox" => of
                .GetCachedPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)
                .and_then(|p| p.CachedToggleState())
                .map(|s| s.0.to_string())
                .unwrap_or_default(),
            _ => String::new(),
        };
        let at = of.CachedBoundingRectangle().unwrap_or_default();
        // Scrolled out of view: it has a place and cannot be pressed there.
        let off = of.CachedIsOffscreen().is_ok_and(|b| b.as_bool());
        let side = |from: i32, to: i32| if off { 0 } else { (to - from).max(0) as u32 };
        Element {
            role: role.to_string(),
            name,
            value,
            x: at.left,
            y: at.top,
            width: side(at.left, at.right),
            height: side(at.top, at.bottom),
            disabled: of.CachedIsEnabled().is_ok_and(|b| !b.as_bool()),
            focused: of.CachedHasKeyboardFocus().is_ok_and(|b| b.as_bool()),
        }
    }
}

struct Walk {
    walker: IUIAutomationTreeWalker,
    cache: IUIAutomationCacheRequest,
    started: Instant,
    seen: usize,
}

impl Walk {
    fn spent(&self) -> bool {
        self.seen >= MAX_NODES || self.started.elapsed() > READ_LIMIT
    }

    fn tree(&mut self, of: Handle, depth: usize) -> Option<Tree<Handle>> {
        if self.spent() {
            return None;
        }
        self.seen += 1;
        let element = read_one(&of);
        let mut children = Vec::new();
        if depth < MAX_DEPTH {
            // SAFETY: the walker and cache are live; "no more" comes back as an error.
            let mut next = unsafe { self.walker.GetFirstChildElementBuildCache(&of, &self.cache) };
            while let Ok(child) = next {
                if self.spent() {
                    break;
                }
                // SAFETY: as above.
                next = unsafe {
                    self.walker
                        .GetNextSiblingElementBuildCache(&child, &self.cache)
                };
                children.extend(self.tree(child, depth + 1));
            }
        }
        Some(Tree {
            element,
            handle: of,
            children,
        })
    }
}

/// Whether a window is an open menu, which stands apart from the window it belongs to.
fn is_menu(window: HWND) -> bool {
    let mut class = [0u16; 16];
    // SAFETY: the call is given the buffer with its length.
    let len = unsafe { GetClassNameW(window, &mut class) };
    String::from_utf16_lossy(&class[..usize::try_from(len).unwrap_or(0).min(class.len())])
        == "#32768"
}

fn roots() -> Vec<HWND> {
    // SAFETY: questions about window handles.
    unsafe {
        let mut roots: Vec<HWND> = crate::win::top_windows()
            .unwrap_or_default()
            .into_iter()
            .filter(|w| IsWindowVisible(*w).as_bool() && is_menu(*w))
            .collect();
        roots.push(GetForegroundWindow());
        roots.extend(FindWindowW(w!("Shell_TrayWnd"), None).ok());
        roots.retain(|w| !w.is_invalid());
        roots.dedup();
        roots
    }
}

/// The front window, open menus and the taskbar, as a flat list with a handle for each.
pub(crate) fn read() -> Result<Vec<(Element, Handle)>, Fail> {
    let automation = automation()?;
    let cache = request(&automation)?;
    // SAFETY: a getter on the live object.
    let walker = unsafe { automation.ControlViewWalker() }.map_err(no_names)?;
    let mut walk = Walk {
        walker,
        cache,
        started: Instant::now(),
        seen: 0,
    };
    let mut out = Vec::new();
    for window in roots() {
        // SAFETY: a window that closed meanwhile answers with an error and is left out.
        let Ok(root) = (unsafe { automation.ElementFromHandleBuildCache(window, &walk.cache) })
        else {
            continue;
        };
        if let Some(tree) = walk.tree(root, 0) {
            elements::flatten(tree, false, &mut out);
        }
    }
    Ok(out)
}

/// Presses it as an assistive program does, without moving the pointer. `false` when it has no
/// such action (plain text, for one), so its middle is clicked.
pub(crate) fn press(of: &IUIAutomationElement) -> bool {
    // SAFETY: each pattern is asked of the live element; one it lacks answers with an error.
    unsafe {
        if let Ok(p) = of.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) {
            return p.Invoke().is_ok();
        }
        if let Ok(p) = of.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId) {
            return p.Toggle().is_ok();
        }
        if let Ok(p) =
            of.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId)
        {
            return p.Select().is_ok();
        }
        of.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId)
            .is_ok_and(|p| p.Expand().is_ok())
    }
}

/// Replaces what a field holds. `false` when it cannot be set this way, so it is typed over.
pub(crate) fn fill(of: &IUIAutomationElement, text: &str) -> bool {
    // SAFETY: as `press`.
    unsafe {
        of.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            .is_ok_and(|p| {
                p.CurrentIsReadOnly().is_ok_and(|r| !r.as_bool())
                    && p.SetValue(&BSTR::from(text)).is_ok()
            })
    }
}
