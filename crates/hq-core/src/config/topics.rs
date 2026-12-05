use serde::{Deserialize, Serialize};

/// Topics: the main chat grouped by subject, with each stretch foldable into a card
/// (`docs/TOPICS_CONTRACT.md`). Off until switched on here or by the owner in the app, and off
/// shows the flat chat exactly as before; nothing is lost either way.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TopicsConfig {
    /// Turns topics on. The owner's own choice in the app (`owner_prefs` `topics.enabled`) counts
    /// too, and either is enough.
    #[serde(default)]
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

    /// Let a model sort loose chat into your topics, and offer a new topic when six or more
    /// messages clearly form one (`meta.fold_offer`, always your tap). The messages and the names
    /// of topics HQ may mention go to the provider `context_fold.model` uses. Off until you turn it
    /// on, because its mistakes are not measured yet.
    #[serde(default)]
    pub classify: bool,

    /// Quiet days before a topic settles back into the chat (R5; read-only until then).
    #[serde(default = "default_settle_after_days")]
    pub settle_after_days: u32,

    /// Work out which topic each of your messages is about, on this device with no model
    /// (`docs/plans/topic-context-switching.md`). `shadow` only writes down what it would have
    /// chosen, to be checked against what you do, and shows nothing to HQ. `card` also gives HQ a
    /// short note of links for the topic you are on. Needs Topics on.
    #[serde(default)]
    pub route: TopicRoute,
}

/// What the topic router does with each owner message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TopicRoute {
    #[default]
    Off,
    Shadow,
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
            enabled: false,
            fold_after_minutes: default_fold_after_minutes(),
            summaries: default_summaries(),
            classify: false,
            settle_after_days: default_settle_after_days(),
            route: TopicRoute::Off,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_off_by_default_and_an_empty_block_changes_nothing() {
        let d = TopicsConfig::default();
        assert!(!d.enabled);
        assert_eq!((d.fold_after_minutes, d.settle_after_days), (60, 7));
        let parsed: TopicsConfig = serde_yaml::from_str("{}").unwrap();
        assert!(!parsed.enabled);
        assert!(parsed.summaries && !parsed.classify);
        assert_eq!(parsed.fold_after_minutes, 60);
        assert_eq!(parsed.route, TopicRoute::Off);
        let routed: TopicsConfig = serde_yaml::from_str("route: shadow").unwrap();
        assert_eq!(routed.route, TopicRoute::Shadow);
        let on: TopicsConfig = serde_yaml::from_str("enabled: true").unwrap();
        assert!(on.enabled && on.settle_after_days == 7);
    }
}
