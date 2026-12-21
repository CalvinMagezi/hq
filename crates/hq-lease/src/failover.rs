//! When a standby phone should take HQ from the hub, and when the hub should hand it over first.
//!
//! One pure function, [`decide`]. It reads what the standby already knows (the hub's last battery
//! report, whether the hub said goodbye, how long the hub has been quiet, what a tie-breaking voter
//! says) and answers with one [`Decision`]. It has no clock and no network, so the whole table is
//! tested here. Acting on a decision (releasing the seat, claiming a term, raising the owner's card)
//! is the caller's job: the proposer already knows how (`Proposer::claim`, `Proposer::take_over`).
//!
//! A reading that is missing is never guessed: a phone that cannot tell its battery is treated as
//! having enough, and a hub whose battery is unknown is treated as healthy. The cost of a wrong
//! guess is a move nobody needed, which the owner can see and undo; the cost of guessing the other
//! way is HQ not moving when the hub dies. The design is `docs/plans/hub-follow-and-failover.md`.

use crate::voter::LEASE_MS;

/// The hub hands over on its own at or below this battery percent, unplugged.
pub const HUB_LOW_PERCENT: u8 = 15;
/// A hub at or below this percent, unplugged, is about to go dark: it says goodbye.
pub const LAST_WORDS_PERCENT: u8 = 5;
/// The standby accepts a hand-over only with at least this much battery, or on a charger.
pub const STANDBY_ENOUGH_PERCENT: u8 = 40;
/// A standby below this percent, unplugged, does not take a seat it could not hold.
pub const STANDBY_TOO_LOW_PERCENT: u8 = 10;
/// How long the hub must be quiet after saying goodbye before the standby claims the seat, so a
/// goodbye that was followed by a normal restart is not taken as a death.
pub const GOODBYE_QUIET_MS: u64 = 10_000;
/// How long a silent hub is waited for when no third voter can say whether it is alive. After
/// this the standby takes over (if the owner allowed it) or asks.
pub const SILENT_ASK_AFTER_MS: u64 = 3 * 60_000;

const _: () = assert!(SILENT_ASK_AFTER_MS > LEASE_MS);

/// A device's battery and charger, the two numbers every rule reads. Either may be unknown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Power {
    pub battery_percent: Option<u8>,
    pub on_charger: Option<bool>,
}

impl Power {
    /// Unplugged and at or below `percent`. False when either reading is missing.
    fn unplugged_at_or_below(self, percent: u8) -> bool {
        matches!(
            (self.battery_percent, self.on_charger),
            (Some(b), Some(false)) if b <= percent
        )
    }

    /// Whether this device can hold HQ for a while: plugged in, or a battery with room.
    fn can_hold(self) -> bool {
        if self.on_charger == Some(true) {
            return true;
        }
        self.battery_percent
            .is_none_or(|b| b >= STANDBY_ENOUGH_PERCENT)
    }

    /// Unplugged and below the floor. False when either reading is missing.
    fn too_low_to_lead(self) -> bool {
        matches!(
            (self.battery_percent, self.on_charger),
            (Some(b), Some(false)) if b < STANDBY_TOO_LOW_PERCENT
        )
    }
}

/// What a third voter (the Mac, else the edge) says about the hub, as far as this standby could
/// ask it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tiebreak {
    /// No third voter is configured or none could be reached. Two phones cannot tell a dead hub
    /// from a broken link between them.
    None,
    /// A third voter reached, and it no longer hears the hub (its lease has lapsed there).
    HubGone,
    /// A third voter reached, and it still hears the hub: the break is on this standby's side.
    HubAlive,
}

/// What the standby knows about the hub.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HubView {
    /// The hub's last battery report, if it ever sent one.
    pub power: Power,
    /// The hub told the standby it was shutting down, or going flat, and released the seat.
    pub said_goodbye: bool,
    /// Milliseconds since the standby last heard the hub (a renewal, a report, any answer). Zero
    /// while the hub answers.
    pub quiet_ms: u64,
}

/// Everything [`decide`] reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Inputs {
    pub hub: HubView,
    /// This standby's own battery and charger.
    pub me: Power,
    pub tiebreak: Tiebreak,
    /// The owner turned on "take over by itself". Off means every move below waits for a tap.
    pub by_itself: bool,
}

/// Why a move is made, for the plain words the owner sees afterwards.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The hub is low on battery and unplugged, and this phone can carry HQ.
    HubLowBattery,
    /// The hub said it was shutting down.
    HubSaidGoodbye,
    /// The hub went silent and a third voter agrees it is gone.
    HubGoneAndVoterAgrees,
    /// The hub went silent for minutes and no third voter could be asked.
    HubSilent,
}

/// Why nothing is done yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitFor {
    /// The hub has been quiet for less than the time it takes to be sure.
    HubQuietShort,
    /// A third voter still hears the hub, so the trouble is on this phone's side.
    HubStillHeard,
    /// This phone is too low on battery to hold a seat.
    MyBatteryLow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Nothing to do.
    Stay,
    /// The hub is alive and should release the seat after a last copy, and this standby claims it.
    /// Nothing is lost.
    HandOver(Why),
    /// The seat is empty or about to be: claim it now.
    TakeOver(Why),
    /// A move is called for, but "take over by itself" is off. Raise the owner's card; the tap is
    /// the existing owner take-over.
    AskOwner(Why),
    /// Not yet, and why.
    Wait(WaitFor),
}

/// The one answer for these inputs.
pub fn decide(i: &Inputs) -> Decision {
    // The hub said goodbye: the seat is released, so the only wait is for a restart to prove itself.
    if i.hub.said_goodbye {
        if i.me.too_low_to_lead() {
            return Decision::Wait(WaitFor::MyBatteryLow);
        }
        if i.hub.quiet_ms < GOODBYE_QUIET_MS {
            return Decision::Wait(WaitFor::HubQuietShort);
        }
        return automatic(i, Decision::TakeOver(Why::HubSaidGoodbye));
    }

    // The hub answers. The only reason to move is a flat battery coming, and only with both phones up.
    if i.hub.quiet_ms < LEASE_MS {
        if i.hub.power.unplugged_at_or_below(HUB_LOW_PERCENT) && i.me.can_hold() {
            return automatic(i, Decision::HandOver(Why::HubLowBattery));
        }
        return Decision::Stay;
    }

    // The hub has been quiet for longer than a lease lasts.
    if i.me.too_low_to_lead() {
        return Decision::Wait(WaitFor::MyBatteryLow);
    }
    match i.tiebreak {
        Tiebreak::HubAlive => Decision::Wait(WaitFor::HubStillHeard),
        Tiebreak::HubGone => automatic(i, Decision::TakeOver(Why::HubGoneAndVoterAgrees)),
        Tiebreak::None if i.hub.quiet_ms < SILENT_ASK_AFTER_MS => {
            Decision::Wait(WaitFor::HubQuietShort)
        }
        Tiebreak::None => automatic(i, Decision::TakeOver(Why::HubSilent)),
    }
}

/// A move that happens by itself only when the owner said so; otherwise it is a question.
fn automatic(i: &Inputs, go: Decision) -> Decision {
    if i.by_itself {
        return go;
    }
    match go {
        Decision::HandOver(why) | Decision::TakeOver(why) => Decision::AskOwner(why),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn power(battery: u8, charging: bool) -> Power {
        Power {
            battery_percent: Some(battery),
            on_charger: Some(charging),
        }
    }

    fn base() -> Inputs {
        Inputs {
            hub: HubView {
                power: power(80, false),
                said_goodbye: false,
                quiet_ms: 0,
            },
            me: power(70, false),
            tiebreak: Tiebreak::None,
            by_itself: true,
        }
    }

    #[test]
    fn a_healthy_hub_stays() {
        assert_eq!(decide(&base()), Decision::Stay);
    }

    #[test]
    fn a_low_unplugged_hub_hands_over_to_a_phone_that_can_carry_it() {
        let mut i = base();
        i.hub.power = power(15, false);
        assert_eq!(decide(&i), Decision::HandOver(Why::HubLowBattery));
    }

    #[test]
    fn a_low_hub_on_a_charger_stays() {
        let mut i = base();
        i.hub.power = power(8, true);
        assert_eq!(decide(&i), Decision::Stay);
    }

    #[test]
    fn a_low_hub_does_not_hand_over_to_a_phone_that_is_no_better() {
        let mut i = base();
        i.hub.power = power(12, false);
        i.me = power(30, false);
        assert_eq!(decide(&i), Decision::Stay);
    }

    #[test]
    fn a_standby_on_a_charger_can_carry_a_hub_at_any_level() {
        let mut i = base();
        i.hub.power = power(9, false);
        i.me = power(12, true);
        assert_eq!(decide(&i), Decision::HandOver(Why::HubLowBattery));
    }

    #[test]
    fn an_unknown_hub_battery_is_never_a_reason() {
        let mut i = base();
        i.hub.power = Power::default();
        assert_eq!(decide(&i), Decision::Stay);
        i.hub.power.battery_percent = Some(3);
        assert_eq!(
            decide(&i),
            Decision::Stay,
            "no charger reading: not guessed"
        );
    }

    #[test]
    fn an_unknown_standby_battery_is_taken_as_enough() {
        let mut i = base();
        i.hub.power = power(10, false);
        i.me = Power::default();
        assert_eq!(decide(&i), Decision::HandOver(Why::HubLowBattery));
    }

    #[test]
    fn goodbye_waits_a_moment_then_takes_over() {
        let mut i = base();
        i.hub.said_goodbye = true;
        i.hub.quiet_ms = 2_000;
        assert_eq!(decide(&i), Decision::Wait(WaitFor::HubQuietShort));
        i.hub.quiet_ms = GOODBYE_QUIET_MS;
        assert_eq!(decide(&i), Decision::TakeOver(Why::HubSaidGoodbye));
    }

    #[test]
    fn goodbye_needs_no_third_voter_and_no_lease_to_lapse() {
        let mut i = base();
        i.hub.said_goodbye = true;
        i.hub.quiet_ms = GOODBYE_QUIET_MS;
        i.tiebreak = Tiebreak::HubAlive;
        assert_eq!(decide(&i), Decision::TakeOver(Why::HubSaidGoodbye));
    }

    #[test]
    fn a_silent_hub_with_an_agreeing_voter_is_taken_over_after_a_lease() {
        let mut i = base();
        i.hub.quiet_ms = LEASE_MS - 1;
        i.tiebreak = Tiebreak::HubGone;
        assert_eq!(decide(&i), Decision::Stay, "a lease has not lapsed yet");
        i.hub.quiet_ms = LEASE_MS;
        assert_eq!(decide(&i), Decision::TakeOver(Why::HubGoneAndVoterAgrees));
    }

    #[test]
    fn a_voter_that_still_hears_the_hub_means_the_break_is_ours() {
        let mut i = base();
        i.hub.quiet_ms = 10 * 60_000;
        i.tiebreak = Tiebreak::HubAlive;
        assert_eq!(decide(&i), Decision::Wait(WaitFor::HubStillHeard));
    }

    #[test]
    fn two_phones_alone_wait_three_minutes_before_calling_the_hub_dead() {
        let mut i = base();
        i.hub.quiet_ms = SILENT_ASK_AFTER_MS - 1;
        assert_eq!(decide(&i), Decision::Wait(WaitFor::HubQuietShort));
        i.hub.quiet_ms = SILENT_ASK_AFTER_MS;
        assert_eq!(decide(&i), Decision::TakeOver(Why::HubSilent));
    }

    #[test]
    fn with_by_itself_off_every_move_is_a_question() {
        let mut i = base();
        i.by_itself = false;
        i.hub.power = power(10, false);
        assert_eq!(decide(&i), Decision::AskOwner(Why::HubLowBattery));
        i.hub.power = power(80, false);
        i.hub.said_goodbye = true;
        i.hub.quiet_ms = GOODBYE_QUIET_MS;
        assert_eq!(decide(&i), Decision::AskOwner(Why::HubSaidGoodbye));
        i.hub.said_goodbye = false;
        i.hub.quiet_ms = SILENT_ASK_AFTER_MS;
        assert_eq!(decide(&i), Decision::AskOwner(Why::HubSilent));
        i.tiebreak = Tiebreak::HubGone;
        assert_eq!(decide(&i), Decision::AskOwner(Why::HubGoneAndVoterAgrees));
    }

    #[test]
    fn a_standby_about_to_die_does_not_take_a_seat() {
        let mut i = base();
        i.me = power(9, false);
        i.hub.quiet_ms = SILENT_ASK_AFTER_MS;
        assert_eq!(decide(&i), Decision::Wait(WaitFor::MyBatteryLow));
        i.hub.said_goodbye = true;
        assert_eq!(decide(&i), Decision::Wait(WaitFor::MyBatteryLow));
        i.me = power(9, true);
        assert_eq!(decide(&i), Decision::TakeOver(Why::HubSaidGoodbye));
    }

    #[test]
    fn a_quiet_hub_with_a_flat_battery_report_is_still_judged_by_the_silence() {
        // Last report said 4%, then nothing and no goodbye: the report does not shorten the wait.
        let mut i = base();
        i.hub.power = power(4, false);
        i.hub.quiet_ms = LEASE_MS;
        assert_eq!(decide(&i), Decision::Wait(WaitFor::HubQuietShort));
    }

    #[test]
    fn thresholds_leave_room_between_them() {
        const {
            assert!(LAST_WORDS_PERCENT < HUB_LOW_PERCENT);
            assert!(HUB_LOW_PERCENT < STANDBY_ENOUGH_PERCENT);
            assert!(STANDBY_TOO_LOW_PERCENT < HUB_LOW_PERCENT);
        }
    }
}
