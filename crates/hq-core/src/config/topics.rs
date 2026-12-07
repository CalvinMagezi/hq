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
    /// (`docs/plans/topic-context-switching.md`). `shadow` only writes down what it would have
    /// chosen, to be checked against what you do, and shows nothing to HQ. `card` also gives HQ a
    /// short note of links for the topic you are on. Needs Topics on. `card` is the default: HQ gets the
    /// short note when the router is sure, and the plain topic list when it is not. `shadow` and
    /// `off` turn it down.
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

/// Takes the topics keys that equal their default out of a config about to be saved, so a saved
/// `config.yaml` carries only what the owner changed. Without this the first save (setup, the
/// Settings card, `config_edit`) wrote every key at its value of that day, and a default that
/// later changed never reached a machine that had saved once. Done here and not with
/// `skip_serializing_if`, because the in-memory config is also read as JSON by key
/// (`config_edit`), where a skipped default would read as missing.
pub(super) fn drop_default_values(doc: &mut serde_yaml::Value) {
    use serde_yaml::Value;
    let Ok(Value::Mapping(defaults)) = serde_yaml::to_value(TopicsConfig::default()) else {
        return;
    };
    let Some(block) = doc.get_mut("topics").and_then(Value::as_mapping_mut) else {
        return;
    };
    block.retain(|k, v| defaults.get(k) != Some(v));
    if block.is_empty()
        && let Some(root) = doc.as_mapping_mut()
    {
        root.remove("topics");
    }
}

/// Drops a `topics:` block that is only the old defaults frozen into the file. Before the default
/// turned on, every save wrote `enabled: false` and `classify: false` beside `route: off`; that
/// block is not a choice, and it kept Topics, the tidy-up and the router off on a machine that had
/// ever saved its config. The owner's own switch (`owner_prefs`) is a choice and is never touched.
/// Text that is not that block comes back unchanged.
pub(super) fn without_frozen_old_defaults(text: &str) -> std::borrow::Cow<'_, str> {
    use serde_yaml::Value;
    let Ok(mut doc) = serde_yaml::from_str::<Value>(text) else {
        return text.into();
    };
    let Some(block) = doc.get_mut("topics").and_then(Value::as_mapping_mut) else {
        return text.into();
    };
    let is = |k: &str, v: Value| block.get(k) == Some(&v);
    let frozen = is("enabled", Value::Bool(false))
        && is("classify", Value::Bool(false))
        && block
            .get("route")
            .is_none_or(|r| r == &Value::String("off".into()));
    if !frozen {
        return text.into();
    }
    for k in ["enabled", "classify", "route"] {
        block.remove(k);
    }
    match serde_yaml::to_string(&doc) {
        Ok(s) => s.into(),
        Err(_) => text.into(),
    }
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
        let routed: TopicsConfig = serde_yaml::from_str("route: shadow").unwrap();
        assert_eq!(routed.route, TopicRoute::Shadow);
        assert_eq!(routed.settle_after_days, 7);
    }

    #[test]
    fn a_saved_file_holds_only_what_the_owner_changed() {
        let dropped = |c: &TopicsConfig| {
            let mut doc = serde_yaml::to_value(serde_yaml::Mapping::from_iter([(
                "topics".into(),
                serde_yaml::to_value(c).unwrap(),
            )]))
            .unwrap();
            drop_default_values(&mut doc);
            doc
        };
        let all_default = dropped(&TopicsConfig::default());
        assert!(all_default.get("topics").is_none(), "{all_default:?}");
        let one = dropped(&TopicsConfig {
            fold_after_minutes: 30,
            ..TopicsConfig::default()
        });
        assert_eq!(
            serde_yaml::to_string(&one).unwrap().trim(),
            "topics:\n  fold_after_minutes: 30"
        );
        let off = dropped(&TopicsConfig {
            enabled: false,
            route: TopicRoute::Off,
            ..TopicsConfig::default()
        });
        let back: TopicsConfig = serde_yaml::from_value(off["topics"].clone()).unwrap();
        assert!(!back.enabled);
        assert_eq!(back.route, TopicRoute::Off);
    }

    #[test]
    fn an_old_frozen_default_block_is_dropped_but_a_real_choice_is_kept() {
        let frozen = "vault_path: /v\ntopics:\n  enabled: false\n  classify: false\n  route: off\n  fold_after_minutes: 45\n";
        let cleaned = without_frozen_old_defaults(frozen);
        #[derive(serde::Deserialize)]
        struct File {
            #[serde(default)]
            topics: TopicsConfig,
        }
        let cfg = serde_yaml::from_str::<File>(&cleaned).unwrap().topics;
        assert!(cfg.enabled && cfg.classify);
        assert_eq!(cfg.route, TopicRoute::Card);
        assert_eq!(cfg.fold_after_minutes, 45, "a value the owner set stays");
        assert!(cleaned.contains("vault_path"));

        // Only classify is off, or the router was set on purpose: not the frozen block.
        for keep in [
            "topics:\n  enabled: false\n  classify: true\n",
            "topics:\n  enabled: false\n  classify: false\n  route: card\n",
            "topics:\n  enabled: true\n  classify: false\n",
            "vault_path: /v\n",
        ] {
            assert_eq!(without_frozen_old_defaults(keep), keep);
        }
    }
}
