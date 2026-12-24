//! Night readiness and the gate dwell line: two plain reads that answer "can I leave HQ running
//! tonight" before bed and "what held my work while I slept" in the morning.
//!
//! This is the pure half. The daemon-side readers (`hq_tools::night`, `hq_db::gate_dwell`) gather
//! plain facts; everything below turns facts into fixed sentences. No database, no clock, no model,
//! no network. A host name is the owner's own label for a computer and is clipped to one short
//! line; nothing here ever carries text from a task, a page or a model.
//!
//! Design: `research/always-on-agents-for-hq-2026-12-18.md` (slices 1 and 5), `docs/BRIEFS.md`.

use serde::Serialize;

/// The minute of the day (owner-local) a night run should still be covered at: 07:00.
pub const MORNING_MINUTE: i64 = 7 * 60;
/// Longest a computer's name runs in a line, in characters.
const MAX_NAME: usize = 40;
/// Waits shorter than this are not a hold: an answer inside half an hour is the owner at the
/// keyboard, not a gate that stopped the night.
pub const HELD_MIN_MINUTES: i64 = 30;
/// Kinds of gate named in one line before "and more".
pub const MAX_KINDS: usize = 3;

// ---------------------------------------------------------------------------------------------
// Night readiness
// ---------------------------------------------------------------------------------------------

/// What the hub's own power looks like, when HQ can tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Power {
    Charging,
    OnBattery,
    #[default]
    Unknown,
}

/// Where the hub runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HubFact {
    /// The hub runs on a phone, which Android may pause. A computer or a server does not.
    pub phone: bool,
    pub power: Power,
}

/// One computer HQ can run helpers on.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HostFact {
    pub name: String,
    /// It answered the last look: `Some(true)`, did not: `Some(false)`, no look in the last hour:
    /// `None`.
    pub answering: Option<bool>,
    /// A look said its build is too old for what HQ asks of it.
    pub out_of_date: bool,
    /// Whether it is held awake while helpers run (`agent_host.keep_awake`). `None` when HQ cannot
    /// read that computer's own setting from here.
    pub keep_awake: Option<bool>,
}

/// The job card in force with the latest end, when there is one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CardFact {
    /// Minutes from now until it ends.
    pub ends_in_minutes: i64,
}

/// Everything the night read says, gathered by the device.
#[derive(Debug, Clone, Default)]
pub struct NightFacts {
    pub hub: HubFact,
    pub hosts: Vec<HostFact>,
    /// Repositories HQ may publish to: the config list, standing rules and a card in force.
    pub repos: Vec<String>,
    pub card: Option<CardFact>,
    /// Tasks a helper could start now.
    pub ready_tasks: usize,
    /// Some lane has headroom, every lane is at its limit, or nothing could be read.
    pub allowance_ok: Option<bool>,
    /// Lanes at or over the warn line, with percent used.
    pub low_lanes: Vec<(String, u8)>,
    /// Owner-local minute of the day now, to put a card's end on the clock.
    pub now_minute: i64,
}

/// How much a line matters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mark {
    /// Fine as it is.
    Ok,
    /// Worth a look before bed.
    Watch,
    /// The night would stop here.
    Fix,
}

impl Mark {
    pub fn as_str(self) -> &'static str {
        match self {
            Mark::Ok => "ok",
            Mark::Watch => "watch",
            Mark::Fix => "fix",
        }
    }
}

/// One thing checked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Line {
    /// Stable name of the check: `hub`, `computers`, `awake`, `repo`, `card`, `allowance`.
    pub check: &'static str,
    pub mark: Mark,
    pub text: String,
}

/// The finished read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Readiness {
    pub lines: Vec<Line>,
}

impl Readiness {
    /// The worst mark on any line.
    pub fn worst(&self) -> Mark {
        self.lines.iter().map(|l| l.mark).max().unwrap_or(Mark::Ok)
    }

    /// Lines that are not fine, worst first, in their original order within a mark.
    pub fn open(&self) -> Vec<&Line> {
        let mut out: Vec<&Line> = self.lines.iter().filter(|l| l.mark != Mark::Ok).collect();
        out.sort_by_key(|l| std::cmp::Reverse(l.mark));
        out
    }

    /// One short sentence for a card or a chat opener.
    pub fn headline(&self) -> String {
        let open = self.open();
        let fixes = open.iter().filter(|l| l.mark == Mark::Fix).count();
        match (fixes, open.len()) {
            (_, 0) => "Ready for the night".to_string(),
            (0, n) => format!("Ready, {} to look at", plural(n, "thing", "things")),
            (f, _) => format!(
                "Not ready, {} would stop the night",
                plural(f, "thing", "things")
            ),
        }
    }

    /// The single row an evening brief carries: the headline, then the worst open line, then how
    /// many more. Fixed words and counts only.
    pub fn row_text(&self) -> String {
        let open = self.open();
        let Some(first) = open.first() else {
            return match self.line("card").filter(|l| l.mark == Mark::Ok) {
                Some(card) => format!("Night check: all clear. {}", card.text),
                None => "Night check: all clear.".to_string(),
            };
        };
        let more = open.len() - 1;
        let tail = if more > 0 {
            format!(" (and {more} more)")
        } else {
            String::new()
        };
        format!("Night check: {}{tail}", first.text)
    }

    /// A stable key for the row, so a changed read counts as new.
    pub fn key(&self) -> String {
        let parts: Vec<String> = self
            .lines
            .iter()
            .map(|l| format!("{}{}", l.check, l.mark.as_str()))
            .collect();
        format!("night:{}", parts.join(","))
    }

    fn line(&self, check: &str) -> Option<&Line> {
        self.lines.iter().find(|l| l.check == check)
    }
}

/// Reads the facts into lines. Every check always produces a line, so the same facts always read
/// the same way and a missing one is never silently fine.
pub fn read(f: &NightFacts) -> Readiness {
    let mut lines = vec![hub_line(&f.hub)];
    lines.extend(computer_lines(&f.hosts));
    lines.extend(awake_line(&f.hosts));
    lines.push(repo_line(&f.repos));
    lines.push(card_line(f));
    lines.extend(allowance_line(f));
    Readiness { lines }
}

fn hub_line(hub: &HubFact) -> Line {
    let (mark, text) = match (hub.phone, hub.power) {
        (false, _) => (Mark::Ok, "HQ runs on a computer, which stays up."),
        (true, Power::Charging) => (Mark::Ok, "The phone running HQ is on a charger."),
        (true, Power::OnBattery) => (
            Mark::Watch,
            "The phone running HQ is on battery. Plug it in, or Android may pause HQ overnight.",
        ),
        (true, Power::Unknown) => (
            Mark::Watch,
            "HQ runs on a phone and cannot tell if it is charging. Put it on a charger.",
        ),
    };
    Line {
        check: "hub",
        mark,
        text: text.to_string(),
    }
}

fn computer_lines(hosts: &[HostFact]) -> Vec<Line> {
    if hosts.is_empty() {
        return vec![Line {
            check: "computers",
            mark: Mark::Fix,
            text: "No computer is connected, so no helper can run tonight.".to_string(),
        }];
    }
    let mut out = Vec::new();
    let mut fine = Vec::new();
    for h in hosts {
        let name = clip_name(&h.name);
        match h.answering {
            Some(false) => out.push(Line {
                check: "computers",
                mark: Mark::Fix,
                text: format!("{name} is not answering."),
            }),
            None => out.push(Line {
                check: "computers",
                mark: Mark::Watch,
                text: format!("{name} has not been checked in the last hour."),
            }),
            Some(true) if h.out_of_date => out.push(Line {
                check: "computers",
                mark: Mark::Watch,
                text: format!("{name} is behind HQ's build. Update it before bed."),
            }),
            Some(true) => fine.push(name),
        }
    }
    if !fine.is_empty() {
        out.insert(
            0,
            Line {
                check: "computers",
                mark: Mark::Ok,
                text: format!("{} answering and up to date.", fine.join(", ")),
            },
        );
    }
    out
}

/// Only for a computer that answered: a silent one already has its own line.
fn awake_line(hosts: &[HostFact]) -> Option<Line> {
    let live: Vec<&HostFact> = hosts.iter().filter(|h| h.answering == Some(true)).collect();
    if live.is_empty() {
        return None;
    }
    let off: Vec<String> = live
        .iter()
        .filter(|h| h.keep_awake == Some(false))
        .map(|h| clip_name(&h.name))
        .collect();
    if !off.is_empty() {
        return Some(Line {
            check: "awake",
            mark: Mark::Watch,
            text: format!("{} may sleep overnight: keep-awake is off.", off.join(", ")),
        });
    }
    let unknown: Vec<String> = live
        .iter()
        .filter(|h| h.keep_awake.is_none())
        .map(|h| clip_name(&h.name))
        .collect();
    if !unknown.is_empty() {
        return Some(Line {
            check: "awake",
            mark: Mark::Watch,
            text: format!(
                "HQ cannot see whether {} stays awake. Leave it on power with the lid open.",
                unknown.join(", ")
            ),
        });
    }
    Some(Line {
        check: "awake",
        mark: Mark::Ok,
        text: "Every computer is held awake while helpers run.".to_string(),
    })
}

fn repo_line(repos: &[String]) -> Line {
    match repos.first() {
        None => Line {
            check: "repo",
            mark: Mark::Fix,
            text: "No repository is granted, so nothing could be published overnight.".to_string(),
        },
        Some(first) => {
            let more = repos.len() - 1;
            let tail = if more > 0 {
                format!(" and {more} more")
            } else {
                String::new()
            };
            Line {
                check: "repo",
                mark: Mark::Ok,
                text: format!("Repository access: {}{tail}.", clip_name(first)),
            }
        }
    }
}

/// `HH:MM` of the owner's clock, `minutes` after `now_minute`.
fn clock_after(now_minute: i64, minutes: i64) -> String {
    let at = (now_minute + minutes).rem_euclid(24 * 60);
    format!("{:02}:{:02}", at / 60, at % 60)
}

fn card_line(f: &NightFacts) -> Line {
    let Some(card) = f.card else {
        let (mark, text) = if f.ready_tasks > 0 {
            (
                Mark::Watch,
                format!(
                    "No job card is active, so {} wait for you to approve one.",
                    plural(f.ready_tasks, "ready task", "ready tasks")
                ),
            )
        } else {
            (
                Mark::Ok,
                "No job card is active, and nothing is queued.".to_string(),
            )
        };
        return Line {
            check: "card",
            mark,
            text,
        };
    };
    let until_morning = (MORNING_MINUTE - f.now_minute).rem_euclid(24 * 60);
    let until_morning = if until_morning == 0 {
        24 * 60
    } else {
        until_morning
    };
    let ends = clock_after(f.now_minute, card.ends_in_minutes);
    if card.ends_in_minutes < until_morning {
        Line {
            check: "card",
            mark: Mark::Watch,
            text: format!("The job card ends at {ends}, before morning. The queue stops then."),
        }
    } else {
        Line {
            check: "card",
            mark: Mark::Ok,
            text: format!("Job card in force until {ends}."),
        }
    }
}

fn allowance_line(f: &NightFacts) -> Option<Line> {
    match f.allowance_ok {
        Some(false) => Some(Line {
            check: "allowance",
            mark: Mark::Watch,
            text: "Every helper allowance is near its limit.".to_string(),
        }),
        Some(true) if !f.low_lanes.is_empty() => {
            let lanes: Vec<String> = f
                .low_lanes
                .iter()
                .take(2)
                .map(|(n, p)| format!("{} at {p}%", clip_name(n)))
                .collect();
            Some(Line {
                check: "allowance",
                mark: Mark::Watch,
                text: format!("Allowance is low on {}.", lanes.join(", ")),
            })
        }
        Some(true) => Some(Line {
            check: "allowance",
            mark: Mark::Ok,
            text: "Helper allowance has room.".to_string(),
        }),
        // Nothing could be read: no claim either way.
        None => None,
    }
}

// ---------------------------------------------------------------------------------------------
// Gate dwell
// ---------------------------------------------------------------------------------------------

/// The kind of gate that waited on the owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Gate {
    Merge,
    Publish,
    Login,
    Access,
    Command,
    Card,
    Approval,
}

impl Gate {
    fn words(self, n: usize) -> &'static str {
        match (self, n == 1) {
            (Gate::Merge, true) => "merge",
            (Gate::Merge, false) => "merges",
            (Gate::Publish, true) => "publish",
            (Gate::Publish, false) => "publishes",
            (Gate::Login, true) => "sign-in",
            (Gate::Login, false) => "sign-ins",
            (Gate::Access, true) => "access request",
            (Gate::Access, false) => "access requests",
            (Gate::Command, true) => "command",
            (Gate::Command, false) => "commands",
            (Gate::Card, true) => "job card",
            (Gate::Card, false) => "job cards",
            (Gate::Approval, true) => "approval",
            (Gate::Approval, false) => "approvals",
        }
    }
}

/// One request that waited on the owner for [`HELD_MIN_MINUTES`] or more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GateHold {
    pub gate: Gate,
    /// Minutes from when it was raised to when it was answered, or to now when it still waits.
    pub minutes: i64,
    pub still_waiting: bool,
}

/// "Held for you overnight: 2 merges (longest 7 h), 1 sign-in (longest 5 h)", or `None` when no
/// gate held anything for [`HELD_MIN_MINUTES`]. Kinds are ordered by their longest wait.
pub fn dwell_line(holds: &[GateHold]) -> Option<String> {
    let mut kinds: Vec<(Gate, usize, i64, usize)> = Vec::new();
    for h in holds.iter().filter(|h| h.minutes >= HELD_MIN_MINUTES) {
        match kinds.iter_mut().find(|k| k.0 == h.gate) {
            Some(k) => {
                k.1 += 1;
                k.2 = k.2.max(h.minutes);
                k.3 += usize::from(h.still_waiting);
            }
            None => kinds.push((h.gate, 1, h.minutes, usize::from(h.still_waiting))),
        }
    }
    if kinds.is_empty() {
        return None;
    }
    kinds.sort_by_key(|k| (std::cmp::Reverse(k.2), k.0));
    let hidden = kinds.len().saturating_sub(MAX_KINDS);
    let mut parts: Vec<String> = kinds
        .iter()
        .take(MAX_KINDS)
        .map(|(gate, n, longest, _)| {
            format!("{n} {} (longest {})", gate.words(*n), duration(*longest))
        })
        .collect();
    if hidden > 0 {
        parts.push(format!("{hidden} more kinds"));
    }
    let waiting: usize = kinds.iter().map(|k| k.3).sum();
    let all: usize = kinds.iter().map(|k| k.1).sum();
    let tail = match waiting {
        0 => String::new(),
        1 if all == 1 => ", still waiting".to_string(),
        n if n == all => ", all still waiting".to_string(),
        n => format!(", {n} still waiting"),
    };
    Some(format!(
        "Held for you overnight: {}{tail}",
        parts.join(", ")
    ))
}

/// A key that changes when the dwell facts do.
pub fn dwell_key(holds: &[GateHold]) -> String {
    let n = holds
        .iter()
        .filter(|h| h.minutes >= HELD_MIN_MINUTES)
        .count();
    let longest = holds.iter().map(|h| h.minutes).max().unwrap_or(0);
    format!("held:{n}:{}", longest / 60)
}

fn duration(minutes: i64) -> String {
    if minutes >= 120 {
        format!("{} h", minutes / 60)
    } else {
        format!("{minutes} min")
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// A computer or repository name on one line with no control characters, clipped.
fn clip_name(s: &str) -> String {
    let one: String = s
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    if one.chars().count() <= MAX_NAME {
        return one;
    }
    let mut out: String = one.chars().take(MAX_NAME - 3).collect();
    out.push_str("...");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host(name: &str) -> HostFact {
        HostFact {
            name: name.to_string(),
            answering: Some(true),
            out_of_date: false,
            keep_awake: Some(true),
        }
    }

    fn ready() -> NightFacts {
        NightFacts {
            hub: HubFact {
                phone: true,
                power: Power::Charging,
            },
            hosts: vec![host("mac")],
            repos: vec!["owner/repo".into()],
            card: Some(CardFact {
                ends_in_minutes: 9 * 60,
            }),
            ready_tasks: 2,
            allowance_ok: Some(true),
            low_lanes: Vec::new(),
            now_minute: 22 * 60,
        }
    }

    #[test]
    fn a_fully_ready_night_reads_clear_and_names_when_the_card_ends() {
        let r = read(&ready());
        assert_eq!(r.worst(), Mark::Ok);
        assert_eq!(r.headline(), "Ready for the night");
        assert_eq!(
            r.row_text(),
            "Night check: all clear. Job card in force until 07:00."
        );
    }

    #[test]
    fn a_card_that_ends_before_seven_is_a_watch_with_its_end_on_the_clock() {
        let mut f = ready();
        f.card = Some(CardFact {
            ends_in_minutes: 4 * 60 + 30,
        });
        let r = read(&f);
        let card = r.line("card").unwrap();
        assert_eq!(card.mark, Mark::Watch);
        assert_eq!(
            card.text,
            "The job card ends at 02:30, before morning. The queue stops then."
        );
    }

    #[test]
    fn a_card_that_runs_to_the_minute_of_seven_still_counts_as_covering_the_night() {
        let mut f = ready();
        f.now_minute = 23 * 60;
        f.card = Some(CardFact {
            ends_in_minutes: 8 * 60,
        });
        assert_eq!(read(&f).line("card").unwrap().mark, Mark::Ok);
        f.card = Some(CardFact {
            ends_in_minutes: 8 * 60 - 1,
        });
        assert_eq!(read(&f).line("card").unwrap().mark, Mark::Watch);
    }

    #[test]
    fn at_exactly_seven_the_night_to_cover_is_a_full_day_not_zero_minutes() {
        let mut f = ready();
        f.now_minute = 7 * 60;
        f.card = Some(CardFact {
            ends_in_minutes: 60,
        });
        assert_eq!(read(&f).line("card").unwrap().mark, Mark::Watch);
    }

    #[test]
    fn no_card_with_ready_work_is_a_watch_and_with_none_is_fine() {
        let mut f = ready();
        f.card = None;
        let r = read(&f);
        assert_eq!(r.line("card").unwrap().mark, Mark::Watch);
        assert!(r.line("card").unwrap().text.contains("2 ready tasks"));
        f.ready_tasks = 0;
        assert_eq!(read(&f).line("card").unwrap().mark, Mark::Ok);
    }

    #[test]
    fn a_silent_computer_would_stop_the_night() {
        let mut f = ready();
        f.hosts[0].answering = Some(false);
        let r = read(&f);
        assert_eq!(r.worst(), Mark::Fix);
        assert_eq!(r.headline(), "Not ready, 1 thing would stop the night");
        assert_eq!(r.row_text(), "Night check: mac is not answering.");
        assert!(
            r.line("awake").is_none(),
            "a silent computer has no awake line"
        );
    }

    #[test]
    fn no_computer_at_all_is_a_fix() {
        let mut f = ready();
        f.hosts.clear();
        let r = read(&f);
        assert_eq!(r.line("computers").unwrap().mark, Mark::Fix);
        assert!(r.line("awake").is_none());
    }

    #[test]
    fn a_stale_look_is_not_taken_for_an_answer() {
        let mut f = ready();
        f.hosts[0].answering = None;
        let r = read(&f);
        assert_eq!(r.line("computers").unwrap().mark, Mark::Watch);
        assert!(r.line("awake").is_none());
    }

    #[test]
    fn a_host_that_is_behind_is_a_watch() {
        let mut f = ready();
        f.hosts[0].out_of_date = true;
        let r = read(&f);
        assert_eq!(
            r.line("computers").unwrap().text,
            "mac is behind HQ's build. Update it before bed."
        );
    }

    #[test]
    fn keep_awake_off_and_unknown_are_told_apart() {
        let mut f = ready();
        f.hosts[0].keep_awake = Some(false);
        assert!(
            read(&f)
                .line("awake")
                .unwrap()
                .text
                .contains("keep-awake is off")
        );
        f.hosts[0].keep_awake = None;
        let text = read(&f).line("awake").unwrap().text.clone();
        assert!(
            text.contains("cannot see whether mac stays awake"),
            "{text}"
        );
        assert_eq!(read(&f).line("awake").unwrap().mark, Mark::Watch);
    }

    #[test]
    fn a_phone_hub_on_battery_or_unknown_is_a_watch_and_a_computer_hub_is_fine() {
        let mut f = ready();
        f.hub.power = Power::OnBattery;
        assert_eq!(read(&f).line("hub").unwrap().mark, Mark::Watch);
        f.hub.power = Power::Unknown;
        assert!(read(&f).line("hub").unwrap().text.contains("cannot tell"));
        f.hub = HubFact {
            phone: false,
            power: Power::Unknown,
        };
        assert_eq!(read(&f).line("hub").unwrap().mark, Mark::Ok);
    }

    #[test]
    fn no_repository_grant_would_stop_the_night() {
        let mut f = ready();
        f.repos.clear();
        assert_eq!(read(&f).line("repo").unwrap().mark, Mark::Fix);
        f.repos = vec!["a/b".into(), "c/d".into(), "e/f".into()];
        assert_eq!(
            read(&f).line("repo").unwrap().text,
            "Repository access: a/b and 2 more."
        );
    }

    #[test]
    fn allowance_says_nothing_when_it_could_not_be_read() {
        let mut f = ready();
        f.allowance_ok = None;
        assert!(read(&f).line("allowance").is_none());
        f.allowance_ok = Some(false);
        assert_eq!(read(&f).line("allowance").unwrap().mark, Mark::Watch);
        f.allowance_ok = Some(true);
        f.low_lanes = vec![("claude".into(), 91)];
        assert_eq!(
            read(&f).line("allowance").unwrap().text,
            "Allowance is low on claude at 91%."
        );
    }

    #[test]
    fn the_row_names_the_worst_open_line_and_counts_the_rest() {
        let mut f = ready();
        f.hub.power = Power::OnBattery;
        f.hosts[0].answering = Some(false);
        f.repos.clear();
        let r = read(&f);
        assert_eq!(r.headline(), "Not ready, 2 things would stop the night");
        // Fix lines come first, in check order: the computer, then the repository.
        assert_eq!(
            r.row_text(),
            "Night check: mac is not answering. (and 2 more)"
        );
    }

    #[test]
    fn only_watch_lines_read_as_ready_with_things_to_look_at() {
        let mut f = ready();
        f.card = None;
        let r = read(&f);
        assert_eq!(r.headline(), "Ready, 1 thing to look at");
    }

    #[test]
    fn the_key_changes_when_a_mark_does_and_not_when_only_a_name_does() {
        let a = read(&ready()).key();
        let mut f = ready();
        f.hosts[0].name = "other".into();
        assert_eq!(read(&f).key(), a);
        f.hosts[0].answering = Some(false);
        assert_ne!(read(&f).key(), a);
    }

    #[test]
    fn names_are_one_line_and_clipped() {
        let mut f = ready();
        f.hosts[0].name = format!("mac\nbook {}", "x".repeat(80));
        let text = read(&f).line("computers").unwrap().text.clone();
        assert!(!text.contains('\n'));
        assert!(text.chars().count() < 80, "{text}");
    }

    fn hold(gate: Gate, minutes: i64, still: bool) -> GateHold {
        GateHold {
            gate,
            minutes,
            still_waiting: still,
        }
    }

    #[test]
    fn the_dwell_line_groups_by_kind_with_the_longest_wait_first() {
        let holds = [
            hold(Gate::Merge, 420, false),
            hold(Gate::Merge, 90, false),
            hold(Gate::Login, 300, true),
        ];
        assert_eq!(
            dwell_line(&holds).unwrap(),
            "Held for you overnight: 2 merges (longest 7 h), 1 sign-in (longest 5 h), 1 still waiting"
        );
    }

    #[test]
    fn a_number_is_not_said_twice_when_everything_still_waits() {
        let two = [hold(Gate::Merge, 480, true), hold(Gate::Merge, 90, true)];
        assert_eq!(
            dwell_line(&two).unwrap(),
            "Held for you overnight: 2 merges (longest 8 h), all still waiting"
        );
        assert_eq!(
            dwell_line(&two[..1]).unwrap(),
            "Held for you overnight: 1 merge (longest 8 h), still waiting"
        );
    }

    #[test]
    fn a_wait_under_half_an_hour_is_not_a_hold() {
        assert_eq!(dwell_line(&[hold(Gate::Merge, 29, false)]), None);
        assert_eq!(dwell_line(&[]), None);
        assert_eq!(
            dwell_line(&[hold(Gate::Merge, 30, false)]).unwrap(),
            "Held for you overnight: 1 merge (longest 30 min)"
        );
    }

    #[test]
    fn more_than_three_kinds_are_counted_not_listed() {
        let holds = [
            hold(Gate::Merge, 600, false),
            hold(Gate::Publish, 500, false),
            hold(Gate::Login, 400, false),
            hold(Gate::Access, 300, false),
            hold(Gate::Card, 200, false),
        ];
        let line = dwell_line(&holds).unwrap();
        assert!(line.ends_with("2 more kinds"), "{line}");
        assert!(!line.contains("access"), "{line}");
    }

    #[test]
    fn the_dwell_key_moves_with_the_facts() {
        let a = dwell_key(&[hold(Gate::Merge, 400, false)]);
        let b = dwell_key(&[hold(Gate::Merge, 400, false), hold(Gate::Login, 60, false)]);
        assert_ne!(a, b);
        assert_eq!(a, dwell_key(&[hold(Gate::Merge, 401, false)]));
    }
}
