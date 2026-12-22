//! `hq tiny report`: how often each shadow head would have matched the call it shadows.

use super::site::{self, Site};
use hq_db::Database;
use hq_db::tiny_shadow::{self, Kind, SiteStats};
use std::fmt::Write;

/// Answers needed at a site before its score says anything.
const MIN_ANSWERED: i64 = 50;
/// Answers naming the guarded label needed before its precision is held against the bar.
const MIN_GUARDED: i64 = 20;

fn pct(n: i64, d: i64) -> String {
    if d == 0 {
        "n/a".to_string()
    } else {
        format!("{:.1}%", 100.0 * n as f64 / d as f64)
    }
}

/// What the numbers at a site say, in one line.
pub fn verdict(site: &Site, s: &SiteStats) -> String {
    let (agreed, of) = match site.kind {
        Kind::Label => (s.agreed, s.answered()),
        Kind::Text => (s.agreed, s.runs),
    };
    if of < MIN_ANSWERED {
        return format!("collecting: {of} of {MIN_ANSWERED} answers so far");
    }
    let rate = agreed as f64 / of as f64;
    if rate < site.bar {
        return format!("below the {:.0}% bar", site.bar * 100.0);
    }
    if site.kind == Kind::Label && rate <= s.baseline {
        return "meets the bar but only matches always guessing the commonest answer".to_string();
    }
    if let Some((label, bar)) = site.guarded {
        if s.guarded < MIN_GUARDED {
            return format!(
                "meets the bar; `{label}` answers still too few to judge ({})",
                s.guarded
            );
        }
        if (s.guarded_agreed as f64 / s.guarded as f64) < bar {
            return format!(
                "meets the bar but `{label}` answers fall short of {:.0}%",
                bar * 100.0
            );
        }
    }
    "meets the bar (still shadow only; nothing acts on it)".to_string()
}

/// The report for the last `days` days, for one site or all of them.
pub fn report(db: &Database, days: u32, only: Option<&str>) -> String {
    let mut out = format!(
        "Tiny-model shadow runs, last {days} days. Nothing here acts: the heads only watch.\n"
    );
    let sites: Vec<&Site> = site::ALL
        .iter()
        .copied()
        .filter(|s| only.is_none_or(|o| o == s.name))
        .collect();
    if sites.is_empty() {
        let names: Vec<&str> = site::ALL.iter().map(|s| s.name).collect();
        let _ = write!(out, "\nNo such site. Sites: {}.\n", names.join(", "));
        return out;
    }
    if sites.iter().any(|s| s.kind == Kind::Label) && !crate::local_embed::is_ready() {
        out.push_str(
            "\nThe local embedding model is not on this machine, so sites that pick a label \
             collect nothing here.\n",
        );
    }
    for s in sites {
        let stats = db
            .with_conn(|c| tiny_shadow::stats(c, s.name, days, s.guarded.map(|g| g.0)))
            .unwrap_or_default();
        let _ = writeln!(out, "\n{} (compared with {})", s.name, s.reference);
        if stats.runs == 0 {
            let _ = writeln!(out, "  no runs yet");
            continue;
        }
        let _ = writeln!(
            out,
            "  runs {}  mean head time {:.0} us",
            stats.runs, stats.mean_head_micros
        );
        match s.kind {
            Kind::Label => {
                let _ = writeln!(
                    out,
                    "  answered {}  silent {}  agreement {}  always-guess-commonest {:.1}%",
                    stats.answered(),
                    stats.abstained,
                    pct(stats.agreed, stats.answered()),
                    stats.baseline * 100.0
                );
                let _ = writeln!(
                    out,
                    "  confident (>= {:.0}%): {}  agreement {}",
                    tiny_shadow::CONFIDENT * 100.0,
                    stats.confident,
                    pct(stats.confident_agreed, stats.confident)
                );
                if let Some((label, bar)) = s.guarded {
                    let _ = writeln!(
                        out,
                        "  `{label}` answers {}  right {} (bar {:.0}%)",
                        stats.guarded,
                        pct(stats.guarded_agreed, stats.guarded),
                        bar * 100.0
                    );
                }
            }
            Kind::Text => {
                let _ = writeln!(
                    out,
                    "  same-enough {}  mean word overlap {:.2} (same at {:.2})",
                    pct(stats.agreed, stats.runs),
                    stats.mean_overlap.unwrap_or(0.0),
                    s.min_overlap
                );
            }
        }
        let _ = writeln!(out, "  verdict: {}", verdict(s, &stats));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::site::{EMAIL_TRIAGE, MEMORY_TURN};
    use super::*;

    fn stats(runs: i64, abstained: i64, agreed: i64) -> SiteStats {
        SiteStats {
            runs,
            abstained,
            agreed,
            baseline: 0.6,
            ..Default::default()
        }
    }

    #[test]
    fn a_site_with_few_answers_is_still_collecting() {
        assert!(verdict(&MEMORY_TURN, &stats(30, 5, 24)).starts_with("collecting"));
    }

    #[test]
    fn the_bar_baseline_and_guarded_label_each_hold_a_site_back() {
        assert!(verdict(&EMAIL_TRIAGE, &stats(100, 0, 90)).contains("below"));
        let mut s = stats(100, 0, 97);
        s.baseline = 0.98;
        assert!(verdict(&EMAIL_TRIAGE, &s).contains("always guessing"));
        s.baseline = 0.6;
        assert!(verdict(&EMAIL_TRIAGE, &s).contains("too few to judge"));
        s.guarded = 40;
        s.guarded_agreed = 38;
        assert!(verdict(&EMAIL_TRIAGE, &s).contains("fall short"));
        s.guarded_agreed = 40;
        assert!(verdict(&EMAIL_TRIAGE, &s).contains("meets the bar (still shadow"));
    }

    #[test]
    fn the_report_names_a_missing_site_and_an_empty_one() {
        let db = Database::open_memory().unwrap();
        assert!(report(&db, 7, Some("nope")).contains("No such site"));
        let all = report(&db, 7, None);
        assert!(all.contains("memory_turn") && all.contains("no runs yet"));
    }
}
