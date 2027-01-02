//! "HQ runs as well as it did before its updates."
//!
//! Checked every quarter hour from what HQ saw of itself, without a model:
//!
//! - **Bugs**: a panic in HQ (written down by `hq_panics`), a crash or a stall of the phone app,
//!   an error on a web page. One panic or app stop counts; a page error counts from the third time.
//! - **Slower**: an API route whose reads over the last day take at least twice, and half a second
//!   more than, the week before.
//! - **Failing**: a route HQ itself fails, or a tool that fails, far more often than the week before.
//!
//! Nothing is repaired: a fix is code, and starting that is the owner's choice. The owner hears
//! once about each thing, at most one notice a day, and [`view`] gives chat and helpers the place,
//! the builds and what would show it is fixed. A bug counts as fixed when it has not happened for
//! two days, one of them on a newer build; a slowdown or a failure when the numbers are back.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use anyhow::Result;
use hq_core::types::{SELF_WATCH_SOURCE, ValueItem, ValueKind};
use hq_db::Database;
use hq_db::kept;
use hq_db::self_watch::{self, Fault, RouteTotals};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::host_builds::{Build, short};

const RESULT: &str = "runs_well";
const STATEMENT: &str = "HQ runs as well as it did before its updates";
/// Where `hq_panics` writes, under HQ's own folder.
pub const PANICS_FILE: &str = "panics.log";
/// Every item's key starts with this.
const ITEM_PREFIX: &str = "release:";

const CRASH: &str = "crash";
const APP_CRASH: &str = "app_crash";
const WEB_ERROR: &str = "web_error";
const SLOW: &str = "slow";
const SERVER_ERROR: &str = "server_error";
const FAILING: &str = "failing";
const FAULT_KINDS: [&str; 3] = [CRASH, APP_CRASH, WEB_ERROR];

const HOUR: i64 = 60 * 60;
const DAY: i64 = 24 * HOUR;
/// The baseline is this long, ending where the last day starts.
const BASE_DAYS: i64 = 7;
/// Faults older than this are no longer looked at.
const FAULT_WINDOW: i64 = 14 * DAY;
/// A page error this often is not a fluke.
const WEB_ERRORS_NEEDED: i64 = 3;
/// A bug not seen for this long, partly on a newer build, is taken as fixed.
const QUIET_FOR_FIXED: i64 = 2 * DAY;
const ON_NEW_BUILD: i64 = DAY;

const MIN_CALLS: i64 = 20;
const MIN_BASE_CALLS: i64 = 50;
const SLOWER_TIMES: i64 = 2;
const SLOWER_BY_MS: i64 = 500;
const MIN_FAILURES: i64 = 5;
const MIN_TOOL_CALLS: i64 = 10;
/// Failure shares, in thousandths, so they can be stored and compared exactly.
const ROUTE_WORSE_BY: i64 = 200;
const TOOL_WORSE_BY: i64 = 300;
/// A slowdown or failure nobody has exercised for this long is let go.
const STALE_AFTER: i64 = 7 * DAY;

/// Longest text kept from a report.
const MAX_WHAT: usize = 100;
const MAX_PLACE: usize = 120;
/// Lines in one notice.
const LINES: usize = 4;

/// The build of this process as the reports name it.
pub fn own_build() -> String {
    let own = Build::own();
    short(&own.version, &own.git_sha)
}

fn clip(text: &str, max: usize) -> String {
    text.chars()
        .filter(|c| !c.is_control())
        .take(max)
        .collect::<String>()
        .trim()
        .to_string()
}

fn fingerprint(parts: &[&str]) -> String {
    let digest = Sha256::digest(parts.join("\u{1f}").as_bytes());
    digest.iter().take(6).map(|b| format!("{b:02x}")).collect()
}

/// A report from one of HQ's own apps: `kind` is `web_error` or `app_crash`.
#[derive(Debug, Clone, Default)]
pub struct Report {
    pub kind: String,
    /// The error's name and message, or the exception's class.
    pub what: String,
    /// `file:line` in the code.
    pub place: String,
    /// The screen it happened on, for a web page.
    pub screen: String,
}

/// `index-C3kd9_aZ.js:1:204` is `index.js`: the build's hash and the column move with every build.
fn stable_file(place: &str) -> String {
    let file = place.split(':').next().unwrap_or_default();
    let file = file.rsplit('/').next().unwrap_or(file);
    let Some((stem, ext)) = file.rsplit_once('.') else {
        return file.to_string();
    };
    match stem
        .len()
        .checked_sub(9)
        .and_then(|at| stem.split_at_checked(at))
    {
        Some((name, hash)) if hash.starts_with('-') && !name.is_empty() => format!("{name}.{ext}"),
        _ => file.to_string(),
    }
}

/// An error message may quote what was on screen ("... \"my words\" is not valid JSON"). Each
/// quoted span becomes `<value>`, and an unclosed one takes the rest of the message with it.
pub(super) fn without_quoted(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let word = |i: usize| chars.get(i).is_some_and(|c| c.is_alphanumeric());
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        // An apostrophe inside a word (can't) opens nothing.
        if !matches!(c, '"' | '\'' | '`') || (i > 0 && word(i - 1)) {
            out.push(c);
            i += 1;
            continue;
        }
        out.push_str("<value>");
        let end = (i + 1..chars.len()).find(|&j| chars[j] == c && !word(j + 1));
        match end {
            Some(j) => i = j + 1,
            None => break,
        }
    }
    out
}

/// Records one report. Returns false for a kind HQ does not take.
pub fn record(db: &Database, report: &Report, build: &str, now: i64) -> Result<bool> {
    let place = clip(&report.place, MAX_PLACE);
    let (kind, what, place, print) = match report.kind.as_str() {
        WEB_ERROR => {
            // The same taking out of quoted values, paths and ids as for tool failures.
            let what = hq_db::tool_failures::signature(&without_quoted(&report.what));
            let what = clip(&what, MAX_WHAT);
            if what.is_empty() {
                return Ok(false);
            }
            let print = fingerprint(&[WEB_ERROR, &what, &stable_file(&place)]);
            let screen = clip(&report.screen, 40);
            let shown = match (screen.is_empty(), place.is_empty()) {
                (true, _) => place,
                (false, true) => format!("screen {screen}"),
                (false, false) => format!("screen {screen}, {}", stable_file(&place)),
            };
            (WEB_ERROR, what, shown, print)
        }
        APP_CRASH => {
            let what = clip(&report.what, MAX_WHAT);
            if what.is_empty() {
                return Ok(false);
            }
            // The line moves with the code; the file does not.
            let print = fingerprint(&[APP_CRASH, &what, &stable_file(&place)]);
            (APP_CRASH, what, place, print)
        }
        _ => return Ok(false),
    };
    let build = clip(build, 40);
    // The build that failed was running by now, however soon after its start: it is never the
    // "newer build" that shows the bug is gone.
    self_watch::note_build(db, &build, now)?;
    self_watch::note_fault(db, &print, &build, kind, &place, &what, now)?;
    Ok(true)
}

/// Takes what `hq_panics` wrote down into the database. The file is renamed first, so a panic
/// while it is read starts a new one.
pub fn take_panics(db: &Database, path: &Path) -> Result<usize> {
    let reading = path.with_extension("reading");
    // A file left by a pass that died is read first; the new one waits for the next pass.
    if !reading.exists() {
        match std::fs::rename(path, &reading) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(e) => return Err(e.into()),
        }
    }
    let text = String::from_utf8_lossy(&std::fs::read(&reading)?).into_owned();
    let mut taken = 0;
    for line in text.lines() {
        let mut parts = line.split('\t');
        let (Some(at), Some(build), Some(place)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let Ok(at) = at.parse::<i64>() else { continue };
        let place = clip(place, MAX_PLACE);
        // A line moves when the code above it changes; the file is the same bug often enough.
        let print = fingerprint(&[CRASH, &place]);
        self_watch::note_build(db, &clip(build, 40), at)?;
        self_watch::note_fault(
            db,
            &print,
            &clip(build, 40),
            CRASH,
            &place,
            "a bug in HQ (panic)",
            at,
        )?;
        taken += 1;
    }
    std::fs::remove_file(&reading)?;
    Ok(taken)
}

fn off_rows(db: &Database) -> Result<HashMap<(String, String), kept::Off>> {
    Ok(kept::list(db, RESULT)?
        .into_iter()
        .map(|o| ((o.subject.clone(), o.aspect.clone()), o))
        .collect())
}

fn told_key(aspect: &str, subject: &str) -> String {
    format!("{ITEM_PREFIX}{aspect}:{subject}")
}

fn holds(db: &Database, subject: &str, aspect: &str) -> Result<()> {
    kept::note_holds(db, RESULT, subject, aspect)?;
    self_watch::forget_told(db, &told_key(aspect, subject))
}

fn needed(kind: &str) -> i64 {
    if kind == WEB_ERROR {
        WEB_ERRORS_NEEDED
    } else {
        1
    }
}

fn check_faults(db: &Database, now: i64) -> Result<()> {
    let faults = self_watch::faults(db, now - FAULT_WINDOW)?;
    let mut seen = HashSet::new();
    for f in &faults {
        seen.insert((f.fingerprint.clone(), f.kind.clone()));
        let fixed = now - f.last_at >= QUIET_FOR_FIXED
            && self_watch::newer_build_since(db, f.last_at, now - ON_NEW_BUILD)?;
        if fixed {
            holds(db, &f.fingerprint, &f.kind)?;
        } else if f.count >= needed(&f.kind) {
            kept::note_off(
                db,
                RESULT,
                &f.fingerprint,
                &f.kind,
                "seen",
                Some(f.first_at),
                now,
            )?;
        }
    }
    for (subject, aspect) in off_rows(db)?.into_keys() {
        if FAULT_KINDS.contains(&aspect.as_str())
            && !seen.contains(&(subject.clone(), aspect.clone()))
        {
            holds(db, &subject, &aspect)?;
        }
    }
    Ok(())
}

/// The numbers a slowdown or a failure was judged on, kept from the day it was found, so a week of
/// being bad never becomes the new normal. `mark` is `<baseline>:<now>`.
fn mark(base: i64, now: i64) -> String {
    format!("{base}:{now}")
}

fn read_mark(mark: &str) -> (i64, i64) {
    let mut parts = mark.split(':').map(|p| p.parse().unwrap_or(0));
    (parts.next().unwrap_or(0), parts.next().unwrap_or(0))
}

/// Sets `value` as the latest reading of something that is off, without starting its clock again.
fn still_off(db: &Database, off: &kept::Off, value: i64, now: i64) -> Result<()> {
    let base = read_mark(&off.mark).0;
    // `note_off` starts again when the mark changes, so the start is handed back to it.
    kept::note_off(
        db,
        RESULT,
        &off.subject,
        &off.aspect,
        &mark(base, value),
        Some(off.since),
        now,
    )?;
    Ok(())
}

fn begins(
    db: &Database,
    subject: &str,
    aspect: &str,
    base: i64,
    value: i64,
    now: i64,
) -> Result<()> {
    kept::note_off(db, RESULT, subject, aspect, &mark(base, value), None, now)?;
    Ok(())
}

fn share(part: i64, of: i64) -> i64 {
    if of > 0 { part * 1000 / of } else { 0 }
}

fn mean(t: &RouteTotals) -> i64 {
    if t.calls > 0 { t.total_ms / t.calls } else { 0 }
}

fn check_routes(db: &Database, now: i64) -> Result<()> {
    // Whole hours: the running one belongs to the last day.
    let from = now - DAY;
    let recent: HashMap<String, RouteTotals> = self_watch::route_times(db, from, now + HOUR)?
        .into_iter()
        .collect();
    let base: HashMap<String, RouteTotals> =
        self_watch::route_times(db, from - BASE_DAYS * DAY, from)?
            .into_iter()
            .collect();
    let off = off_rows(db)?;
    for (route, r) in &recent {
        let subject = format!("route:{route}");
        let b = base.get(route).cloned().unwrap_or_default();
        match off.get(&(subject.clone(), SLOW.to_string())) {
            Some(row) if r.calls >= MIN_CALLS => {
                if mean(r) * 10 <= read_mark(&row.mark).0 * 13 {
                    holds(db, &subject, SLOW)?;
                } else {
                    still_off(db, row, mean(r), now)?;
                }
            }
            Some(_) => {}
            None => {
                if r.calls >= MIN_CALLS
                    && b.calls >= MIN_BASE_CALLS
                    && mean(r) >= mean(&b) * SLOWER_TIMES
                    && mean(r) - mean(&b) >= SLOWER_BY_MS
                {
                    begins(db, &subject, SLOW, mean(&b), mean(r), now)?;
                }
            }
        }
        let rate = share(r.failed, r.requests);
        match off.get(&(subject.clone(), SERVER_ERROR.to_string())) {
            Some(row) if r.requests >= MIN_CALLS => {
                if rate <= read_mark(&row.mark).0 + 50 {
                    holds(db, &subject, SERVER_ERROR)?;
                } else {
                    still_off(db, row, rate, now)?;
                }
            }
            Some(_) => {}
            None => {
                let before = share(b.failed, b.requests);
                if r.failed >= MIN_FAILURES && rate >= before + ROUTE_WORSE_BY {
                    begins(db, &subject, SERVER_ERROR, before, rate, now)?;
                }
            }
        }
    }
    Ok(())
}

fn check_tools(db: &Database, now: i64) -> Result<()> {
    let from = now - DAY;
    let base: HashMap<String, (i64, i64)> =
        self_watch::tool_calls(db, from - BASE_DAYS * DAY, from)?
            .into_iter()
            .map(|(t, calls, failed)| (t, (calls, failed)))
            .collect();
    let off = off_rows(db)?;
    for (tool, calls, failed) in self_watch::tool_calls(db, from, now + 1)? {
        let subject = format!("tool:{tool}");
        let rate = share(failed, calls);
        match off.get(&(subject.clone(), FAILING.to_string())) {
            Some(row) if calls >= MIN_TOOL_CALLS => {
                if rate <= read_mark(&row.mark).0 + 100 {
                    holds(db, &subject, FAILING)?;
                } else {
                    still_off(db, row, rate, now)?;
                }
            }
            Some(_) => {}
            None => {
                let (b_calls, b_failed) = base.get(&tool).copied().unwrap_or_default();
                let before = share(b_failed, b_calls);
                if calls >= MIN_TOOL_CALLS
                    && b_calls >= MIN_TOOL_CALLS
                    && failed >= MIN_FAILURES
                    && rate >= before + TOOL_WORSE_BY
                {
                    begins(db, &subject, FAILING, before, rate, now)?;
                }
            }
        }
    }
    Ok(())
}

/// Lets go of a slowdown or a failure that nothing has used for a week.
fn drop_stale(db: &Database, now: i64) -> Result<()> {
    let used: HashSet<String> = self_watch::route_times(db, now - STALE_AFTER, now + HOUR)?
        .into_iter()
        .map(|(route, _)| format!("route:{route}"))
        .chain(
            self_watch::tool_calls(db, now - STALE_AFTER, now + 1)?
                .into_iter()
                .map(|(tool, _, _)| format!("tool:{tool}")),
        )
        .collect();
    for (subject, aspect) in off_rows(db)?.into_keys() {
        if !FAULT_KINDS.contains(&aspect.as_str()) && !used.contains(&subject) {
            holds(db, &subject, &aspect)?;
        }
    }
    Ok(())
}

fn times(n: i64) -> String {
    match n {
        1 => "once".into(),
        2 => "twice".into(),
        n => format!("{n} times"),
    }
}

fn secs(ms: i64) -> String {
    format!("{}.{} s", ms / 1000, (ms % 1000) / 100)
}

fn percent(thousandths: i64) -> String {
    format!("{}%", (thousandths + 5) / 10)
}

/// One line about one thing, in plain words. The message of an error is left to [`view`].
fn line(off: &kept::Off, fault: Option<&Fault>) -> String {
    let (base, value) = read_mark(&off.mark);
    let name = off
        .subject
        .split_once(':')
        .map_or(off.subject.as_str(), |(_, n)| n);
    let from = |f: &Fault| format!("{}, first on {}", f.place, f.first_build);
    match (off.aspect.as_str(), fault) {
        (CRASH, Some(f)) => format!("HQ hit a bug {}: {}.", times(f.count), from(f)),
        // The app's freeze watcher says so in `what`; it did not stop (`StallWatch.kt`).
        (APP_CRASH, Some(f)) if f.what.starts_with("App froze") => {
            format!("The phone app froze {}: {}.", times(f.count), from(f))
        }
        // The app speaks for HQ here, which cannot say that it stopped (`FaultReports.kt`).
        (APP_CRASH, Some(f)) if f.what == "HQ stopped" => {
            format!(
                "HQ on the phone stopped by itself {}: {}.",
                times(f.count),
                from(f)
            )
        }
        (APP_CRASH, Some(f)) if f.what == "HQ slow to start" => {
            format!(
                "HQ on the phone was slow to start {}: {}.",
                times(f.count),
                from(f)
            )
        }
        (APP_CRASH, Some(f)) => format!("The phone app stopped {}: {}.", times(f.count), from(f)),
        (WEB_ERROR, Some(f)) => format!("A page failed {}: {}.", times(f.count), from(f)),
        (SLOW, _) => format!(
            "{name} now takes {}, it took {} the week before.",
            secs(value),
            secs(base)
        ),
        (SERVER_ERROR, _) => format!(
            "{name} fails {} of the time, it was {}.",
            percent(value),
            percent(base)
        ),
        (FAILING, _) => format!(
            "The tool {name} fails {} of the time, it was {}.",
            percent(value),
            percent(base)
        ),
        _ => format!("{name} is not right."),
    }
}

fn faults_by_key(db: &Database, now: i64) -> Result<HashMap<(String, String), Fault>> {
    Ok(self_watch::faults(db, now - FAULT_WINDOW)?
        .into_iter()
        .map(|f| ((f.fingerprint.clone(), f.kind.clone()), f))
        .collect())
}

/// One notice about everything not yet told, at most one a day.
fn tell(db: &Database, now: i64) -> Result<()> {
    let off = kept::list(db, RESULT)?;
    if off.is_empty() {
        self_watch::expire_items(db, SELF_WATCH_SOURCE, ITEM_PREFIX, now)?;
        return Ok(());
    }
    let mut untold = Vec::new();
    for o in &off {
        if self_watch::told_at(db, &told_key(&o.aspect, &o.subject))?.is_none() {
            untold.push(o);
        }
    }
    let Some(first) = untold.first() else {
        return Ok(());
    };
    if self_watch::last_told(db, ITEM_PREFIX)?.is_some_and(|at| now - at < DAY) {
        return Ok(());
    }
    let faults = faults_by_key(db, now)?;
    let mut body: Vec<String> = untold
        .iter()
        .take(LINES)
        .map(|o| line(o, faults.get(&(o.subject.clone(), o.aspect.clone()))))
        .collect();
    if untold.len() > LINES {
        body.push(format!("And {} more.", untold.len() - LINES));
    }
    body.push(
        "Nothing was changed. Ask \"what is wrong with HQ?\" in chat for the details, or to have \
         a fix started."
            .into(),
    );
    let title = if untold.len() == 1 {
        "Something in HQ got worse".to_string()
    } else {
        format!("{} things in HQ got worse", untold.len())
    };
    let key = format!("{}:{}", told_key(&first.aspect, &first.subject), now / DAY);
    let item = ValueItem::new(SELF_WATCH_SOURCE, ValueKind::Fyi, title, body.join("\n"))
        .with_dedup_key(key.clone());
    hq_db::value_items::emit(db, &item)?;
    // Held back by the daily budget: said at a later pass.
    if self_watch::item_raised(db, SELF_WATCH_SOURCE, &key)? {
        for o in untold {
            self_watch::note_told(db, &told_key(&o.aspect, &o.subject), now)?;
        }
    }
    Ok(())
}

/// One pass: what is off now, then the notice.
pub fn pass(db: &Database, build: &str, now: i64) -> Result<()> {
    self_watch::note_build(db, build, now)?;
    check_faults(db, now)?;
    check_routes(db, now)?;
    check_tools(db, now)?;
    drop_stale(db, now)?;
    kept::note_checked(db, RESULT, now)?;
    tell(db, now)?;
    self_watch::prune(db, now)
}

/// The commonest reason `tool` failed in the last day, with what varies or was quoted taken out.
fn commonest_reason(db: &Database, tool: &str, now: i64) -> Option<String> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    for message in self_watch::tool_errors(db, tool, now - DAY, now + 1).ok()? {
        let reason = hq_db::tool_failures::signature(&without_quoted(&message));
        if !reason.is_empty() {
            *seen.entry(clip(&reason, MAX_WHAT)).or_default() += 1;
        }
    }
    seen.into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(&a.0)))
        .map(|(reason, _)| reason)
}

/// The result as it stands, for `host_overview`: `None` before the first check. It is what a
/// helper needs to find the fault and to know when it is fixed.
pub fn view(db: &Database, now: i64) -> Option<Value> {
    let checked = kept::checked_at(db, RESULT).ok()??;
    let faults = faults_by_key(db, now).ok()?;
    let off: Vec<Value> = kept::list(db, RESULT)
        .ok()?
        .iter()
        .map(|o| {
            let fault = faults.get(&(o.subject.clone(), o.aspect.clone()));
            let fixed_when = if FAULT_KINDS.contains(&o.aspect.as_str()) {
                "not seen for two days, one of them on a newer build"
            } else {
                "a day's readings are back near the week before"
            };
            let mut row = json!({
                "fingerprint": fingerprint(&[&o.aspect, &o.subject]),
                "kind": o.aspect,
                "problem": line(o, fault),
                "for_hours": (now - o.since).max(0) / HOUR,
                "fixed_when": fixed_when,
            });
            if o.aspect == FAILING
                && let Some(tool) = o.subject.strip_prefix("tool:")
                && let Some(reason) = commonest_reason(db, tool, now)
            {
                row["error"] = json!(reason);
            }
            if let Some(f) = fault {
                row["place"] = json!(f.place);
                row["error"] = json!(f.what);
                row["count"] = json!(f.count);
                row["first_build"] = json!(f.first_build);
                row["last_build"] = json!(f.last_build);
            }
            row
        })
        .collect();
    Some(json!({
        "result": STATEMENT,
        "holds": (now - checked <= HOUR).then_some(off.is_empty()),
        "checked_minutes_ago": (now - checked).max(0) / 60,
        "not_holding": off,
    }))
}

#[cfg(test)]
mod tests;
