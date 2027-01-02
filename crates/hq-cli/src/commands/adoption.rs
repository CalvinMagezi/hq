//! `hq adoption` and `hq offers replay`: how HQ is used and how often the phase 2 offers would
//! appear, read on this machine from its own chat and tool records.
//!
//! Both print counts and the catalog's own wording only, never a message or any part of one, so
//! the output can be read from a phone over `adb` (`scripts/phone-hq.sh`) without the person's
//! chats leaving it. `docs/security/ADOPTION_DATA.md`.

use std::io::Write;

use anyhow::Result;
use clap::Subcommand;
use hq_core::config::HqConfig;
use hq_db::Database;
use hq_tools::capabilities::adoption::{AdoptionReport, report};
use hq_tools::capabilities::offers::{
    Comparison, DEFAULT_REPLAY_DAYS, ReplayReport, offer_says, ready_detectors, replay,
};
use hq_tools::capabilities::review::{Review, State};
use hq_tools::capabilities::{Install, catalog, resolve, used_tools};

const DAY: i64 = 86_400;

#[derive(Subcommand)]
pub enum OffersAction {
    /// Run the offer detectors over past chats and print how often each would have fired
    Replay {
        /// How many days back to read (default 56)
        #[arg(long)]
        days: Option<i64>,
        /// Print JSON
        #[arg(long)]
        json: bool,
    },
}

/// `hq offers <action>`.
pub fn run_offers(config: &HqConfig, action: OffersAction) -> Result<()> {
    match action {
        OffersAction::Replay { days, json } => run_offers_replay(config, days, json),
    }
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// `hq adoption [--json]`.
pub fn run_adoption(config: &HqConfig, as_json: bool) -> Result<()> {
    let db = Database::open(&config.db_path())?;
    let offers = resolve(
        catalog(),
        &Install::detect(config).assuming_model(),
        &|_: &str| true,
        &used_tools(&db),
    );
    let r = db.with_conn(|c| report(c, now(), &offers))?;
    let mut out = std::io::stdout();
    if as_json {
        writeln!(out, "{}", serde_json::to_string_pretty(&r.to_json())?)?;
    } else {
        render_adoption(&r, &mut out)?;
        let counts = db.with_conn(|c| hq_db::nudge_ledger::counts(c, now()))?;
        render_nudges(&counts, &mut out)?;
        let rules = db.with_conn(|c| hq_db::nudge_ledger::withheld_by_rule(c, now()))?;
        render_withheld(&rules, &mut out)?;
    }
    Ok(())
}

/// Nudges over the last month by what became of them. Silent when none were considered.
fn render_nudges(
    counts: &std::collections::BTreeMap<String, usize>,
    out: &mut dyn Write,
) -> Result<()> {
    if counts.is_empty() {
        return Ok(());
    }
    let n = |k: &str| counts.get(k).copied().unwrap_or(0);
    writeln!(
        out,
        "\nNudges this month: shown {}, withheld {}, expired {}, answered {}",
        n("shown"),
        n("withheld"),
        n("expired"),
        n("answered")
    )?;
    Ok(())
}

fn rule_says(rule: &str) -> &str {
    match rule {
        "daily_cap" => "the daily limit was spent",
        "tip_cap" => "tips had used their share",
        "ignored" => "the last few were left unread",
        other => other,
    }
}

/// Which rule held nudges back, in the owner's words. Silent when none was held.
fn render_withheld(
    rules: &std::collections::BTreeMap<String, usize>,
    out: &mut dyn Write,
) -> Result<()> {
    if rules.is_empty() {
        return Ok(());
    }
    let parts: Vec<String> = rules
        .iter()
        .map(|(rule, n)| format!("{n} because {}", rule_says(rule)))
        .collect();
    writeln!(out, "Held back: {}", parts.join(", "))?;
    Ok(())
}

fn days_ago(at: i64, now: i64) -> i64 {
    (now - at).max(0) / DAY
}

/// A length of time in the largest unit that says it well.
fn how_long(secs: i64) -> String {
    let (count, unit) = match secs.max(0) {
        s if s < 90 * 60 => (s / 60, "minute"),
        s if s < 2 * DAY => (s / 3600, "hour"),
        s => (s / DAY, "day"),
    };
    format!("{count} {unit}{}", if count == 1 { "" } else { "s" })
}

fn render_adoption(r: &AdoptionReport, out: &mut dyn Write) -> Result<()> {
    let Some(first) = r.first_message_at else {
        writeln!(out, "Nobody has written to HQ on this machine yet.")?;
        return Ok(());
    };
    writeln!(out, "How HQ is used on this machine")?;
    writeln!(
        out,
        "  First message:        {} days ago",
        days_ago(first, now())
    )?;
    match &r.first_value {
        Some((says, secs)) => writeln!(
            out,
            "  First useful result:  {} after it ({})",
            how_long(*secs),
            says.to_lowercase()
        )?,
        None => writeln!(out, "  First useful result:  none beyond plain chat yet")?,
    }
    writeln!(
        out,
        "  Active days:          {} of the last 7, {} of the last 28",
        r.active_days_7, r.active_days_28
    )?;
    writeln!(out, "  Messages this week:   {}", r.messages_this_week)?;
    writeln!(
        out,
        "  Corrections:          {} this week, {} last week",
        r.corrections_this_week, r.corrections_last_week
    )?;
    let month = if r.first_month_over {
        "First four weeks:"
    } else {
        "First weeks so far:"
    };
    writeln!(
        out,
        "  {month:<22}{} different things",
        r.first_month_distinct
    )?;
    if r.first_month_partial {
        writeln!(
            out,
            "                        older records do not say what was done, so both first figures are rough"
        )?;
    }
    match r.returned_week_four {
        Some(true) => writeln!(out, "  Week four:            used again")?,
        Some(false) => writeln!(out, "  Week four:            not used")?,
        None => {}
    }
    writeln!(
        out,
        "\nUsed this week ({} of {} ready; last week {}):",
        r.used_this_week.len(),
        r.ready,
        r.used_last_week
    )?;
    for says in &r.used_this_week {
        writeln!(out, "  - {says}")?;
    }
    writeln!(out, "\nNever tried ({}):", r.never_used.len())?;
    for says in &r.never_used {
        writeln!(out, "  - {says}")?;
    }
    if !r.unknown_use.is_empty() {
        writeln!(
            out,
            "\nCannot tell, older records only ({}):",
            r.unknown_use.len()
        )?;
        for says in &r.unknown_use {
            writeln!(out, "  - {says}")?;
        }
    }
    render_review(&r.review, out)?;
    writeln!(
        out,
        "\nOffers under replies this week ({}):",
        r.offers_this_week.len()
    )?;
    for o in &r.offers_this_week {
        writeln!(
            out,
            "  - {}: shown {}, yes {}, not now {}{}",
            offer_says(&o.offer),
            o.shown,
            o.accepted,
            o.declined,
            if o.muted { ", muted" } else { "" }
        )?;
    }
    writeln!(
        out,
        "\nCounts only, read on this machine. Nothing was sent anywhere."
    )?;
    Ok(())
}

/// The last 30 days by what became of each capability, with what the records cover.
fn render_review(r: &Review, out: &mut dyn Write) -> Result<()> {
    writeln!(out, "\nLast {} days, by what HQ can do:", r.days)?;
    writeln!(
        out,
        "  Records cover {} of those days. Calls from your own chats: {}. By helpers and other agents, not counted: {}.",
        r.coverage.recorded_days, r.coverage.owner_calls, r.coverage.other_calls
    )?;
    writeln!(
        out,
        "  Only what went through a chat is seen, not what you did on a screen or in a terminal."
    )?;
    for state in State::ALL {
        let items: Vec<_> = r.items.iter().filter(|i| i.state == state).collect();
        if items.is_empty() {
            continue;
        }
        writeln!(out, "  {} ({}):", state.says(), items.len())?;
        for item in items {
            match &item.note {
                Some(note) => writeln!(out, "    - {}: {note}", item.says)?,
                None => writeln!(out, "    - {}", item.says)?,
            }
        }
    }
    Ok(())
}

/// `hq offers replay [--days N] [--json]`.
pub fn run_offers_replay(config: &HqConfig, days: Option<i64>, as_json: bool) -> Result<()> {
    let db = Database::open(&config.db_path())?;
    let days = days.unwrap_or(DEFAULT_REPLAY_DAYS);
    let offers = resolve(
        catalog(),
        &Install::detect(config).assuming_model(),
        &|_: &str| true,
        &used_tools(&db),
    );
    let ready = ready_detectors(&offers);
    let r = db.with_conn(|c| replay(c, now(), days, &ready))?;
    let mut out = std::io::stdout();
    if as_json {
        writeln!(out, "{}", serde_json::to_string_pretty(&r)?)?;
    } else {
        render_replay(&r, &mut out)?;
    }
    Ok(())
}

fn render_replay(r: &Comparison, out: &mut dyn Write) -> Result<()> {
    render_pass("Phase 1 rules (every message, no spacing)", &r.phase1, out)?;
    writeln!(out)?;
    render_pass(
        "Tuned rules, as the apps offer them (your own messages, ready capabilities, spaced out)",
        &r.tuned,
        out,
    )?;
    writeln!(
        out,
        "\n\"Already done\": HQ used that capability within ten minutes anyway, so no offer.\n\
         \"Held back\": not ready on this install, or the same offer came too recently.\n\
         At most one offer per reply. Counts only, read on this machine. Nothing was sent anywhere."
    )?;
    Ok(())
}

fn render_pass(heading: &str, r: &ReplayReport, out: &mut dyn Write) -> Result<()> {
    writeln!(out, "{heading}")?;
    writeln!(
        out,
        "  Last {} days, {} messages read. Replies with an offer: {} ({:.1} a week)",
        r.days,
        r.messages,
        r.replies_with_offer,
        r.offers_per_week()
    )?;
    writeln!(
        out,
        "  {:<18} {:<16} {:>6} {:>13} {:>10} {:>12}",
        "detector", "offers", "fired", "already done", "held back", "would offer"
    )?;
    for c in &r.detectors {
        writeln!(
            out,
            "  {:<18} {:<16} {:>6} {:>13} {:>10} {:>12}",
            c.detector.as_str(),
            c.capability,
            c.fired,
            c.already_done,
            c.held_back,
            c.would_offer
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nudge_counts_print_only_when_something_was_considered() {
        let mut buf = Vec::new();
        render_nudges(&Default::default(), &mut buf).unwrap();
        assert!(buf.is_empty());
        let counts = [("shown".to_string(), 2), ("withheld".to_string(), 1)].into();
        render_nudges(&counts, &mut buf).unwrap();
        let text = String::from_utf8(buf).unwrap();
        assert!(
            text.contains("shown 2, withheld 1, expired 0, answered 0"),
            "{text}"
        );
    }
    use hq_tools::capabilities::offers::{Detector, DetectorCount};
    use hq_tools::capabilities::review::Item;

    #[test]
    fn the_adoption_page_names_capabilities_and_numbers_only() {
        let r = AdoptionReport {
            first_message_at: Some(now() - 30 * DAY),
            first_value: Some(("Find something you wrote down earlier".into(), 300)),
            used_this_week: vec!["Find something you wrote down earlier".into()],
            used_last_week: 2,
            never_used: vec!["Read the text in a photo or a scanned page".into()],
            unknown_use: vec!["Build a deck as a PowerPoint file".into()],
            first_month_partial: true,
            ready: 10,
            first_month_distinct: 4,
            first_month_over: true,
            messages_this_week: 12,
            corrections_this_week: 1,
            corrections_last_week: 3,
            active_days_7: 4,
            active_days_28: 15,
            returned_week_four: Some(true),
            offers_this_week: vec![hq_db::offers::OfferStats {
                offer: "dated_todo".into(),
                shown: 2,
                accepted: 1,
                declined: 1,
                muted: false,
            }],
            review: Review {
                days: 30,
                coverage: Default::default(),
                items: vec![Item {
                    id: "build-deck".into(),
                    says: "Build a deck as a PowerPoint file".into(),
                    state: State::NotTried,
                    blocker: None,
                    note: Some("no suggestion in a chat ever names it".into()),
                    days_used: 0,
                    used_before: false,
                }],
            },
        };
        let mut out = Vec::new();
        render_adoption(&r, &mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("30 days ago"));
        assert!(text.contains("5 minutes after it (find something you wrote down earlier)"));
        assert!(text.contains("4 of the last 7, 15 of the last 28"));
        assert!(text.contains("1 this week, 3 last week"));
        assert!(text.contains("Used this week (1 of 10 ready; last week 2)"));
        assert!(text.contains("- Read the text in a photo"));
        assert!(text.contains("Cannot tell, older records only (1):\n  - Build a deck"));
        assert!(text.contains("both first figures are rough"));
        assert!(text.contains("Nothing was sent anywhere"));
        assert!(text.contains("- Keep a to-do list with due days: shown 2, yes 1, not now 1"));
        assert!(text.contains(
            "Not tried (1):\n    - Build a deck as a PowerPoint file: no suggestion in a chat ever names it"
        ));
        let json = r.to_json();
        assert_eq!(json["review"]["items"][0]["state"], "not_tried");
        assert_eq!(json["first_value"]["after_secs"], 300);
        assert_eq!(json["returned_week_four"], true);
    }

    #[test]
    fn an_empty_machine_says_so() {
        let mut out = Vec::new();
        render_adoption(&AdoptionReport::default(), &mut out).unwrap();
        assert!(
            String::from_utf8(out)
                .unwrap()
                .contains("Nobody has written")
        );
    }

    #[test]
    fn the_replay_table_has_one_row_per_detector() {
        let pass = |replies| ReplayReport {
            days: 56,
            messages: 200,
            replies_with_offer: replies,
            detectors: Detector::ALL
                .iter()
                .map(|d| DetectorCount {
                    detector: *d,
                    capability: d.capability(),
                    fired: 3,
                    already_done: 1,
                    held_back: 0,
                    would_offer: 2,
                })
                .collect(),
        };
        let r = Comparison {
            phase1: pass(16),
            tuned: pass(8),
        };
        let mut out = Vec::new();
        render_replay(&r, &mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("Last 56 days, 200 messages read"));
        assert!(text.contains("16 (2.0 a week)"));
        assert!(text.contains("8 (1.0 a week)"));
        assert_eq!(text.matches("\n  dated_todo ").count(), 2);
        assert_eq!(
            text.lines().filter(|l| l.contains("    3 ")).count(),
            2 * Detector::ALL.len()
        );
    }
}
