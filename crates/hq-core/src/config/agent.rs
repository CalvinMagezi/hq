use super::default_true;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentConfig {
    /// Agent name (used in heartbeat, traces)
    #[serde(default = "default_agent_name")]
    pub name: String,

    /// Append a short `[meter]` line after each tool step (step number, estimated context
    /// tokens, run credits if known, elapsed minutes) when the loop will call the model again.
    /// Append-only, never saved to chat history or shown to the person. On by default.
    #[serde(default = "default_true")]
    pub context_meter: bool,

    /// Give the chat a `read_script` tool: a short sandboxed script that makes several reads and
    /// returns only what it needs, so a chain of reads costs one model call. It can call only
    /// search, list and read tools, under the same rules as a direct call. On by default.
    #[serde(default = "default_true")]
    pub read_script: bool,
}

fn default_agent_name() -> String {
    hostname::get()
        .ok()
        .and_then(|h| h.into_string().ok())
        .unwrap_or_else(|| "hq-agent".to_string())
}

impl Default for AgentConfig {
    fn default() -> Self {
        Self {
            name: default_agent_name(),
            context_meter: true,
            read_script: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonConfig {
    /// Where note vectors come from. `local` needs no network once its model is on disk.
    #[serde(default)]
    pub embedding_provider: EmbeddingProvider,

    /// How a chat turn becomes a memory: `local` (the default) asks no model and sends nothing
    /// out, `llm` asks one model call per turn, which sees the owner's words.
    #[serde(default)]
    pub memory_extraction: MemoryExtraction,

    /// Whether HQ periodically sends the owner's saved notes (up to 30 at a time) to a model so it
    /// can write a short summary of what they add up to. Off by default: saved notes are the most
    /// personal thing HQ holds, and nothing else needs this to work. The owner's choice in
    /// Settings (`memory.consolidation`) wins over this key. `dream.enabled: false` still stops it.
    #[serde(default)]
    pub memory_consolidation: bool,

    /// How what HQ remembers reaches a chat. See [`MemoryRecall`]. Reads nothing outside this
    /// device and calls no model.
    #[serde(default)]
    pub memory_recall: MemoryRecall,

    /// Look in the vault for each message the owner types, and show the model up to three note
    /// sections that strongly match. Done on this device; no model chooses them.
    #[serde(default = "default_true")]
    pub vault_lookup: bool,

    /// A weekly inbox item bringing up one saved note that matches open tasks. No model is used.
    #[serde(default = "default_true")]
    pub collection_tip: bool,

    /// Keep HQ's identity note (`_system/IDENTITY.md`) current: rebuild what HQ can do and is doing
    /// every few hours and put one inbox item a week saying what changed. No model is used.
    #[serde(default = "default_true")]
    pub identity_note: bool,

    /// Ask Google a few times a day whether it still takes each sign-in, so an ended one is told
    /// before it is needed. Nothing in the account is read.
    #[serde(default = "default_true")]
    pub google_sign_in_check: bool,

    /// Summarise links the owner shares into a note. Page text goes to the configured model.
    #[serde(default = "default_true")]
    pub link_capture: bool,

    /// A weekly inbox digest of recurring tool failures. Reads local telemetry only.
    #[serde(default = "default_true")]
    pub tool_failure_digest: bool,

    /// A weekly inbox digest of how HQ was used: capabilities, corrections, return visits.
    /// Reads local chat and tool records only.
    #[serde(default = "default_true")]
    pub adoption_digest: bool,

    /// A daily vault note, `HQ/Scorecard.md`, of counts that say whether HQ is getting better:
    /// cache share, helper prompts that reached the owner, stale Needs you items and more.
    /// Counts only, read from local records; never chat text, never a model, nothing sent.
    #[serde(default = "default_true")]
    pub scorecard: bool,

    /// A weekly run of the vault score (`hq vault score`), only where a question sheet is kept
    /// under `Exports/Vault-Score/`, and on a phone only while it charges and is not hot.
    #[serde(default = "default_true")]
    pub vault_score: bool,

    /// An hourly look at the pull requests of the repositories HQ may work in, to record which
    /// task each belongs to and show the ones nobody claimed. Reads GitHub only.
    #[serde(default = "default_true")]
    pub outside_work: bool,

    /// A weekly inbox item when there is no backup or the newest one is more than two days old.
    /// Looks at the backup folder only; says nothing while a recent backup exists.
    #[serde(default = "default_true")]
    pub backup_digest: bool,

    /// A weekly inbox reminder to review finance rows and import new messages, only for a person
    /// who has a ledger. Reads counts from the ledger; never a message, and never a model.
    #[serde(default = "default_true")]
    pub finance_nudge: bool,

    /// Offers, once, to set up the free coding helpers on a connected computer that has none
    /// (`docs/HELPER_SETUP.md`). One inbox item; nothing is installed until the owner approves it.
    #[serde(default = "default_true")]
    pub helper_setup_offer: bool,

    /// A daily tidy that moves stale helper requests out of Needs you (restorable for 30 days).
    #[serde(default = "default_true")]
    pub inbox_tidy: bool,

    /// One inbox card a day with the next step of each focus lane (`hq focus`). Silent when there
    /// are no lanes or nothing to say.
    #[serde(default = "default_true")]
    pub daily_brief: bool,

    /// Fires the reminders the owner set (`hq reminders`, the `remind_*` tools). No model is involved.
    #[serde(default = "default_true")]
    pub reminders: bool,

    /// Every few hours, check the notes for links that reach nothing, duplicates and unreadable
    /// properties, and keep the result for the Notes screen and `hq doctor`. Reads notes on this
    /// device only: no model, no network, and it changes no note.
    #[serde(default = "default_true")]
    pub vault_health: bool,

    /// After each notes check, fix the links HQ is certain about (a link whose folder is out of
    /// date, a note that was renamed, a second block of properties) without asking. Off until
    /// the owner allows it, and it switches itself off again if its fixes keep being undone.
    /// Every run saves the original notes first and can be undone. Changes notes on this device
    /// only: no model, no network.
    #[serde(default)]
    pub vault_auto_fix: bool,
}

/// How chat turns are turned into memories.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MemoryExtraction {
    /// One model call per turn writes the summary, names, topics and importance. The turn text
    /// goes to the configured model provider, so this is opt-in.
    Llm,
    /// No model: the owner's own sentences as the summary, recurring names, tags borrowed from
    /// the nearest tagged notes (with the local embedder), and a salience-based importance.
    /// Scored by `crates/hq-memory/tests/extraction_eval.rs`.
    #[default]
    Local,
}

/// How what HQ remembers reaches a chat.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MemoryRecall {
    /// Chats still get the most important memories, as before. In the background HQ also works
    /// out which memories fit each message and writes down what it would have brought up (counts
    /// and ids only, never your words) so the choice can be checked before it is switched on.
    #[default]
    Shadow,
    /// Each message brings up only the memories that fit it, and nothing when none do.
    Query,
    /// Chats get the most important memories whatever was said, as before. Nothing is worked out.
    Recent,
    /// Memories HQ learned from chats are not brought up at all. `MEMORY.md` still is.
    Off,
}

/// The source of note embeddings.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EmbeddingProvider {
    /// A small static model on this machine, downloaded once and checked against pinned hashes.
    /// The default because note text then never leaves the device.
    #[default]
    Local,
    /// OpenRouter when an API key is configured, Ollama on this machine otherwise. Note text
    /// goes to that provider, so an owner has to ask for it.
    Remote,
}

impl Default for DaemonConfig {
    fn default() -> Self {
        Self {
            embedding_provider: EmbeddingProvider::default(),
            memory_extraction: MemoryExtraction::default(),
            memory_consolidation: false,
            memory_recall: MemoryRecall::default(),
            vault_lookup: true,
            collection_tip: true,
            identity_note: true,
            google_sign_in_check: true,
            link_capture: true,
            tool_failure_digest: true,
            adoption_digest: true,
            scorecard: true,
            vault_score: true,
            outside_work: true,
            backup_digest: true,
            finance_nudge: true,
            helper_setup_offer: true,
            inbox_tidy: true,
            daily_brief: true,
            reminders: true,
            vault_health: true,
            vault_auto_fix: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_config_context_meter_defaults_on_and_can_be_disabled() {
        let default_cfg = AgentConfig::default();
        assert!(default_cfg.context_meter);

        let from_empty: AgentConfig = serde_yaml::from_str("{}").unwrap();
        assert!(from_empty.context_meter);

        let disabled: AgentConfig = serde_yaml::from_str("context_meter: false\n").unwrap();
        assert!(!disabled.context_meter);
    }
}
