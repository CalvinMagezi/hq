//! Who may use what. HQ itself needs no line here: an item the owner put in and left on is for HQ
//! to use. Everybody else (a helper, an outside agent, another device) needs one, or is asked about.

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
    /// An outside agent, by the name the owner knows it by. A permission for one kind of helper on one
    /// computer is kept as this too.
    Agent(String),
    /// All coding helpers together: what holds for a helper with no permission of its own.
    Helpers,
    /// A coding helper that asks. Never kept: see [`Who::kept`].
    #[serde(skip)]
    Helper(String),
    /// Another of the owner's devices.
    Device(String),
}

impl Who {
    /// How a permission for this caller is written down.
    pub(crate) fn kept(self) -> Self {
        match self {
            Who::Helper(n) => Who::Agent(n),
            other => other,
        }
    }
}

impl std::fmt::Display for Who {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Who::Hq => f.write_str("HQ"),
            Who::Owner => f.write_str("the owner"),
            Who::Helpers => f.write_str("coding helpers"),
            Who::Agent(n) | Who::Helper(n) | Who::Device(n) => f.write_str(n),
        }
    }
}

/// How far somebody may go with an item, least first. A program older than a level cannot read the list
/// that holds it, and then lets nobody but HQ and the owner in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    /// The owner shut them out: nothing opens and nobody is asked.
    Off,
    /// Look, change nothing.
    Read,
    /// Also save what stays with the owner.
    Change,
    /// Also send, share and delete, each time with the owner's yes to exactly that.
    Act,
}

impl Access {
    /// Whether this is the owner shutting somebody out.
    pub fn is_off(self) -> bool {
        self == Access::Off
    }
}

/// What the owner said about one caller and one item. It lasts until they change it, or until `until`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Grant {
    pub who: Who,
    pub item: String,
    pub access: Access,
    pub at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<i64>,
}

/// What `grants` say about `who` and `item`: a helper's own line first, then the one for all helpers.
pub fn standing<'a>(grants: &'a [Grant], who: &Who, item: &str, now: i64) -> Option<&'a Grant> {
    let line = |who: &Who| {
        grants
            .iter()
            .find(|g| g.who == *who && g.item == item && g.until.is_none_or(|u| now < u))
    };
    line(&who.clone().kept()).or_else(|| match who {
        Who::Helper(_) => line(&Who::Helpers),
        _ => None,
    })
}
