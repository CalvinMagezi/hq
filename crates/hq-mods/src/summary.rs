//! What a mod does, as sentences. This is what the owner reads before saying yes, on a chat card or
//! in the window, so it names every effect and leaves nothing to the file.

use crate::key::Key;
use crate::model::{Action, Mod, PanelPlace, Where};

/// One sentence per effect, in the order the file gives them. Call it on a mod that passed
/// [`crate::check`]; on one that did not, it still says what it can and never panics.
pub fn summary(m: &Mod) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(t) = &m.theme {
        let mut parts = vec![
            format!("background {}", t.background),
            format!("text {}", t.foreground),
            format!("accent {}", t.accent),
        ];
        if let Some(s) = &t.sidebar {
            parts.push(format!("sidebar {s}"));
        }
        if t.ansi.is_some() {
            parts.push("its own 16 terminal colors".into());
        }
        out.push(format!(
            "Changes the window's colors: {}.",
            parts.join(", ")
        ));
        if let Some(size) = t.font_size {
            out.push(format!("Sets the terminal font size to {size}."));
        }
    }
    for a in &m.actions {
        out.push(action_sentence(a));
    }
    for p in &m.panels {
        let place = match p.place {
            PanelPlace::Sidebar => "sidebar",
            PanelPlace::Status => "status line",
        };
        out.push(format!(
            "Adds a {place} panel \"{}\". HQ fills it in; it shows nothing until then.",
            p.title
        ));
    }
    if !m.actions.is_empty() {
        out.push(
            "Nothing runs by itself: a command runs only when you press its button or key.".into(),
        );
    }
    out
}

fn action_sentence(a: &Action) -> String {
    let key = a
        .key
        .as_deref()
        .map(|k| match Key::parse(k) {
            Ok(k) => format!(" ({k})"),
            Err(_) => String::new(),
        })
        .unwrap_or_default();
    let place = match a.place {
        Where::NewTab => format!("in a new tab in {}", a.folder),
        Where::NewSpace => format!("in a new space for {}", a.folder),
        Where::ThisPane => "in the terminal you are looking at".to_string(),
    };
    // The command goes last, after a colon, so no words of ours can follow it and blur where it ends.
    format!(
        "Adds the button \"{}\"{key}. When you press it, it types this {place}: {}",
        a.label, a.run
    )
}

/// Whether a changed mod must be agreed to again. A new or changed action does (a command, folder,
/// place or key that the owner has not seen); colors, names and panels do not, since none of them
/// can run anything.
pub fn needs_new_consent(old: &Mod, new: &Mod) -> bool {
    new.actions.iter().any(|a| !old.actions.contains(a))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    const EVENING: &str = r##"{
      "schema": 1, "id": "evening", "name": "Evening",
      "theme": { "background": "#1b1612", "foreground": "#eadfcf", "accent": "#d79a55",
                 "sidebar": "#141110", "font_size": 15 },
      "actions": [ { "id": "tests", "label": "Run hq tests", "key": "cmd+shift+u",
                     "folder": "~/code/hq", "run": "cargo nextest run -p hq-tools" } ],
      "panels": [ { "id": "today", "title": "Today" } ]
    }"##;

    #[test]
    fn names_every_effect() {
        let m = parse(EVENING.as_bytes()).unwrap();
        let s = summary(&m);
        assert_eq!(
            s,
            vec![
                "Changes the window's colors: background #1b1612, text #eadfcf, accent #d79a55, sidebar #141110.",
                "Sets the terminal font size to 15.",
                "Adds the button \"Run hq tests\" (Shift Cmd U). When you press it, it types this in a new tab in ~/code/hq: cargo nextest run -p hq-tools",
                "Adds a sidebar panel \"Today\". HQ fills it in; it shows nothing until then.",
                "Nothing runs by itself: a command runs only when you press its button or key.",
            ]
        );
    }

    #[test]
    fn only_an_action_change_asks_again() {
        let old = parse(EVENING.as_bytes()).unwrap();
        let mut new = old.clone();
        new.name = "Late".into();
        new.theme.as_mut().unwrap().font_size = Some(16);
        new.panels.clear();
        assert!(!needs_new_consent(&old, &new));
        new.actions[0].run = "cargo nextest run".into();
        assert!(needs_new_consent(&old, &new));
        let mut fewer = old.clone();
        fewer.actions.clear();
        assert!(!needs_new_consent(&old, &fewer));
    }
}
