use serde::{Deserialize, Serialize};

/// Topics: the main chat grouped by subject, with each stretch foldable into a card
/// (`docs/TOPICS_CONTRACT.md`). On unless the owner switches it off here or in the app (the
/// owner's own answer wins over this file), and off shows the flat chat exactly as before; nothing
/// is lost either way.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TopicsConfig {
    /// Turns topics on. An answer the owner gave in the app (`owner_prefs` `topics.enabled`, on or
    /// off) wins over this key.
    #[serde(default = "default_enabled")]
    pub enabled: bool,

    /// Minutes with nothing from the owner on any device before quiet topics fold by themselves.
    /// Messages the owner has not seen are never folded.
    #[serde(default = "default_fold_after_minutes")]
    pub fold_after_minutes: u32,

    /// Let a model write each quiet topic's running summary (its card line, its page, and the line
    /// HQ sees in the topic index). The messages go to the provider that `context_fold.model`
    /// uses, as a chat fold already does. Off keeps every topic summary-free.
    #[serde(default = "default_summaries")]
    pub summaries: bool,

    /// Tidy the chat while you are away: a model files loose chat you have read under your topics
    /// and makes a new topic (folded out of the way, with Undo) when six or more messages clearly
    /// form one. It only works on messages you have seen, never deletes, and says what it did in
    /// one line. The messages and the names of topics HQ may mention go to the provider
    /// `context_fold.model` uses, as chat folds already do. Off keeps the chat as you left it.
    #[serde(default = "default_classify")]
    pub classify: bool,

    /// Most sorting calls to the model in any 24 hours, so a long chat is read over a few nights
    /// and a bug can never run up a bill.
    #[serde(default = "default_classify_calls")]
    pub classify_calls_per_day: u32,

    /// Most summary calls to the model in any 24 hours.
    #[serde(default = "default_summary_calls")]
    pub summary_calls_per_day: u32,

    /// Quiet days before a topic settles back into the chat (R5; read-only until then).
    #[serde(default = "default_settle_after_days")]
    pub settle_after_days: u32,

    /// Work out which topic each of your messages is about, on this device with no model
    /// (`docs/plans/topic-context-switching.md`). `card` (the default) gives HQ a short note of
    /// links for the topic you are on when the router is sure, and the plain topic list when it
    /// is not. `shadow` only writes down what it would have chosen, to be checked against what
    /// you do, and shows nothing to HQ. `off` does neither. Needs Topics on.
    #[serde(default)]
    pub route: TopicRoute,
}

/// What the topic router does with each owner message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TopicRoute {
    Off,
    Shadow,
    #[default]
    Card,
}

impl TopicRoute {
    pub fn as_str(self) -> &'static str {
        match self {
            TopicRoute::Off => "off",
            TopicRoute::Shadow => "shadow",
            TopicRoute::Card => "card",
        }
    }
}

fn default_enabled() -> bool {
    true
}

fn default_classify() -> bool {
    true
}

fn default_classify_calls() -> u32 {
    12
}

fn default_summary_calls() -> u32 {
    24
}

fn default_fold_after_minutes() -> u32 {
    60
}

fn default_summaries() -> bool {
    true
}

fn default_settle_after_days() -> u32 {
    7
}

impl Default for TopicsConfig {
    fn default() -> Self {
        Self {
            enabled: default_enabled(),
            fold_after_minutes: default_fold_after_minutes(),
            summaries: default_summaries(),
            classify: default_classify(),
            classify_calls_per_day: default_classify_calls(),
            summary_calls_per_day: default_summary_calls(),
            settle_after_days: default_settle_after_days(),
            route: TopicRoute::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_on_by_default_and_an_empty_block_changes_nothing() {
        let d = TopicsConfig::default();
        assert!(d.enabled && d.classify);
        assert_eq!(
            (d.classify_calls_per_day, d.summary_calls_per_day),
            (12, 24)
        );
        assert_eq!((d.fold_after_minutes, d.settle_after_days), (60, 7));
        let parsed: TopicsConfig = serde_yaml::from_str("{}").unwrap();
        assert!(parsed.enabled);
        assert!(parsed.summaries && parsed.classify);
        let off: TopicsConfig = serde_yaml::from_str("{enabled: false, classify: false}").unwrap();
        assert!(!off.enabled && !off.classify);
        assert_eq!(parsed.fold_after_minutes, 60);
        assert_eq!(parsed.route, TopicRoute::Card);
        let off_route: TopicsConfig = serde_yaml::from_str("route: off").unwrap();
        assert_eq!(off_route.route, TopicRoute::Off);
        let routed: TopicsConfig = serde_yaml::from_str("route: shadow").unwrap();
        assert_eq!(routed.route, TopicRoute::Shadow);
        assert_eq!(routed.settle_after_days, 7);
    }
}
