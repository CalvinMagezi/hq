//! The return brief: what a job did, in a few plain lines, built from the audit log and the
//! records HQ already holds (`docs/security/JOB_ENVELOPES.md`). It names no secret path and no
//! model text; every figure is a count or a name from the card.

use super::*;

/// The brief of one card: the text the owner reads, and the same facts as JSON.
pub struct Brief {
    pub text: String,
    pub json: Value,
}

fn duration(secs: i64) -> String {
    let mins = secs.max(0) / 60;
    match mins {
        m if m < 1 => "under a minute".to_string(),
        m if m < 120 => format!("{m} minutes"),
        m => format!("{} hours {} minutes", m / 60, m % 60),
    }
}

fn usd(cents: i64) -> String {
    format!("${}.{:02}", cents / 100, cents % 100)
}

fn plural(n: i64, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// What `kind` reads as in a sentence.
fn label(kind: &str, n: i64) -> String {
    match kind {
        kind::SPAWN => plural(n, "helper start", "helper starts"),
        kind::GRANT => plural(n, "sandbox grant", "sandbox grants"),
        kind::PUSH => plural(n, "push", "pushes"),
        kind::PR => plural(n, "pull request", "pull requests"),
        kind::MERGE => plural(n, "merge", "merges"),
        kind::SPEND => plural(n, "request for more money", "requests for more money"),
        kind::SEND => plural(n, "outside message", "outside messages"),
        kind::DELETE => plural(
            n,
            "delete outside the worktree",
            "deletes outside the worktree",
        ),
        kind::SECURITY => plural(n, "change to HQ's rules", "changes to HQ's rules"),
        kind::SECRET => plural(n, "secret read", "secret reads"),
        kind::SPEND_CAP => "the dollar cap".to_string(),
        other => plural(n, other, other),
    }
}

fn join(parts: Vec<String>) -> String {
    parts.join(", ")
}

/// Builds the brief of `row` as of `now` (or as of its end).
pub fn of(db: &Database, row: &CardRow, now: i64) -> Brief {
    let ended = job_cards::ended(db, &row.id).ok().flatten();
    let end = ended
        .as_ref()
        .map_or(now, |(at, _)| *at)
        .min(row.ends_at.max(now));
    let ran = duration(end - row.created_at);
    let helpers = job_cards::helpers_started(db, &row.id).unwrap_or(0);
    let spent = job_cards::spent_cents(db, &row.id).unwrap_or(0);
    let pauses = helper_pauses::count_for_card(db, &row.id).unwrap_or(0);
    let counts = envelope_audit::counts(db, &row.id).unwrap_or_default();
    let of_verdict = |v: &str| -> Vec<String> {
        counts
            .iter()
            .filter(|(_, verdict, _)| verdict == v)
            .map(|(k, _, n)| label(k, *n))
            .collect()
    };
    // The pull requests the job opened, from the publish records of its helpers.
    let mut prs: Vec<String> = Vec::new();
    for session in job_cards::sessions_of(db, &row.id).unwrap_or_default() {
        let detail = db
            .with_conn(|c| registry::last_event_detail(c, &session, "publish"))
            .ok()
            .flatten();
        if let Some(url) = detail
            .and_then(|d| serde_json::from_str::<Value>(&d).ok())
            .and_then(|v| v["url"].as_str().map(str::to_string))
            .filter(|u| !u.is_empty())
            && !prs.contains(&url)
        {
            prs.push(url);
        }
    }
    let state = match &ended {
        Some((_, why)) if !why.is_empty() => format!("ended after {ran} ({why})"),
        Some(_) => format!("ended after {ran}"),
        None => format!("running for {ran}"),
    };
    let mut lines = vec![format!(
        "Job on {} (branch {}): {state}. {} of {} allowed.",
        row.repo,
        row.branch,
        plural(helpers, "helper started", "helpers started"),
        row.max_helpers
    )];
    lines.push(match prs.is_empty() {
        true => "Pull requests opened: none.".to_string(),
        false => format!("Pull requests opened: {}.", prs.join(" ")),
    });
    let covered = of_verdict("covered");
    if !covered.is_empty() {
        lines.push(format!("Done without asking you: {}.", join(covered)));
    }
    let held: Vec<String> = of_verdict("outside")
        .into_iter()
        .chain(of_verdict("owner"))
        .collect();
    if !held.is_empty() {
        lines.push(format!("Left to you, nothing was done: {}.", join(held)));
    }
    let halted = of_verdict("halt");
    if pauses > 0 || !halted.is_empty() {
        lines.push(format!(
            "Paused: {}.",
            plural(pauses.max(1), "helper", "helpers")
        ));
    }
    lines.push(match row.spend_cap_cents {
        Some(cap) => format!("Spent {} of {}.", usd(spent), usd(cap)),
        None => format!("Spent {}.", usd(spent)),
    });
    let json = json!({
        "card": row.id,
        "repo": row.repo,
        "branch": row.branch,
        "ended": ended.as_ref().map(|(at, why)| json!({"at": at, "why": why})),
        "helpers_started": helpers,
        "helpers_allowed": row.max_helpers,
        "pull_requests": prs,
        "spent_cents": spent,
        "spend_cap_cents": row.spend_cap_cents,
        "pauses": pauses,
        "actions": counts
            .iter()
            .map(|(k, v, n)| json!({"kind": k, "verdict": v, "count": n}))
            .collect::<Vec<_>>(),
    });
    Brief {
        text: lines.join("\n"),
        json,
    }
}

/// Tells the owner a card ended and what came of it: one quiet item, never a push of its own
/// (the pull request notice and the dead-end notice already are the pushes).
pub fn tell_owner(db: &Database, row: &CardRow, now: i64) {
    let b = of(db, row, now);
    let item = ValueItem::new(
        "job-brief",
        ValueKind::Fyi,
        format!("Job on {} is over", row.repo),
        b.text,
    )
    .with_dedup_key(format!("job-brief:{}", row.id))
    .owner_only(true);
    if let Err(e) = hq_db::value_items::emit(db, &item) {
        tracing::warn!(card = %row.id, error = %e, "job envelope: the return brief was not raised");
    }
}
