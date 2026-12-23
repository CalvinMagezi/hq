//! Copying each account's calendar into `calendar_events`, for a window around today.
//!
//! A window is read whole each time: a moved event is updated in place by its id and a cancelled
//! one disappears. A computer cuts long output, so a window that does not fit is read in halves
//! rather than paged (a page token on a command line or in the output looks like a secret to the
//! host's scrubber).

use std::collections::HashMap;

use anyhow::{Result, bail};
use chrono::{DateTime, Duration, NaiveDate, SecondsFormat, TimeZone, Utc};
use hq_core::briefs::MeetingRef;
use hq_core::config::IntakeAccount;
use hq_core::intake::{MEETINGS_FOLDER, normalise_title};
use hq_db::calendar::{self, Event};
use hq_db::{Database, owner_prefs};
use serde_json::{Value, json};

use super::gws::Gws;

/// Days before today kept in the window, and days ahead.
pub const DAYS_BACK: i64 = 1;
pub const DAYS_AHEAD: i64 = 14;
/// Events that ended longer ago than this are dropped from the device.
const KEEP_DAYS: i64 = 30;
/// Most calls for one account in one pull.
const MAX_CALLS: usize = 16;
const PAGE: u32 = 100;
const TITLE_CHARS: usize = 120;
const NAME_CHARS: usize = 80;
const LINK_CHARS: usize = 500;
const MAX_ATTENDEES: usize = 50;
const FIELDS: &str = "nextPageToken,items(id,recurringEventId,status,summary,htmlLink,start,end,\
attendees(displayName,email,self,resource,responseStatus))";

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Pulled {
    pub events: usize,
    pub removed: usize,
    /// Accounts that could not be read, and why.
    pub failed: Vec<(String, String)>,
}

/// When the owner's local day `date` began.
pub fn day_start(db: &Database, date: NaiveDate) -> DateTime<Utc> {
    let midnight = date.and_time(chrono::NaiveTime::MIN);
    let at = match owner_prefs::timezone(db) {
        Some(tz) => tz
            .from_local_datetime(&midnight)
            .earliest()
            .map(|t| t.with_timezone(&Utc)),
        None => chrono::Local
            .from_local_datetime(&midnight)
            .earliest()
            .map(|t| t.with_timezone(&Utc)),
    };
    at.unwrap_or_else(|| midnight.and_utc())
}

fn args(from: DateTime<Utc>, to: DateTime<Utc>) -> Vec<String> {
    let params = json!({
        "calendarId": "primary",
        "timeMin": from.to_rfc3339_opts(SecondsFormat::Secs, true),
        "timeMax": to.to_rfc3339_opts(SecondsFormat::Secs, true),
        "singleEvents": true,
        "orderBy": "startTime",
        "maxResults": PAGE,
        "fields": FIELDS,
    });
    ["calendar", "events", "list", "--params"]
        .into_iter()
        .map(String::from)
        .chain([params.to_string()])
        .collect()
}

/// The JSON object in what `gws` printed, past any notice before it.
pub(super) fn json_of(stdout: &str) -> Option<Value> {
    let start = stdout.find('{')?;
    serde_json::from_str(stdout[start..].trim_end()).ok()
}

/// Every event of the window, and whether that is all of them.
async fn list<G: Gws + ?Sized>(
    gws: &G,
    account: &IntakeAccount,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> Result<(Vec<Value>, bool)> {
    let mut todo = vec![(from, to)];
    let mut items = Vec::new();
    let mut complete = true;
    let mut calls = 0;
    while let Some((a, b)) = todo.pop() {
        if calls == MAX_CALLS {
            complete = false;
            break;
        }
        calls += 1;
        let out = gws.run(account, &args(a, b)).await?;
        let answer = json_of(&out.stdout);
        if answer.is_none() && !out.truncated {
            bail!("gws did not answer with calendar events");
        }
        let whole = !out.truncated
            && answer
                .as_ref()
                .is_some_and(|v| v.get("nextPageToken").is_none());
        if !whole && b - a > Duration::days(1) {
            let middle = a + (b - a) / 2;
            todo.push((middle, b));
            todo.push((a, middle));
            continue;
        }
        complete &= whole;
        if let Some(Value::Array(found)) =
            answer.and_then(|mut v| v.get_mut("items").map(Value::take))
        {
            items.extend(found);
        }
    }
    Ok((items, complete))
}

fn line(s: &str, max: usize) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !c.is_control())
        .take(max)
        .collect()
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn flag(v: &Value, key: &str) -> bool {
    v.get(key).and_then(Value::as_bool).unwrap_or(false)
}

/// A start or end: the instant, and whether it is a whole day.
fn moment(db: &Database, v: &Value) -> Option<(i64, bool)> {
    if let Ok(t) = DateTime::parse_from_rfc3339(text(v, "dateTime")) {
        return Some((t.timestamp(), false));
    }
    let date = NaiveDate::parse_from_str(text(v, "date"), "%Y-%m-%d").ok()?;
    Some((day_start(db, date).timestamp(), true))
}

/// Names only: an address is never kept.
fn name_of(a: &Value) -> String {
    let shown = text(a, "displayName");
    let name = if shown.is_empty() || shown.contains('@') {
        let email = if shown.is_empty() {
            text(a, "email")
        } else {
            shown
        };
        email.split('@').next().unwrap_or_default()
    } else {
        shown
    };
    line(name, NAME_CHARS)
}

/// One event as stored, or `None` for one that is cancelled, declined or unreadable.
fn event(db: &Database, account: &str, v: &Value) -> Option<Event> {
    let id = text(v, "id");
    if id.is_empty() || text(v, "status") == "cancelled" {
        return None;
    }
    let people: &[Value] = v
        .get("attendees")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice);
    if people
        .iter()
        .any(|a| flag(a, "self") && text(a, "responseStatus") == "declined")
    {
        return None;
    }
    let (starts_at, all_day) = moment(db, v.get("start")?)?;
    let (ends_at, _) = moment(db, v.get("end")?)?;
    Some(Event {
        account: account.to_string(),
        event_id: id.to_string(),
        series_id: text(v, "recurringEventId").to_string(),
        title: line(text(v, "summary"), TITLE_CHARS),
        starts_at,
        ends_at: ends_at.max(starts_at + 1),
        all_day,
        attendees: people
            .iter()
            .filter(|a| !flag(a, "resource"))
            .map(name_of)
            .filter(|n| !n.is_empty())
            .take(MAX_ATTENDEES)
            .collect(),
        link: line(text(v, "htmlLink"), LINK_CHARS),
    })
}

/// Reads every account's window and stores it. One account failing does not stop the others, and
/// keeps what it had.
pub async fn pull<G: Gws + ?Sized>(
    db: &Database,
    gws: &G,
    accounts: &[IntakeAccount],
    now: DateTime<Utc>,
) -> Result<Pulled> {
    let today = match owner_prefs::timezone(db) {
        Some(tz) => now.with_timezone(&tz).date_naive(),
        None => now.with_timezone(&chrono::Local).date_naive(),
    };
    let from = day_start(db, today - Duration::days(DAYS_BACK));
    let to = day_start(db, today + Duration::days(DAYS_AHEAD + 1));
    let mut out = Pulled::default();
    for account in accounts {
        let (items, complete) = match list(gws, account, from, to).await {
            Ok(found) => found,
            Err(e) => {
                out.failed.push((account.label.clone(), format!("{e:#}")));
                continue;
            }
        };
        // An event that spans two halves is returned by both.
        let events: Vec<Event> = items
            .iter()
            .filter_map(|v| event(db, &account.label, v))
            .map(|e| (e.event_id.clone(), e))
            .collect::<HashMap<_, _>>()
            .into_values()
            .collect();
        out.events += events.len();
        out.removed += db.with_conn(|c| {
            calendar::replace_window(
                c,
                &account.label,
                from.timestamp(),
                to.timestamp(),
                &events,
                complete,
                now.timestamp(),
            )
        })?;
    }
    let labels: Vec<&str> = accounts.iter().map(|a| a.label.as_str()).collect();
    let cutoff = (now - Duration::days(KEEP_DAYS)).timestamp();
    db.with_conn(|c| calendar::prune(c, cutoff, &labels))?;
    Ok(out)
}

/// Today's timed events for the morning brief, earliest first, each with the newest note of an
/// earlier meeting of the same title. One meeting on two accounts is listed once.
pub fn meetings_on(
    db: &Database,
    vault_path: &std::path::Path,
    today: NaiveDate,
) -> Result<Vec<MeetingRef>> {
    let from = day_start(db, today).timestamp();
    let to = day_start(db, today + Duration::days(1)).timestamp();
    let events = db.with_conn(|c| calendar::between(c, from, to))?;
    let timed: Vec<&Event> = events
        .iter()
        .filter(|e| !e.all_day && e.starts_at >= from)
        .collect();
    if timed.is_empty() {
        return Ok(Vec::new());
    }
    let notes = latest_notes(vault_path, today);
    let tz = owner_prefs::timezone(db);
    let mut seen = std::collections::HashSet::new();
    Ok(timed
        .into_iter()
        .filter(|e| seen.insert((e.starts_at, normalise_title(&e.title))))
        .filter_map(|e| {
            let at = DateTime::from_timestamp(e.starts_at, 0)?;
            let at = match tz {
                Some(tz) => at.with_timezone(&tz).format("%H:%M").to_string(),
                None => at.with_timezone(&chrono::Local).format("%H:%M").to_string(),
            };
            Some(MeetingRef {
                event_id: e.event_id.clone(),
                at,
                title: e.title.clone(),
                last_notes: notes
                    .get(&normalise_title(&e.title))
                    .map(|(day, path)| (path.clone(), day.format("%-d %b").to_string())),
            })
        })
        .collect())
}

/// The newest meeting note before `today` for each title, from the notes' file names
/// (`YYYY-MM-DD - <title>.md`).
fn latest_notes(
    vault_path: &std::path::Path,
    today: NaiveDate,
) -> HashMap<String, (NaiveDate, String)> {
    let mut latest: HashMap<String, (NaiveDate, String)> = HashMap::new();
    let Ok(entries) = std::fs::read_dir(vault_path.join(MEETINGS_FOLDER)) else {
        return latest;
    };
    for name in entries.filter_map(|e| e.ok()?.file_name().into_string().ok()) {
        let Some((day, title)) = name
            .strip_suffix(".md")
            .and_then(|stem| stem.split_once(" - "))
        else {
            continue;
        };
        let Ok(day) = NaiveDate::parse_from_str(day, "%Y-%m-%d") else {
            continue;
        };
        let key = normalise_title(title);
        if day < today && !key.is_empty() && latest.get(&key).is_none_or(|(d, _)| *d < day) {
            latest.insert(key, (day, format!("{MEETINGS_FOLDER}/{name}")));
        }
    }
    latest
}
