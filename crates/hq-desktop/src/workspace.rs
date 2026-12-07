//! The one app window and what it shows. The window holds the Terminals page (always there, with
//! the sidebar) and, on top of everything right of the sidebar, one more page at a time: HQ's web
//! app (Chat, Needs you, Notes) or the control page (This computer). This module decides which
//! views exist and where the covering page sits; the shell (`apps/desktop`) makes the web views.

use crate::window::main_path_allowed;

/// The sidebar's width in the Terminals page, in logical pixels. `#side` in `terminals.css` says
/// the same; a test reads both.
pub const SIDEBAR: f64 = 232.0;

/// What the stage (the part right of the sidebar) shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum View {
    /// The tabs and panes of the person's terminals.
    Terminals,
    /// The control page: pairing, helpers, settings of this computer.
    Hub,
    /// A page of HQ's web app, by path.
    Web(String),
}

impl View {
    /// `terminals`, `hub`, or `web:/chat`. Anything else, and any web path the app does not allow
    /// a card or a link to open, is refused.
    pub fn parse(text: &str) -> Option<View> {
        match text {
            "terminals" => Some(View::Terminals),
            "hub" => Some(View::Hub),
            _ => {
                let path = text.strip_prefix("web:")?;
                main_path_allowed(path).map(View::Web)
            }
        }
    }

    /// The text `parse` reads back; also what the page is told when the view changes.
    pub fn name(&self) -> String {
        match self {
            View::Terminals => "terminals".to_string(),
            View::Hub => "hub".to_string(),
            View::Web(path) => format!("web:{path}"),
        }
    }
}

/// A box in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// Where the covering page goes in a window of this (logical) size: everything right of the
/// sidebar. Never negative, so a window dragged very small cannot ask for an impossible box.
pub fn stage(width: f64, height: f64) -> Rect {
    Rect {
        x: SIDEBAR.min(width),
        y: 0.0,
        w: (width - SIDEBAR).max(1.0),
        h: height.max(1.0),
    }
}

/// The title of the window.
pub const TITLE: &str = "AgentHQ";

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn a_view_reads_back_as_it_was_named() {
        for text in ["terminals", "hub", "web:/chat", "web:/inbox/abc-1", "web:/"] {
            assert_eq!(View::parse(text).unwrap().name(), text);
        }
    }

    #[test]
    fn only_views_and_pages_the_app_knows_are_accepted() {
        for text in [
            "",
            "Terminals",
            "web:",
            "web:chat",
            "web:/admin",
            "web:/chat?x=1",
            "web:/../etc",
            "web:http://example.com/",
            "hub ",
        ] {
            assert_eq!(View::parse(text), None, "{text:?}");
        }
    }

    #[test]
    fn the_stage_is_what_is_right_of_the_sidebar_and_never_empty() {
        assert_eq!(
            stage(1280.0, 800.0),
            Rect {
                x: SIDEBAR,
                y: 0.0,
                w: 1280.0 - SIDEBAR,
                h: 800.0
            }
        );
        let tiny = stage(100.0, 0.0);
        assert!(tiny.w >= 1.0 && tiny.h >= 1.0 && tiny.x <= 100.0);
    }

    #[test]
    fn the_sidebar_is_as_wide_as_the_page_draws_it() {
        let css = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/desktop/ui/terminals.css"),
        )
        .unwrap();
        assert!(
            css.contains(&format!("#side {{ width: {}px;", SIDEBAR as u32)),
            "terminals.css does not make #side {SIDEBAR}px wide"
        );
    }
}
