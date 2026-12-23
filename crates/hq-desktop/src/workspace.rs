//! The one app window and what it shows. The window holds the Terminals page (always there, with
//! the sidebar) and, on top of everything right of the sidebar, one more page at a time: HQ's web
//! app (Chat, Needs you, Notes) or the control page (This computer). This module decides which
//! views exist and where the covering page sits; the shell (`apps/desktop`) makes the web views.

use crate::window::main_path_allowed;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// The sidebar's width in the Terminals page when nothing was chosen, in logical pixels.
/// `terminals.css` says the same as its fallback for `--side-w`; a test reads both.
pub const SIDEBAR: f64 = 232.0;
/// How narrow the open sidebar may be dragged, and how wide.
pub const SIDEBAR_MIN: f64 = 180.0;
pub const SIDEBAR_MAX: f64 = 420.0;
/// The width of the collapsed sidebar, which keeps only icons. `RAIL` in `sidebar.ts` says the same.
pub const RAIL: f64 = 52.0;
/// The height of the signal bar across the top of the window. `#signal` in `terminals.css` says the same.
pub const SIGNAL: f64 = 48.0;

/// A width the page asked for, made into one the layout can use: the rail, or between the open
/// sidebar's limits. Anything that is not a number is the default.
pub fn clamp_sidebar(width: f64) -> f64 {
    if !width.is_finite() {
        return SIDEBAR;
    }
    if width <= RAIL {
        return RAIL;
    }
    width.clamp(SIDEBAR_MIN, SIDEBAR_MAX).round()
}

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

/// Where the covering page goes in a window of this (logical) size with a sidebar of `side`:
/// everything right of the sidebar. Never negative, so a window dragged very small cannot ask for
/// an impossible box.
pub fn stage(side: f64, width: f64, height: f64) -> Rect {
    Rect {
        x: side.min(width),
        y: SIGNAL.min(height),
        w: (width - side).max(1.0),
        h: (height - SIGNAL).max(1.0),
    }
}

/// The title of the window.
pub const TITLE: &str = "AgentHQ";

/// How often a web view whose page process ended is loaded again: this many times a minute. macOS ends
/// one when memory runs out, which leaves the view blank until something loads it. A page that ends
/// each time it loads must not be loaded for ever.
const REVIVALS: usize = 3;
const REVIVAL_WINDOW: Duration = Duration::from_secs(60);

/// When each web view was last brought back.
#[derive(Debug, Default)]
pub struct Revivals {
    at: HashMap<String, Vec<Instant>>,
}

impl Revivals {
    /// Whether the view called `label` may be loaded again now; counts it when so.
    pub fn allow(&mut self, label: &str, now: Instant) -> bool {
        let times = self.at.entry(label.to_string()).or_default();
        times.retain(|t| now.duration_since(*t) < REVIVAL_WINDOW);
        let may = times.len() < REVIVALS;
        if may {
            times.push(now);
        }
        may
    }
}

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
    fn the_stage_is_what_is_right_of_the_sidebar_and_below_the_signal_bar_and_never_empty() {
        assert_eq!(
            stage(SIDEBAR, 1280.0, 800.0),
            Rect {
                x: SIDEBAR,
                y: SIGNAL,
                w: 1280.0 - SIDEBAR,
                h: 800.0 - SIGNAL
            }
        );
        assert_eq!(stage(RAIL, 1000.0, 600.0).x, RAIL);
        let tiny = stage(SIDEBAR, 100.0, 0.0);
        assert!(tiny.w >= 1.0 && tiny.h >= 1.0 && tiny.x <= 100.0);
    }

    #[test]
    fn the_sidebar_is_as_wide_as_the_page_draws_it() {
        let css = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/desktop/ui/terminals.css"),
        )
        .unwrap();
        assert!(
            css.contains(&format!(
                "#side {{ width: var(--side-w, {}px);",
                SIDEBAR as u32
            )),
            "terminals.css does not make #side {SIDEBAR}px wide by default"
        );
        let ts = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../apps/desktop/ui/src/terminals/sidebar.ts"),
        )
        .unwrap();
        for (name, value) in [
            ("DEFAULT", SIDEBAR),
            ("MIN", SIDEBAR_MIN),
            ("MAX", SIDEBAR_MAX),
            ("RAIL", RAIL),
        ] {
            assert!(
                ts.contains(&format!("export const {name} = {}\n", value as u32)),
                "sidebar.ts does not say {name} = {value}"
            );
        }
    }

    #[test]
    fn a_requested_width_is_the_rail_or_between_the_limits() {
        assert_eq!(clamp_sidebar(f64::NAN), SIDEBAR);
        assert_eq!(clamp_sidebar(-5.0), RAIL);
        assert_eq!(clamp_sidebar(RAIL), RAIL);
        assert_eq!(clamp_sidebar(100.0), SIDEBAR_MIN);
        assert_eq!(clamp_sidebar(300.4), 300.0);
        assert_eq!(clamp_sidebar(9000.0), SIDEBAR_MAX);
    }

    #[test]
    fn every_place_of_the_spine_is_a_view_the_shell_shows() {
        let ts = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../apps/desktop/ui/src/terminals/spine.ts"),
        )
        .unwrap();
        let mut seen = 0;
        for line in ts
            .lines()
            .filter(|l| l.trim_start().starts_with("{ view: '"))
        {
            let view = line.split('\'').nth(1).unwrap();
            seen += 1;
            // `fleet` and `tests` are panels of the Terminals page itself, never asked of the shell.
            if view == "tests" || view == "fleet" {
                continue;
            }
            assert_eq!(
                View::parse(view).map(|v| v.name()).as_deref(),
                Some(view),
                "spine.ts lists {view}, which the shell does not show"
            );
        }
        assert_eq!(seen, 8, "spine.ts lists a different number of places");
    }

    #[test]
    fn a_page_that_ended_is_brought_back_but_not_for_ever() {
        let mut revivals = Revivals::default();
        let start = Instant::now();
        let at = |secs| start + Duration::from_secs(secs);
        assert!(revivals.allow("hq", at(0)));
        assert!(revivals.allow("hq", at(1)));
        assert!(revivals.allow("hq", at(2)));
        assert!(!revivals.allow("hq", at(3)), "it ends each time it loads");
        assert!(revivals.allow("terminals", at(3)), "each view has its own");
        assert!(revivals.allow("hq", at(61)), "a minute later it may again");
    }
}
