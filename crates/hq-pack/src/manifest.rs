//! The manifest as written in `pack.yaml`. Every struct refuses unknown keys.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

macro_rules! tokens {
    ($($name:ident),* $(,)?) => {
        /// Brand colors, each `#RRGGBB`. An unset token takes the mode's stock value.
        #[derive(Debug, Clone, Default, Deserialize)]
        #[serde(deny_unknown_fields)]
        pub struct Tokens {
            $(pub $name: Option<String>,)*
        }

        /// Every token name, in table order.
        pub const TOKEN_NAMES: &[&str] = &[$(stringify!($name)),*];

        impl Tokens {
            /// Each token with what the pack set, in table order.
            pub fn entries(&self) -> Vec<(&'static str, Option<&str>)> {
                vec![$((stringify!($name), self.$name.as_deref())),*]
            }
        }
    };
}

tokens!(
    surface_000,
    surface_100,
    surface_200,
    ink,
    ink_muted,
    line,
    hairline,
    accent,
    on_accent,
    link,
    danger,
    danger_hover,
    on_danger,
    warn,
    mark_ground,
);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Dark,
    Light,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Brand {
    pub app_name: Option<String>,
    #[serde(default)]
    pub mode: Mode,
    #[serde(default)]
    pub tokens: Tokens,
}

/// One replacement sentence, or a map of plural forms (`one`, `other`, ...).
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum StringOverride {
    Sentence(String),
    Plural(BTreeMap<String, String>),
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToolSelection {
    pub categories: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkillSelection {
    pub builtin: Vec<String>,
}

/// The ids of the web's Get started steps (`apps/hq-web/src/lib/getStarted.ts`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FirstRunStep {
    Phone,
    Chat,
    Notifications,
}

impl FirstRunStep {
    pub fn parse(id: &str) -> Option<Self> {
        match id {
            "phone" => Some(Self::Phone),
            "chat" => Some(Self::Chat),
            "notifications" => Some(Self::Notifications),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub schema: u32,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub brand: Brand,
    #[serde(default)]
    pub strings: BTreeMap<String, StringOverride>,
    #[serde(default)]
    pub tools: Option<ToolSelection>,
    #[serde(default)]
    pub skills: Option<SkillSelection>,
    #[serde(default)]
    pub defaults: BTreeMap<String, serde_yaml::Value>,
    /// Kept as text here so an unknown id gets its own problem, not a parser message.
    #[serde(default)]
    pub first_run: Option<Vec<String>>,
}
