//! Reading a mod file and checking it. Collects every problem it can find.

use std::collections::BTreeSet;

use crate::key::Key;
use crate::looks::{contrast, is_hidden, parse_hex};
use crate::model::{Mod, Theme};
use crate::{MAX_BYTES, SCHEMA};

const MAX_ID: usize = 40;
const MAX_NAME: usize = 40;
const MAX_ABOUT: usize = 160;
const MAX_LABEL: usize = 30;
const MAX_RUN: usize = 500;
const MAX_FOLDER: usize = 300;
pub(crate) const MAX_ACTIONS: usize = 12;
pub(crate) const MAX_PANELS: usize = 4;
const FONT_SIZES: std::ops::RangeInclusive<u8> = 10..=24;
/// Text on its background, and things that only need to be seen (accent, cursor) on theirs.
const TEXT_CONTRAST: f64 = 4.5;
const MARK_CONTRAST: f64 = 3.0;

/// Everything wrong with a mod, in words the owner can read. Values from the mod are never echoed
/// except ids, which the checker has already limited, and JSON parser messages, which are cut short.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum Problem {
    #[error("the file is {0} bytes, over the 32 KB a mod may be")]
    TooLarge(usize),
    #[error("the file is not UTF-8 text")]
    NotUtf8,
    #[error("the file is not a mod: {0}")]
    NotJson(String),
    #[error("schema {0} is not one this HQ reads (it reads 1)")]
    Schema(u32),
    #[error("{field} {why}")]
    Field { field: String, why: &'static str },
    #[error("{fg} on {bg} has contrast {ratio}, below {min}")]
    Contrast {
        fg: &'static str,
        bg: &'static str,
        ratio: String,
        min: &'static str,
    },
    #[error("two {what} use the id {id}")]
    DuplicateId { what: &'static str, id: String },
    #[error("two actions use the key {0}")]
    DuplicateKey(String),
    #[error("more than {max} {what}")]
    TooMany { what: &'static str, max: usize },
    #[error("the mod changes nothing: it has no theme, actions or panels")]
    Empty,
}

/// Reads and checks a mod file. Returns the mod only when there is nothing wrong with it.
pub fn parse(bytes: &[u8]) -> Result<Mod, Vec<Problem>> {
    if bytes.len() > MAX_BYTES {
        return Err(vec![Problem::TooLarge(bytes.len())]);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| vec![Problem::NotUtf8])?;
    let parsed: Mod = serde_json::from_str(text).map_err(|e| {
        let mut msg = e.to_string();
        if msg.chars().count() > 160 {
            msg = msg.chars().take(160).collect::<String>() + "…";
        }
        vec![Problem::NotJson(
            msg.chars().filter(|c| !is_hidden(*c)).collect(),
        )]
    })?;
    let problems = check(&parsed);
    if problems.is_empty() {
        Ok(parsed)
    } else {
        Err(problems)
    }
}

/// Every problem with a mod that has already been read.
pub fn check(m: &Mod) -> Vec<Problem> {
    let mut out = Vec::new();
    if m.schema != SCHEMA {
        out.push(Problem::Schema(m.schema));
    }
    id(&mut out, "id", &m.id);
    text(&mut out, "name", &m.name, MAX_NAME);
    if let Some(about) = &m.about {
        text(&mut out, "about", about, MAX_ABOUT);
    }
    if m.theme.is_none() && m.actions.is_empty() && m.panels.is_empty() {
        out.push(Problem::Empty);
    }
    if let Some(theme) = &m.theme {
        check_theme(&mut out, theme);
    }

    if m.actions.len() > MAX_ACTIONS {
        out.push(Problem::TooMany {
            what: "actions",
            max: MAX_ACTIONS,
        });
    }
    let (mut ids, mut keys) = (BTreeSet::new(), BTreeSet::new());
    for (i, a) in m.actions.iter().enumerate() {
        let at = |f: &str| format!("actions[{i}].{f}");
        id(&mut out, &at("id"), &a.id);
        if !ids.insert(a.id.as_str()) {
            out.push(Problem::DuplicateId {
                what: "actions",
                id: a.id.clone(),
            });
        }
        text(&mut out, &at("label"), &a.label, MAX_LABEL);
        text(&mut out, &at("run"), &a.run, MAX_RUN);
        folder(&mut out, &at("folder"), &a.folder);
        if let Some(k) = &a.key {
            match Key::parse(k) {
                Ok(key) => {
                    if !keys.insert(key.accelerator()) {
                        out.push(Problem::DuplicateKey(key.to_string()));
                    }
                }
                Err(why) => out.push(Problem::Field {
                    field: at("key"),
                    why,
                }),
            }
        }
    }

    if m.panels.len() > MAX_PANELS {
        out.push(Problem::TooMany {
            what: "panels",
            max: MAX_PANELS,
        });
    }
    let mut ids = BTreeSet::new();
    for (i, p) in m.panels.iter().enumerate() {
        id(&mut out, &format!("panels[{i}].id"), &p.id);
        if !ids.insert(p.id.as_str()) {
            out.push(Problem::DuplicateId {
                what: "panels",
                id: p.id.clone(),
            });
        }
        text(&mut out, &format!("panels[{i}].title"), &p.title, MAX_LABEL);
    }
    out
}

fn check_theme(out: &mut Vec<Problem>, t: &Theme) {
    let mut color = |field: &str, value: &str| -> Option<[u8; 3]> {
        let c = parse_hex(value);
        if c.is_none() {
            out.push(Problem::Field {
                field: format!("theme.{field}"),
                why: "is not a #RRGGBB color",
            });
        }
        c
    };
    let bg = color("background", &t.background);
    let fg = color("foreground", &t.foreground);
    let accent = color("accent", &t.accent);
    let sidebar = t.sidebar.as_deref().and_then(|v| color("sidebar", v));
    let cursor = t.cursor.as_deref().and_then(|v| color("cursor", v));
    if let Some(v) = &t.selection {
        color("selection", v);
    }
    if let Some(ansi) = &t.ansi {
        if ansi.len() == 16 {
            for (i, v) in ansi.iter().enumerate() {
                color(&format!("ansi[{i}]"), v);
            }
        } else {
            out.push(Problem::Field {
                field: "theme.ansi".into(),
                why: "is not 16 colors",
            });
        }
    }
    if let Some(size) = t.font_size
        && !FONT_SIZES.contains(&size)
    {
        out.push(Problem::Field {
            field: "theme.font_size".into(),
            why: "is not 10 to 24",
        });
    }

    let mut pair = |fg_name, f: Option<[u8; 3]>, bg_name, b: Option<[u8; 3]>, min: f64, min_s| {
        if let (Some(f), Some(b)) = (f, b) {
            let ratio = contrast(f, b);
            if ratio < min {
                out.push(Problem::Contrast {
                    fg: fg_name,
                    bg: bg_name,
                    ratio: format!("{ratio:.1}"),
                    min: min_s,
                });
            }
        }
    };
    pair("foreground", fg, "background", bg, TEXT_CONTRAST, "4.5");
    pair("foreground", fg, "sidebar", sidebar, TEXT_CONTRAST, "4.5");
    pair("accent", accent, "background", bg, MARK_CONTRAST, "3.0");
    pair("cursor", cursor, "background", bg, MARK_CONTRAST, "3.0");
}

fn id(out: &mut Vec<Problem>, field: &str, v: &str) {
    let ok = !v.is_empty()
        && v.len() <= MAX_ID
        && !v.starts_with('-')
        && v.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if !ok {
        out.push(Problem::Field {
            field: field.into(),
            why: "is not a-z, 0-9 and - (up to 40, not starting with -)",
        });
    }
}

fn text(out: &mut Vec<Problem>, field: &str, v: &str, max: usize) {
    let why = if v.chars().all(|c| c.is_whitespace() || is_hidden(c)) {
        Some("is empty")
    } else if v.chars().count() > max {
        Some("is too long")
    } else if v.chars().any(is_hidden) {
        // Also stops a direction mark that would make a command read differently on the card.
        Some("has a control or invisible character")
    } else {
        None
    };
    if let Some(why) = why {
        out.push(Problem::Field {
            field: field.into(),
            why,
        });
    }
}

fn folder(out: &mut Vec<Problem>, field: &str, v: &str) {
    let len = out.len();
    text(out, field, v, MAX_FOLDER);
    if out.len() > len {
        return;
    }
    let why = if v != "~" && !v.starts_with("~/") {
        Some("is not ~ or a folder under it")
    } else if v.split('/').any(|seg| seg == "..") {
        Some("climbs out with ..")
    } else {
        None
    };
    if let Some(why) = why {
        out.push(Problem::Field {
            field: field.into(),
            why,
        });
    }
}
