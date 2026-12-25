//! Settings in chat: the cards HQ can put under a reply when the owner asks to change something
//! (`docs/SETTINGS_CARDS.md`).
//!
//! This module is only the vocabulary. Which cards exist, and the typed shape the apps draw. The
//! tool that asks for one (`hq_tools::settings_show`) and the routes that read and change the
//! value (`hq-web`, `settings_cards_api`) both use it, so a card cannot be named in one place and
//! unknown in the other.
//!
//! The rules the shapes enforce:
//!
//! - The model names a card by id and nothing else. It sends no label, option, value or link: the
//!   server builds every row from HQ's own state, so a card cannot offer a choice HQ did not.
//! - Nothing here holds a key or a token. A setting that is a secret is entered in Settings, never
//!   in a chat.
//! - A tap is the owner's approval. It asks for exactly one row to take exactly one value, and may
//!   carry what the card believed the value was (`expect`), so an old card cannot overwrite a
//!   newer choice.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Most cards one reply may show. A reply that asks for more keeps the first ones.
pub const MAX_PER_REPLY: usize = 3;

/// Where a card reads and writes its value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Home {
    /// HQ's own state: config or the owner's preferences. The server describes and changes it.
    Server,
    /// A card the app draws itself (the calendar a phone reads, a pad to sign on). The server only
    /// names it: there is no card route for it.
    Device,
}

/// A card HQ can show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Card {
    /// Which model every chat runs on.
    Model,
    /// The weekly notes and nudges HQ sends on its own, one switch each.
    Switches,
    /// What HQ remembers and how it brings it up.
    Memory,
    /// Topics: on or off, the router and how long a quiet topic waits.
    Topics,
    /// Which kinds of update reach the phone, and a pause.
    Notifications,
    /// The morning, midday and evening briefs: which are on and when they come.
    Briefs,
    /// Spending limits, lowered only: raising one is done on the Spending page.
    Spending,
    /// Which calendar HQ saves events to. The phone holds it, so the phone draws and writes it.
    Calendar,
    /// The signature HQ puts on forms: a pad to draw it on. The app draws the card and saves
    /// through the signature routes, so the model never sends or sees it.
    Signature,
}

impl Card {
    /// Every card, in the order the "what can I change?" list gives them.
    pub const ALL: &'static [Card] = &[
        Card::Model,
        Card::Switches,
        Card::Memory,
        Card::Topics,
        Card::Notifications,
        Card::Briefs,
        Card::Spending,
        Card::Calendar,
        Card::Signature,
    ];

    /// The id the tool, the routes and the apps use.
    pub fn id(self) -> &'static str {
        match self {
            Card::Model => "model",
            Card::Switches => "switches",
            Card::Memory => "memory",
            Card::Topics => "topics",
            Card::Notifications => "notifications",
            Card::Briefs => "briefs",
            Card::Spending => "spending",
            Card::Calendar => "calendar",
            Card::Signature => "signature",
        }
    }

    /// The card with this id, if there is one.
    pub fn from_id(id: &str) -> Option<Card> {
        let id = id.trim();
        Card::ALL.iter().copied().find(|c| c.id() == id)
    }

    /// The card's heading.
    pub fn title(self) -> &'static str {
        match self {
            Card::Model => "Model",
            Card::Switches => "Weekly notes and nudges",
            Card::Memory => "Memory",
            Card::Topics => "Topics",
            Card::Notifications => "Notifications",
            Card::Briefs => "Daily briefs",
            Card::Spending => "Spending limits",
            Card::Calendar => "Calendar",
            Card::Signature => "Your signature",
        }
    }

    /// What the card changes, in a few words, for the list.
    pub fn what(self) -> &'static str {
        match self {
            Card::Model => "the model every chat runs on",
            Card::Switches => "the weekly digests, tips and nudges HQ sends by itself",
            Card::Memory => {
                "what HQ saves about you, the standing rules it suggests (\"show my rules\") and how it brings it up"
            }
            Card::Topics => "topics on or off, and how long a quiet topic waits",
            Card::Notifications => "which kinds of update reach your phone, and a pause",
            Card::Briefs => "which of the morning, midday and evening briefs come, and when",
            Card::Spending => {
                "a spending limit, lower only (raising one is done on the Spending page)"
            }
            Card::Calendar => "the calendar on your phone that HQ saves events to",
            Card::Signature => "the signature HQ puts on forms you ask it to sign",
        }
    }

    /// Where the card's value lives.
    pub fn home(self) -> Home {
        match self {
            Card::Model
            | Card::Switches
            | Card::Memory
            | Card::Topics
            | Card::Notifications
            | Card::Briefs
            | Card::Spending => Home::Server,
            Card::Calendar | Card::Signature => Home::Device,
        }
    }

    /// The Settings page that holds everything the card cannot show, as a `hq://settings/<name>`
    /// link. Every card has one, so a card is never a dead end.
    pub fn more_link(self) -> &'static str {
        match self {
            Card::Model => "hq://settings/keys",
            Card::Switches => "hq://settings/suggests",
            Card::Memory => "hq://settings/memory",
            Card::Topics => "hq://settings/topics",
            Card::Notifications => "hq://settings/notifications",
            Card::Briefs => "hq://settings/suggests",
            Card::Spending => "hq://settings/spending",
            Card::Calendar => "hq://settings/calendar",
            Card::Signature => "hq://settings/suggests",
        }
    }
}

/// One choice of a [`Control::Choice`] row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Choice {
    /// What a tap sends back.
    pub value: String,
    pub label: String,
}

/// How a row is drawn and what it accepts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Control {
    /// On or off. The value is a JSON bool.
    Switch,
    /// One of a short list. The value is the chosen option's `value`.
    Choice { options: Vec<Choice> },
    /// A whole number in a range, moved by `step`. The value is a JSON number.
    Stepper {
        min: i64,
        max: i64,
        step: i64,
        unit: String,
    },
}

/// One setting on a card.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Row {
    /// What a tap names. Unique on its card.
    pub key: String,
    pub label: String,
    /// One quiet line under the label, when it helps.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub control: Control,
    /// The value in force right now, read when the card was built.
    pub value: Value,
}

/// A card as the apps draw it: read fresh from HQ's state every time it is asked for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CardView {
    pub id: String,
    pub title: String,
    pub rows: Vec<Row>,
    /// A line the card needs to say (a list that is out of date, a switch HQ cannot flip here).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// The Settings page for everything the card does not show.
    pub more: String,
}

/// What a tap asks for.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Change {
    pub key: String,
    pub value: Value,
    /// What the card believed the row's value was. When it no longer is, nothing is changed and the
    /// card is shown again with the current value. Absent on a first tap.
    #[serde(default)]
    pub expect: Option<Value>,
}

/// What it takes to put a change back: the same row, the old value, and the new one as `expect`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Undo {
    pub key: String,
    pub value: Value,
    pub expect: Value,
}

/// The answer to a change that was made.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Applied {
    /// The card again, with the new value in it.
    pub card: CardView,
    /// The one line the card collapses to once the change is made.
    pub summary: String,
    /// Absent when there is nothing to put back (the value was already that).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub undo: Option<Undo>,
}

impl CardView {
    /// The row named `key`.
    pub fn row(&self, key: &str) -> Option<&Row> {
        self.rows.iter().find(|r| r.key == key)
    }
}

impl Control {
    /// Whether `value` is something this control accepts. A choice accepts only one of its own
    /// options, a stepper only a number in its range on its step.
    pub fn accepts(&self, value: &Value) -> bool {
        match self {
            Control::Switch => value.is_boolean(),
            Control::Choice { options } => value
                .as_str()
                .is_some_and(|v| options.iter().any(|o| o.value == v)),
            // `step` is only how far one tap moves; any whole number in the range is a value.
            Control::Stepper { min, max, .. } => {
                value.as_i64().is_some_and(|n| (*min..=*max).contains(&n))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ids_round_trip_and_are_unique() {
        let mut seen = std::collections::HashSet::new();
        for c in Card::ALL {
            assert!(seen.insert(c.id()), "duplicate {}", c.id());
            assert_eq!(Card::from_id(c.id()), Some(*c));
            assert!(!c.title().is_empty() && !c.what().is_empty());
            assert!(c.more_link().starts_with("hq://settings/"), "{}", c.id());
        }
        assert_eq!(Card::from_id(" model "), Some(Card::Model));
        assert_eq!(Card::Calendar.home(), Home::Device);
        assert_eq!(Card::from_id("everything"), None);
        assert_eq!(Card::from_id(""), None);
    }

    #[test]
    fn a_control_accepts_only_what_it_offers() {
        assert!(Control::Switch.accepts(&json!(true)));
        assert!(!Control::Switch.accepts(&json!("true")));
        let choice = Control::Choice {
            options: vec![Choice {
                value: "a".into(),
                label: "A".into(),
            }],
        };
        assert!(choice.accepts(&json!("a")));
        assert!(!choice.accepts(&json!("b")));
        assert!(!choice.accepts(&json!(1)));
        let stepper = Control::Stepper {
            min: 10,
            max: 100,
            step: 10,
            unit: "minutes".into(),
        };
        assert!(stepper.accepts(&json!(30)));
        assert!(
            stepper.accepts(&json!(35)),
            "a step is a tap's size, not a grid"
        );
        assert!(!stepper.accepts(&json!(110)));
        assert!(!stepper.accepts(&json!(0)));
        assert!(!stepper.accepts(&json!(30.5)));
    }

    #[test]
    fn a_card_serializes_with_a_tagged_control() {
        let view = CardView {
            id: "model".into(),
            title: "Model".into(),
            rows: vec![Row {
                key: "k".into(),
                label: "L".into(),
                detail: None,
                control: Control::Switch,
                value: json!(true),
            }],
            note: None,
            more: "hq://settings/keys".into(),
        };
        let v = serde_json::to_value(&view).unwrap();
        assert_eq!(v["rows"][0]["control"]["type"], "switch");
        assert!(v.get("note").is_none());
        assert!(v["rows"][0].get("detail").is_none());
    }
}
