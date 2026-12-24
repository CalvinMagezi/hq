use serde::{Deserialize, Serialize};

/// How a long chat thread keeps its history (`docs/plans/context-fold.md`).
///
/// A thread's newest messages go to the model as they are (the tail). When the tail grows past
/// twice its target, its oldest part is summarized into one fold block, kept beside the original
/// messages, and sent instead of them from then on. Earlier blocks are never rewritten, so what
/// the model sees grows only at the end and old detail is summarized once, not once per round.
///
/// On by default. Off, a thread sends only its newest messages, as before.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContextFoldConfig {
    #[serde(default = "default_enabled")]
    pub enabled: bool,

    /// The tail a fold leaves behind, in estimated tokens. A fold runs once the tail passes
    /// twice this, or twice `tail_messages`.
    #[serde(default = "default_tail_tokens")]
    pub tail_tokens: usize,

    /// The tail a fold leaves behind, in messages.
    #[serde(default = "default_tail_messages")]
    pub tail_messages: usize,

    /// When a thread's fold blocks together pass this many estimated tokens, the oldest of them
    /// are distilled into one block.
    #[serde(default = "default_blocks_budget_tokens")]
    pub blocks_budget_tokens: usize,

    /// The model (or alias) that writes fold summaries. A cheap one is enough.
    #[serde(default = "default_model")]
    pub model: String,

    /// Keep the system prompt the same from turn to turn: what changes every message (recent
    /// memories, matching concept pages) and the list of deferred tools (which differs between a
    /// typed turn and one HQ started) go in a note just before the message instead, so a
    /// provider's prompt cache can reuse the system prompt and the history behind it. Off by
    /// default: measured on a real vault whose memories stayed put, the note costs more cache
    /// writes per turn than the old layout loses (`docs/plans/context-fold.md`, phase 0). A young
    /// vault, or a chat that helpers drive, changes the front far more often.
    #[serde(default)]
    pub stable_prompt: bool,

    /// Keep the declared tools the same through a reply: a tool HQ looks up mid-reply is described
    /// in the answer to that look-up and run through one tool that is always there (`call_tool`),
    /// instead of being added to the list in front of the chat. A provider's prompt cache then
    /// keeps the whole chat when a tool is loaded. Off by default: not every model handles the
    /// extra step equally well, so try it on yours.
    #[serde(default)]
    pub stable_tools: bool,

    /// Let a fold use the owner's topics: label messages with their `#tag` so a block's summary
    /// keeps a section per subject, and keep the newest stretch of the topic in front as it was
    /// said, up to half a tail more than the target. On by default; off, a fold goes by age and
    /// size only.
    #[serde(default = "default_topic_aware")]
    pub topic_aware: bool,

    /// Give the model a `drop_tool_output` tool, so in a long turn it can drop a stale tool result
    /// from its context (the full text stays readable with `tool_output_read`). On by default;
    /// off, the tool is not offered.
    #[serde(default = "default_drop_tool_output")]
    pub drop_tool_output: bool,
}

fn default_drop_tool_output() -> bool {
    true
}

fn default_topic_aware() -> bool {
    true
}

fn default_enabled() -> bool {
    true
}

fn default_tail_tokens() -> usize {
    6_000
}

fn default_tail_messages() -> usize {
    16
}

fn default_blocks_budget_tokens() -> usize {
    6_000
}

fn default_model() -> String {
    "bulk".to_string()
}

impl Default for ContextFoldConfig {
    fn default() -> Self {
        Self {
            enabled: default_enabled(),
            tail_tokens: default_tail_tokens(),
            tail_messages: default_tail_messages(),
            blocks_budget_tokens: default_blocks_budget_tokens(),
            model: default_model(),
            stable_prompt: false,
            stable_tools: false,
            topic_aware: default_topic_aware(),
            drop_tool_output: default_drop_tool_output(),
        }
    }
}

impl ContextFoldConfig {
    /// The tail target in messages, never below 4 so a fold always leaves a real exchange.
    pub fn target_messages(&self) -> usize {
        self.tail_messages.max(4)
    }

    /// The tail target in tokens, never below 1,000.
    pub fn target_tokens(&self) -> usize {
        self.tail_tokens.max(1_000)
    }

    /// The fold-block budget in tokens, never below 1,000.
    pub fn blocks_budget(&self) -> usize {
        self.blocks_budget_tokens.max(1_000)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_hold_when_the_section_is_empty() {
        let cfg: ContextFoldConfig = serde_yaml::from_str("{}").unwrap();
        assert!(cfg.enabled);
        assert_eq!(cfg.target_messages(), 16);
        assert_eq!(cfg.model, "bulk");
    }

    #[test]
    fn tiny_values_are_raised_to_a_floor() {
        let cfg = ContextFoldConfig {
            tail_messages: 0,
            tail_tokens: 1,
            blocks_budget_tokens: 0,
            ..Default::default()
        };
        assert_eq!(cfg.target_messages(), 4);
        assert_eq!(cfg.target_tokens(), 1_000);
        assert_eq!(cfg.blocks_budget(), 1_000);
    }
}
