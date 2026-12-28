//! One look at what a watch follows, and whether what it saw is news.
//!
//! What a look keeps between passes is hashes, ids and flags: never the text of a page, a mail or
//! a note. The hash is our own FNV-1a, because the standard library's may change between releases
//! and every watch would then see its page "change".

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use hq_core::watch::{ComputerWhen, PageWhen, Spec, WatchApps, WatchWeb};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::agent_host::{ExecAsk, Host};
use crate::credential_move;

/// Opens a computer by name (`None` is the default one).
pub type Resolve = Arc<dyn Fn(Option<&str>) -> Result<Host> + Send + Sync>;

/// Everything a look needs.
pub struct Senses {
    pub web: Arc<dyn WatchWeb>,
    pub vault: std::path::PathBuf,
    pub resolve: Resolve,
    pub apps: Arc<dyn WatchApps>,
}

/// Lines of one page that are compared.
const MAX_LINES: usize = 3000;
/// Mail ids remembered.
const MAX_MAIL_IDS: usize = 500;
/// Files of one watched folder.
const MAX_FILES: usize = 5000;
/// Looks in a row before a site or computer is called gone.
const DOWN_AFTER: u32 = 3;
/// How soon to look again to confirm something odd.
pub const CONFIRM_SECS: i64 = 2 * 60;

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    /// Sorted hashes of the page's lines as last accepted.
    lines: Option<Vec<u64>>,
    /// Lines added and gone on one read, waiting for a second read to agree.
    pending: Option<(Vec<u64>, Vec<u64>)>,
    /// Whether the phrase was on the page.
    present: Option<bool>,
    /// The phrase was missing on one read, waiting for a second.
    going: bool,
    /// Looks in a row that found nothing answering.
    down: u32,
    /// The owner was told it is down.
    told_down: bool,
    /// Whether the computer answered.
    online: Option<bool>,
    mail: Option<Vec<String>>,
    print: Option<u64>,
    /// Files that hold a password or key, as hashes of their paths, with how many each holds.
    passwords: Option<BTreeMap<u64, u32>>,
}

impl State {
    pub fn parse(json: &str) -> Self {
        serde_json::from_str(json).unwrap_or_default()
    }

    /// Files a `passwords` watch starts from.
    pub fn files_with_passwords(&self) -> usize {
        self.passwords.as_ref().map_or(0, BTreeMap::len)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".into())
    }
}

/// What one look found.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Seen {
    /// What happened, in words with nothing from the page or message, when the watch fires.
    pub fired: Option<String>,
    /// Look again this soon instead of at the usual time.
    pub again_in: Option<i64>,
}

fn fired(words: impl Into<String>) -> Seen {
    Seen {
        fired: Some(words.into()),
        again_in: None,
    }
}

fn soon() -> Seen {
    Seen {
        fired: None,
        again_in: Some(CONFIRM_SECS),
    }
}

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// A line as it is compared: runs of space as one.
fn squeeze(line: &str) -> String {
    line.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn line_hashes(text: &str) -> Vec<u64> {
    let mut out: Vec<u64> = text
        .lines()
        .map(squeeze)
        .filter(|l| !l.is_empty())
        .take(MAX_LINES)
        .map(|l| fnv(l.as_bytes()))
        .collect();
    out.sort_unstable();
    out.dedup();
    out
}

fn minus(a: &[u64], b: &[u64]) -> Vec<u64> {
    a.iter()
        .copied()
        .filter(|h| b.binary_search(h).is_err())
        .collect()
}

fn holds(text: &str, phrase: &str) -> bool {
    squeeze(text)
        .to_lowercase()
        .contains(&squeeze(phrase).to_lowercase())
}

fn count(n: usize, one: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {one}s")
    }
}

/// Looks once. `state` is updated only as far as the look succeeded. The first look of a new watch
/// takes what it sees as the starting point and fires nothing.
pub fn look(spec: &Spec, state: &mut State, senses: &Senses) -> Result<Seen, String> {
    match spec {
        Spec::Page { url, when, phrase } => page(
            url,
            *when,
            phrase.as_deref().unwrap_or_default(),
            state,
            senses,
        ),
        Spec::Site { url } => Ok(site(senses.web.site(url)?, state)),
        Spec::Mail { query, host } => Ok(mail(mail_ids(senses, host.as_deref(), query)?, state)),
        Spec::Connected {
            server,
            tool,
            input,
        } => {
            let answer = senses.apps.read(server, tool, input)?;
            Ok(listed_news(item_ids(&answer)?, state))
        }
        Spec::Computer { host, when } => {
            let computer = (senses.resolve)(Some(host)).map_err(|e| e.to_string())?;
            Ok(reachable(computer.version().is_ok(), *when, state))
        }
        Spec::Note { path } => Ok(note(fingerprint(&senses.vault, path)?, state)),
        Spec::Passwords { path, host } => {
            let computer = (senses.resolve)(host.as_deref()).map_err(|e| e.to_string())?;
            let (files, finished) =
                credential_move::sweep::marks(&computer, path).map_err(|e| e.to_string())?;
            passwords(files, finished, state)
        }
        Spec::Sms { .. } | Spec::Notification { .. } | Spec::Battery { .. } => {
            Err("only the phone can see this".into())
        }
    }
}

/// Why a new watch would be pointless: what it waits for is already so. Call after the first look.
pub fn already(spec: &Spec, state: &State) -> Option<&'static str> {
    match spec {
        Spec::Page {
            when: PageWhen::Appears,
            ..
        } if state.present == Some(true) => Some("those words are already on the page"),
        Spec::Page {
            when: PageWhen::Disappears,
            ..
        } if state.present == Some(false) => Some("those words are not on the page now"),
        Spec::Computer {
            when: ComputerWhen::Online,
            ..
        } if state.online == Some(true) => Some("that computer is answering right now"),
        _ => None,
    }
}

fn page(
    url: &str,
    when: PageWhen,
    phrase: &str,
    state: &mut State,
    senses: &Senses,
) -> Result<Seen, String> {
    let read = senses
        .web
        .page(url, state.etag.as_deref(), state.last_modified.as_deref())?;
    if read.not_modified {
        // The copy read last time still stands, so a change waiting on a second read has it.
        return Ok(match (state.pending.take(), state.going) {
            (Some((added, gone)), _) => {
                accept(state, &added, &gone);
                changed(added.len(), gone.len())
            }
            (None, true) => {
                state.going = false;
                state.present = Some(false);
                fired("the words are gone from the page")
            }
            _ => Seen::default(),
        });
    }
    if read.text.trim().is_empty() {
        return Err("the page has no readable text".into());
    }
    state.etag = read.etag;
    state.last_modified = read.last_modified;
    match when {
        PageWhen::Changes => Ok(compare(line_hashes(&read.text), state)),
        PageWhen::Appears => {
            let now = holds(&read.text, phrase);
            let before = state.present.replace(now);
            Ok(match (before, now) {
                (Some(false), true) => fired("the words are on the page now"),
                _ => Seen::default(),
            })
        }
        PageWhen::Disappears => {
            let now = holds(&read.text, phrase);
            match (state.present, now) {
                // A half-loaded or error page lacks any phrase: it takes two reads to say so.
                (Some(true), false) if !state.going => {
                    state.going = true;
                    Ok(soon())
                }
                (Some(true), false) => {
                    state.going = false;
                    state.present = Some(false);
                    Ok(fired("the words are gone from the page"))
                }
                _ => {
                    state.going = false;
                    state.present = Some(now);
                    Ok(Seen::default())
                }
            }
        }
    }
}

fn changed(added: usize, gone: usize) -> Seen {
    fired(format!(
        "the page changed ({} new, {gone} gone)",
        count(added, "line")
    ))
}

fn accept(state: &mut State, added: &[u64], gone: &[u64]) {
    if let Some(lines) = state.lines.as_mut() {
        lines.retain(|h| !gone.contains(h));
        lines.extend_from_slice(added);
        lines.sort_unstable();
        lines.dedup();
    }
}

/// A change counts once a second read agrees. New lines must be the same ones both times. A clock
/// or a rotating banner brings different lines on every read: those replace as many old lines as
/// they add, so only lines that went beyond that count as gone.
fn compare(now: Vec<u64>, state: &mut State) -> Seen {
    let Some(base) = state.lines.as_ref() else {
        state.lines = Some(now);
        return Seen::default();
    };
    let added = minus(&now, base);
    let gone = minus(base, &now);
    if added.is_empty() && gone.is_empty() {
        state.pending = None;
        return Seen::default();
    }
    let Some((was_added, was_gone)) = state.pending.take() else {
        state.pending = Some((added, gone));
        return soon();
    };
    let stayed = added.iter().filter(|h| was_added.contains(h)).count();
    let churn = added.len() - stayed;
    let still_gone = gone.iter().filter(|h| was_gone.contains(h)).count();
    let lost = still_gone.saturating_sub(churn);
    if stayed > 0 || lost > 0 {
        state.lines = Some(now);
        return changed(stayed, lost);
    }
    // Still unsettled: compare the next read with this one, at the usual pace, so a page that only
    // churns is not read every few minutes without end.
    state.pending = Some((added, gone));
    Seen::default()
}

fn site(up: bool, state: &mut State) -> Seen {
    if up {
        state.down = 0;
        if std::mem::take(&mut state.told_down) {
            return fired("it is answering again");
        }
        return Seen::default();
    }
    state.down = state.down.saturating_add(1);
    if state.told_down {
        Seen::default()
    } else if state.down >= DOWN_AFTER {
        state.told_down = true;
        fired("it has stopped answering")
    } else {
        soon()
    }
}

fn reachable(up: bool, when: ComputerWhen, state: &mut State) -> Seen {
    let before = state.online;
    match (when, up) {
        (ComputerWhen::Online, _) => {
            state.online = Some(up);
            if up && before == Some(false) {
                return fired("it is answering now");
            }
            Seen::default()
        }
        (ComputerWhen::Offline, true) => {
            state.online = Some(true);
            state.down = 0;
            Seen::default()
        }
        (ComputerWhen::Offline, false) => {
            state.down = state.down.saturating_add(1);
            if before == Some(false) {
                Seen::default()
            } else if state.down >= DOWN_AFTER {
                state.online = Some(false);
                fired("it has stopped answering")
            } else {
                soon()
            }
        }
    }
}

fn mail_ids(senses: &Senses, host: Option<&str>, query: &str) -> Result<Vec<String>, String> {
    let computer = (senses.resolve)(host).map_err(|e| e.to_string())?;
    let params = serde_json::json!({"userId": "me", "q": query, "maxResults": 50}).to_string();
    let out = computer
        .exec(&ExecAsk {
            argv: [
                "gws", "gmail", "users", "messages", "list", "--params", &params, "--format",
                "json",
            ]
            .map(str::to_string)
            .to_vec(),
            cwd: "/".into(),
            timeout_secs: Some(60),
            // Reading mail needs the computer's own gws sign-in; the command is fixed here and
            // the owner's search travels as data inside `--params`.
            wall: None,
        })
        .map_err(|e| e.to_string())?;
    if out.exit_code != Some(0) {
        return Err("the mail search failed on the computer (is gws signed in there?)".into());
    }
    let body: Value = serde_json::from_str(out.stdout.trim())
        .map_err(|_| "the mail search answered with something else than JSON".to_string())?;
    Ok(body
        .get("messages")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|m| m.get("id").and_then(Value::as_str))
        .map(str::to_string)
        .collect())
}

/// Keys that name one item of a list.
const ID_KEYS: &[&str] = &["messageId", "message_id", "id", "uid", "ticketId", "key"];

/// The ids of the items in any list in `answer`. A connected app's answer has no one shape, so an
/// item is an object in a list with one of [`ID_KEYS`]; headers are skipped, and an answer with no
/// list at all cannot be watched.
fn item_ids(answer: &Value) -> Result<Vec<String>, String> {
    fn walk(v: &Value, ids: &mut Vec<String>, lists: &mut usize) {
        match v {
            Value::Array(items) => {
                *lists += 1;
                for item in items {
                    let id = ID_KEYS.iter().find_map(|k| match item.get(*k) {
                        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
                        Some(Value::Number(n)) => Some(n.to_string()),
                        _ => None,
                    });
                    if let Some(id) = id {
                        ids.push(id);
                    }
                    walk(item, ids, lists);
                }
            }
            Value::Object(fields) => {
                for (name, v) in fields {
                    if name != "headers" {
                        walk(v, ids, lists);
                    }
                }
            }
            _ => {}
        }
    }
    let code = answer
        .pointer("/data/status/code")
        .or_else(|| answer.pointer("/status/code"))
        .and_then(Value::as_i64);
    if answer["status"] == "failure" || code.is_some_and(|c| c >= 400) {
        let said: String = answer.to_string().chars().take(300).collect();
        return Err(format!("the app refused the call: {said}"));
    }
    let (mut ids, mut lists) = (Vec::new(), 0);
    walk(answer, &mut ids, &mut lists);
    ids.truncate(MAX_MAIL_IDS);
    // Gmail leaves the list out when nothing matches.
    if lists == 0 && answer.get("resultSizeEstimate").is_none() {
        return Err(
            "the answer holds no list of items to compare: use the call that lists them".into(),
        );
    }
    Ok(ids)
}

/// Ids not seen before. The first look only takes note.
fn fresh(ids: Vec<String>, state: &mut State) -> usize {
    let Some(known) = state.mail.as_mut() else {
        state.mail = Some(ids);
        return 0;
    };
    let new: Vec<String> = ids.into_iter().filter(|i| !known.contains(i)).collect();
    let n = new.len();
    known.splice(0..0, new);
    known.truncate(MAX_MAIL_IDS);
    n
}

fn listed_news(ids: Vec<String>, state: &mut State) -> Seen {
    match fresh(ids, state) {
        0 => Seen::default(),
        1 => fired("something new is there"),
        n => fired(format!("{n} new things are there")),
    }
}

fn mail(ids: Vec<String>, state: &mut State) -> Seen {
    match fresh(ids, state) {
        0 => Seen::default(),
        1 => fired("a new message matches"),
        n => fired(format!("{n} new messages match")),
    }
}

/// Files that hold one now and did not, or hold more than they did. The first look has to come to the
/// end, or old files would be news later. A later one that ran out of time says nothing about the files
/// it did not come to, so those stay known, and with nothing new it counts as a look that failed: a
/// folder that never gets done must not pass for one with nothing in it.
fn passwords(now: BTreeMap<u64, u32>, finished: bool, state: &mut State) -> Result<Seen, String> {
    const UNFINISHED: &str =
        "that folder is too large to go through in the time there is; choose a smaller one";
    let Some(mut known) = state.passwords.take() else {
        if !finished {
            return Err(UNFINISHED.into());
        }
        state.passwords = Some(now);
        return Ok(Seen::default());
    };
    let more = |(file, count): &(&u64, &u32)| known.get(file).is_none_or(|k| k < count);
    let new = now.iter().filter(more).count();
    if finished {
        known = now;
    } else {
        known.extend(now);
    }
    state.passwords = Some(known);
    match new {
        0 if !finished => Err(UNFINISHED.into()),
        0 => Ok(Seen::default()),
        n => Ok(fired(format!(
            "{} with a new password or key in it. Ask me which, and I can move it to the Lockbox",
            count(n, "file")
        ))),
    }
}

/// A number that changes when the note, or any file in the folder, is written, added or removed.
/// `None` when there is nothing there.
fn fingerprint(vault: &Path, path: &str) -> Result<Option<u64>, String> {
    let root = vault.join(path);
    let inside = |p: &Path| {
        std::fs::canonicalize(p)
            .ok()
            .zip(std::fs::canonicalize(vault).ok())
            .is_some_and(|(p, v)| p.starts_with(v))
    };
    if !root.exists() {
        return Ok(None);
    }
    if !inside(&root) {
        return Err("that path leads out of the vault".into());
    }
    let mut files = Vec::new();
    let mut waiting = vec![root];
    while let Some(at) = waiting.pop() {
        let meta = std::fs::symlink_metadata(&at).map_err(|e| e.to_string())?;
        if meta.is_dir() {
            for entry in std::fs::read_dir(&at).map_err(|e| e.to_string())? {
                let entry = entry.map_err(|e| e.to_string())?;
                if !entry.file_name().to_string_lossy().starts_with('.') {
                    waiting.push(entry.path());
                }
            }
        } else if meta.is_file() {
            let changed = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos());
            files.push(format!(
                "{}\u{0}{changed}\u{0}{}",
                at.strip_prefix(vault).unwrap_or(&at).display(),
                meta.len()
            ));
            if files.len() > MAX_FILES {
                return Err("that folder holds too many files to watch".into());
            }
        }
    }
    files.sort_unstable();
    Ok(Some(fnv(files.join("\n").as_bytes())))
}

fn note(now: Option<u64>, state: &mut State) -> Seen {
    // 0 stands for "nothing there", so that a first look at a missing note still counts.
    let now = now.unwrap_or(0);
    match state.print.replace(now) {
        Some(before) if before != now => fired(if now == 0 {
            "it was removed"
        } else if before == 0 {
            "it was created"
        } else {
            "it changed"
        }),
        _ => Seen::default(),
    }
}
