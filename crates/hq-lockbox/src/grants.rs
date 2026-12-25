//! Who may use what. HQ itself needs no line here: an item the owner put in and left on is for HQ
//! to use. Everybody else (a helper, an outside agent, another device) needs one.

use serde::{Deserialize, Serialize};

/// Who is asking. Set by HQ's own code from what it knows about the caller, never from what a
/// model says about itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Who {
    /// HQ in the owner's own chat, and work that chat started.
    Hq,
    /// The owner, at a terminal or in Settings.
    Owner,
    /// A coding helper or outside agent, by the name the owner knows it by.
    Agent(String),
    /// Another of the owner's devices.
    Device(String),
}

impl std::fmt::Display for Who {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Who::Hq => f.write_str("HQ"),
            Who::Owner => f.write_str("the owner"),
            Who::Agent(n) | Who::Device(n) => f.write_str(n),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    Read,
    Change,
}

/// One permission. It lasts until the owner takes it back, or until `until`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Grant {
    pub who: Who,
    pub item: String,
    pub access: Access,
    pub at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<i64>,
}

impl Grant {
    pub fn covers(&self, who: &Who, item: &str, access: Access, now: i64) -> bool {
        self.who == *who
            && self.item == item
            && self.access >= access
            && self.until.is_none_or(|u| now < u)
    }
}
