//! The piece of macOS the app uses directly: an open panel to choose the `hq` program. What it may
//! do is decided in `hq-desktop` (`chooser`); this file only shows it. The app posts no system
//! notice: the owner hears from HQ, not from helpers (`docs/WEB_PUSH.md`, "What notifies you").

use objc2::MainThreadMarker;
use objc2_app_kit::{NSModalResponseOK, NSOpenPanel};
use objc2_foundation::NSString;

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
