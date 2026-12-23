//! The pieces of macOS the app uses directly. An open panel to choose the `hq` program: what it may
//! do is decided in `hq-desktop` (`chooser`); this file only shows it. And which program had the
//! keyboard before the desk bar took it, so it can be given back. The app posts no notice
//! for an HQ helper (the owner hears from HQ, `docs/WEB_PUSH.md`, "What notifies you"); the notices
//! for the owner's own terminals are `notify.rs`.

use objc2::{MainThreadMarker, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationOptions, NSModalResponseOK, NSOpenPanel,
    NSRunningApplication, NSWorkspace,
};
use objc2_foundation::{NSObjectProtocol, NSString};
use std::sync::atomic::{AtomicI32, Ordering};

/// The process that was in front when the desk bar came up; 0 when that was this app, or none.
static BEFORE: AtomicI32 = AtomicI32::new(0);

/// Notes the program in front now. Only its process number is kept, and only until the bar goes.
pub fn remember_app_in_front() {
    let own = std::process::id() as i32;
    let front = NSWorkspace::sharedWorkspace()
        .frontmostApplication()
        .map_or(0, |a| a.processIdentifier());
    BEFORE.store(if front == own { 0 } else { front }, Ordering::SeqCst);
}

/// Brings that program to the front again. Does nothing when it was this app or has since quit.
pub fn return_to_app_before() {
    let pid = BEFORE.swap(0, Ordering::SeqCst);
    let Some(mtm) = MainThreadMarker::new().filter(|_| pid > 0) else {
        return;
    };
    let Some(before) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid) else {
        return;
    };
    // From macOS 14 the app in front has to say that it gives way.
    let own = NSApplication::sharedApplication(mtm);
    if own.respondsToSelector(sel!(yieldActivationToApplication:)) {
        own.yieldActivationToApplication(&before);
    }
    before.activateWithOptions(NSApplicationActivationOptions::empty());
}

/// Shows the open panel and returns the file chosen, if any. Must run on the main thread.
pub fn choose_file(mtm: MainThreadMarker) -> Option<std::path::PathBuf> {
    let panel = NSOpenPanel::openPanel(mtm);
    panel.setCanChooseFiles(true);
    panel.setCanChooseDirectories(false);
    panel.setAllowsMultipleSelection(false);
    panel.setMessage(Some(&NSString::from_str("Choose the hq program")));
    if panel.runModal() != NSModalResponseOK {
        return None;
    }
    let url = panel.URL()?;
    url.path().map(|p| std::path::PathBuf::from(p.to_string()))
}
