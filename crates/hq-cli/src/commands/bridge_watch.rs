//! Watching the hub while this phone shows its HQ (`docs/plans/hub-follow-and-failover.md`, slice 7).
//!
//! While `follow_request` has a hub open, a task asks it `hub-state` every [`EVERY`] and keeps three
//! things: when it last answered, its last battery and charger, and whether it said goodbye. Those,
//! with this phone's own battery, go to `hq_lease::failover::decide`. When the answer is that a move
//! is called for, the app is told once (`hub_advice`) in plain words and the owner taps; when it
//! goes back to nothing, the app is told that too. Nothing here moves HQ.
//!
//! No third voter is asked yet (`Tiebreak::None`), and "take over by itself" is not offered, so a
//! silent hub is only ever a question after [`hq_lease::failover::SILENT_ASK_AFTER_MS`]. The lease
//! loop that would add the Mac or the edge as tie-breakers is `docs/techdebt/hub-lease-not-started.md`.

use super::Control;
use hq_bridge::{
    LinkNow,
    state::{State, fetch_state},
};
use hq_lease::failover::{Decision, HubView, Inputs, Power, Tiebreak, Why, decide};
use serde_json::json;
use std::sync::{Arc, Weak};
use std::time::Duration;

/// How often the hub is asked how it is.
const EVERY: Duration = Duration::from_secs(20);
/// The first look comes sooner, so the app can say how it is connected while the screen is still new.
const FIRST: Duration = Duration::from_secs(3);

/// What the owner is advised to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Move {
    /// The hub is up and low: move HQ here with the planned move.
    HandOver,
    /// The hub is off, flat or gone: make this phone the HQ.
    TakeOver,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Advice {
    pub go: Move,
    pub why: Why,
}

impl Advice {
    fn from(decision: Decision) -> Option<Self> {
        match decision {
            Decision::HandOver(why) => Some(Self {
                go: Move::HandOver,
                why,
            }),
            Decision::TakeOver(why) => Some(Self {
                go: Move::TakeOver,
                why,
            }),
            // Asking the owner is the only way a move comes up unless they turned on "by itself".
            Decision::AskOwner(why) => Some(Self {
                go: if why == Why::HubLowBattery {
                    Move::HandOver
                } else {
                    Move::TakeOver
                },
                why,
            }),
            Decision::Stay | Decision::Wait(_) => None,
        }
    }

    fn words(self, quiet_minutes: u64) -> String {
        match self.why {
            Why::HubLowBattery => "The other phone's battery is low and it is not charging. Move HQ to this phone before it goes flat.".into(),
            Why::HubSaidGoodbye => "The other phone said it is shutting down. Make this phone the HQ.".into(),
            Why::HubGoneAndVoterAgrees | Why::HubSilent => format!(
                "The other phone has not answered for {quiet_minutes} minutes. If it is off or flat, make this phone the HQ."
            ),
        }
    }

    fn why_key(self) -> &'static str {
        match self.why {
            Why::HubLowBattery => "hub_low_battery",
            Why::HubSaidGoodbye => "hub_said_goodbye",
            Why::HubGoneAndVoterAgrees => "hub_gone",
            Why::HubSilent => "hub_silent",
        }
    }
}

/// What this phone knows about the hub, and what it last told the app.
pub(super) struct Watcher {
    last_heard_ms: u64,
    power: Power,
    said_goodbye: bool,
    shown: Option<Advice>,
}

impl Watcher {
    /// `now_ms` counts as the last time the hub answered: a grant was just handed over.
    pub(super) fn new(now_ms: u64) -> Self {
        Self {
            last_heard_ms: now_ms,
            power: Power::default(),
            said_goodbye: false,
            shown: None,
        }
    }

    pub(super) fn heard(&mut self, now_ms: u64, hub: State) {
        self.last_heard_ms = now_ms;
        self.power = Power {
            battery_percent: hub.battery_percent,
            on_charger: hub.on_charger,
        };
        self.said_goodbye = hub.goodbye;
    }

    /// The advice to give, when it differs from what the app was last told: `Some(None)` clears it.
    pub(super) fn look(&mut self, now_ms: u64, me: Power) -> Option<Option<(Advice, u64)>> {
        let quiet_ms = now_ms.saturating_sub(self.last_heard_ms);
        let advice = Advice::from(decide(&Inputs {
            hub: HubView {
                power: self.power,
                said_goodbye: self.said_goodbye,
                quiet_ms,
            },
            me,
            tiebreak: Tiebreak::None,
            by_itself: false,
        }));
        if advice == self.shown {
            return None;
        }
        self.shown = advice;
        Some(advice.map(|a| (a, quiet_ms / 60_000)))
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// This phone's own battery from the file the app writes.
fn own_power() -> Power {
    let me = crate::commands::bridge::own_state();
    Power {
        battery_percent: me.battery_percent,
        on_charger: me.on_charger,
    }
}

impl Control {
    /// Starts watching `peer`, in place of any watch already running.
    pub(super) fn start_hub_watch(self: &Arc<Self>, peer: String) {
        let weak = Arc::downgrade(self);
        let task = tokio::spawn(run(weak, peer));
        if let Some(old) = self.slots.lock().unwrap().watch.replace(task) {
            old.abort();
        }
    }
}

async fn run(control: Weak<Control>, peer: String) {
    let mut watcher = Watcher::new(now_ms());
    let mut pause = FIRST;
    loop {
        tokio::time::sleep(pause).await;
        pause = EVERY;
        let Some(c) = control.upgrade() else { return };
        let link = c.slots.lock().unwrap().link.clone();
        if let Some(link) = link {
            c.emit(link_event(&link.now())).await;
        }
        if let Ok(hub) = fetch_state(&c.bridge, &peer).await {
            watcher.heard(now_ms(), hub);
        }
        let Some(change) = watcher.look(now_ms(), own_power()) else {
            continue;
        };
        let event = match change {
            Some((a, minutes)) => json!({
                "event": "hub_advice",
                "move": match a.go { Move::HandOver => "hand_over", Move::TakeOver => "take_over" },
                "why": a.why_key(),
                "text": a.words(minutes),
            }),
            None => json!({"event": "hub_advice", "move": "none"}),
        };
        c.emit(event).await;
    }
}

/// `follow_link`: how the shown HQ is reached, in the words `ping` uses.
fn link_event(link: &LinkNow) -> serde_json::Value {
    let path = match (link.direct, link.rtt_ms) {
        (true, _) => "direct",
        (false, Some(_)) => "relay",
        (false, None) => "none",
    };
    json!({
        "event": "follow_link",
        "path": path,
        "relay": link.relay,
        "rtt_ms": link.rtt_ms,
        "heard_secs": link.heard_secs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_lease::failover::SILENT_ASK_AFTER_MS;

    fn hub(battery: Option<u8>, charger: Option<bool>, goodbye: bool) -> State {
        State {
            v: 1,
            battery_percent: battery,
            on_charger: charger,
            goodbye,
        }
    }

    fn me() -> Power {
        Power {
            battery_percent: Some(80),
            on_charger: Some(true),
        }
    }

    #[test]
    fn the_link_is_told_as_a_path_or_none() {
        let mut link = LinkNow::default();
        assert_eq!(link_event(&link)["path"], "none");
        link.rtt_ms = Some(340);
        link.relay = Some("relay.example.com".into());
        assert_eq!(link_event(&link)["path"], "relay");
        assert_eq!(link_event(&link)["relay"], "relay.example.com");
        link.direct = true;
        link.relay = None;
        assert_eq!(link_event(&link)["path"], "direct");
    }

    #[test]
    fn a_healthy_hub_says_nothing() {
        let mut w = Watcher::new(0);
        w.heard(20_000, hub(Some(70), Some(false), false));
        assert_eq!(w.look(20_000, me()), None);
    }

    #[test]
    fn a_low_hub_is_advised_once_and_cleared_when_it_charges() {
        let mut w = Watcher::new(0);
        w.heard(20_000, hub(Some(12), Some(false), false));
        let (a, _) = w.look(20_000, me()).unwrap().unwrap();
        assert_eq!(a.go, Move::HandOver);
        assert_eq!(a.why, Why::HubLowBattery);
        // The same state again is not repeated to the app.
        w.heard(40_000, hub(Some(11), Some(false), false));
        assert_eq!(w.look(40_000, me()), None);
        w.heard(60_000, hub(Some(14), Some(true), false));
        assert_eq!(w.look(60_000, me()), Some(None));
    }

    #[test]
    fn a_goodbye_waits_ten_seconds_then_asks_to_take_over() {
        let mut w = Watcher::new(0);
        w.heard(1_000, hub(Some(4), Some(false), true));
        assert_eq!(w.look(5_000, me()), None);
        let (a, _) = w.look(20_000, me()).unwrap().unwrap();
        assert_eq!((a.go, a.why), (Move::TakeOver, Why::HubSaidGoodbye));
    }

    #[test]
    fn a_silent_hub_is_only_a_question_after_three_minutes() {
        let mut w = Watcher::new(0);
        w.heard(1_000, hub(Some(60), Some(false), false));
        assert_eq!(w.look(1_000 + SILENT_ASK_AFTER_MS - 1, me()), None);
        let (a, minutes) = w
            .look(1_000 + SILENT_ASK_AFTER_MS + 20_000, me())
            .unwrap()
            .unwrap();
        assert_eq!((a.go, a.why), (Move::TakeOver, Why::HubSilent));
        assert_eq!(minutes, 3);
        assert!(a.words(minutes).contains("3 minutes"));
        // It answers again: the question is withdrawn.
        w.heard(400_000, hub(Some(60), Some(false), false));
        assert_eq!(w.look(400_000, me()), Some(None));
    }

    #[test]
    fn a_flat_phone_does_not_advise_taking_a_seat_it_cannot_hold() {
        let mut w = Watcher::new(0);
        let flat = Power {
            battery_percent: Some(6),
            on_charger: Some(false),
        };
        assert_eq!(w.look(SILENT_ASK_AFTER_MS + 1_000, flat), None);
    }
}
