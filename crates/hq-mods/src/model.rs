//! The mod file, schema 1. Unknown keys are refused at every level.

use serde::{Deserialize, Serialize};

/// One desktop mod.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mod {
    pub schema: u32,
    /// `a-z`, `0-9` and `-`, up to 40. Also the file name.
    pub id: String,
    /// What the owner sees, up to 40 characters.
    pub name: String,
    /// One line on what it is for, up to 160 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme: Option<Theme>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<Action>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub panels: Vec<Panel>,
}

/// Colors as `#RRGGBB`, and the terminal font size in points.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Theme {
    pub background: String,
    pub foreground: String,
    pub accent: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidebar: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection: Option<String>,
    /// The 16 terminal colors, black to bright white, when given at all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ansi: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<u8>,
}

/// A button, and optionally a key, that types one command into one of the owner's terminals. It
/// runs only when the owner presses it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Action {
    pub id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// `~` or a path under it.
    pub folder: String,
    /// The command line, typed as if the owner typed it, followed by Return.
    pub run: String,
    #[serde(rename = "in", default)]
    pub place: Where,
}

/// Where an action's command is typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Where {
    /// A new terminal tab in the space for the action's folder (made when there is none).
    #[default]
    NewTab,
    /// A new space for the action's folder.
    NewSpace,
    /// The terminal the owner is looking at.
    ThisPane,
}

/// A titled box whose content HQ fills in. Schema 1 holds no content source of its own.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Panel {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub place: PanelPlace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelPlace {
    #[default]
    Sidebar,
    Status,
}
