use serde::{Deserialize, Serialize};

/// A live spoken talk (docs/LIVE_TALK.md). The quick model that answers in one is on the owner's
/// own computer. Only the owner, on their own screen, lets a provider's model take its place while
/// no computer lends one: the chat cannot change these.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct TalkConfig {
    /// While no computer lends its model, a talk's words go to a model HQ's chat already uses.
    /// Words only, never sound.
    #[serde(default)]
    pub cloud: bool,
    /// Which one: the name of an entry in `backends:`. Empty: the one the chat asks first. Without
    /// a `backends:` chain, the name of a model, and empty is the quick one.
    #[serde(default)]
    pub cloud_model: String,
}
