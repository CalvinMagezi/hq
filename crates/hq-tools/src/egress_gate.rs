//! Applies the owner's folder rules (`egress.rules`, `hq_core::config::EgressConfig`) to what a
//! tool is about to read and to what it read, and writes each note handed over or held back to the
//! agent ledger (`hq_db::ledger`, kinds `sent` and `withheld`).
//!
//! Two doors use it: the MCP gateway for outside agents and helpers, and the native chat's governed
//! tools and pinned notes. It covers HQ's note tools. It is not a sandbox: a shell command can
//! still read the files (`docs/security/EGRESS.md` says what else is not covered).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use chrono::{Duration, Utc};
use hq_core::config::{Audience, EgressConfig};
use hq_db::{Connection, Database, ledger};
use serde_json::{Value, json};

/// Longest string taken for a note path.
const MAX_PATH_CHARS: usize = 400;
/// Arguments that name what a read tool will open.
const PATH_ARGS: [&str; 7] = [
    "path",
    "paths",
    "file_path",
    "from",
    "directory",
    "file",
    "ref",
];
/// Fields that say an object is about one note, so the whole object is held back with it.
const SUBJECT_FIELDS: [&str; 4] = ["path", "note_path", "from", "file"];
/// The tool categories whose results are note text or note names.
const NOTE_CATEGORIES: [&str; 3] = ["vault", "context", "memory"];
/// The raw file tools, which can be pointed at the vault.
const FILE_TOOLS: [&str; 4] = ["read", "grep", "find", "ls"];
/// The tool name pinned notes are recorded under.
const PROMPT: &str = "prompt";

/// Whether a result of this tool counts as note content leaving.
pub fn carries_notes(tool: &str, category: &str) -> bool {
    NOTE_CATEGORIES.contains(&category) || FILE_TOOLS.contains(&tool)
}

/// The notes one call handed over and held back.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Screened {
    pub sent: BTreeSet<String>,
    pub withheld: BTreeSet<String>,
    /// Something a rule covers was let through, because the audience is on its list.
    pub restricted: bool,
}

/// The rules as they apply to one audience.
pub struct Screen<'a> {
    pub rules: &'a EgressConfig,
    pub audience: &'a Audience,
    pub vault_root: Option<&'a Path>,
}

impl Screen<'_> {
    /// `raw` as a vault-relative path, when it can be one.
    fn relative(&self, raw: &str) -> Option<String> {
        let raw = raw.trim();
        let raw = raw.strip_prefix("vault:").unwrap_or(raw);
        if raw.is_empty() || raw.len() > MAX_PATH_CHARS || raw.contains('\n') {
            return None;
        }
        let path = Path::new(raw);
        if !path.is_absolute() {
            return Some(raw.to_string());
        }
        let root = self.vault_root?;
        let canonical = root.canonicalize().ok();
        path.strip_prefix(root)
            .ok()
            .or_else(|| path.strip_prefix(canonical.as_deref()?).ok())
            .map(|p| p.to_string_lossy().into_owned())
    }

    fn note(&self, raw: &str) -> Option<String> {
        self.relative(raw)
            .filter(|p| p.to_ascii_lowercase().ends_with(".md"))
    }

    /// Whether `path` may go to this audience, noting which way it went.
    fn admit(&self, path: &str, out: &mut Screened) -> bool {
        if self.rules.refusal(path, self.audience).is_some() {
            out.withheld.insert(path.to_string());
            return false;
        }
        out.restricted |= self.rules.rule_for(path).is_some();
        out.sent.insert(path.to_string());
        true
    }

    fn message(&self, path: &str) -> String {
        self.rules
            .refusal(path, self.audience)
            .map(|r| r.message())
            .unwrap_or_default()
    }

    /// Why a read with these arguments may not run at all, when one names a ruled folder or note.
    pub fn refuse_args(&self, args: &Value, out: &mut Screened) -> Option<String> {
        if self.rules.is_empty() {
            return None;
        }
        for key in PATH_ARGS {
            let values: Vec<&str> = match args.get(key) {
                Some(Value::String(s)) => vec![s],
                Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).collect(),
                _ => continue,
            };
            for path in values.into_iter().filter_map(|v| self.relative(v)) {
                if let Some(refusal) = self.rules.refusal(&path, self.audience) {
                    out.withheld.insert(path);
                    return Some(refusal.message());
                }
            }
        }
        None
    }

    /// Take out of a result what this audience may not read, and list the notes left in it.
    pub fn value(&self, value: &mut Value, out: &mut Screened) {
        match value {
            Value::Object(map) => {
                let subject = SUBJECT_FIELDS
                    .iter()
                    .find_map(|k| self.note(map.get(*k)?.as_str()?));
                if let Some(path) = subject
                    && !self.admit(&path, out)
                {
                    *value = json!({ "path": path, "withheld": self.message(&path) });
                    return;
                }
                map.values_mut().for_each(|v| self.value(v, out));
            }
            Value::Array(items) => items.iter_mut().for_each(|v| self.value(v, out)),
            Value::String(s) => {
                if let Some(path) = self.note(s)
                    && !self.admit(&path, out)
                {
                    *s = format!("({})", self.message(&path));
                }
            }
            _ => {}
        }
    }

    /// The same over a result's text: JSON is walked, other text loses the lines that start with a
    /// ruled note (the shape of a search over files). `Some` only when something was taken out.
    pub fn text(&self, text: &str, out: &mut Screened) -> Option<String> {
        let before = out.withheld.len();
        if let Ok(mut value) = serde_json::from_str::<Value>(text)
            && (value.is_object() || value.is_array())
        {
            self.value(&mut value, out);
            return (out.withheld.len() > before)
                .then(|| serde_json::to_string(&value).unwrap_or_default());
        }
        let mut why = None;
        let kept: Vec<&str> = text
            .lines()
            .filter(|line| {
                let head = line.split(':').next().unwrap_or(line);
                match self.note(head) {
                    Some(path) if !self.admit(&path, out) => {
                        why = Some(self.message(&path));
                        false
                    }
                    _ => true,
                }
            })
            .collect();
        why.map(|why| format!("{}\n({why})", kept.join("\n")))
    }
}

/// Who read, for the ledger rows of one call.
pub struct Who<'a> {
    pub actor: &'a str,
    pub trace_id: &'a str,
    pub tool: &'a str,
}

/// Write one row per note. `sent` rows are left out when nothing leaves this machine, and unless
/// `carries` says the result was note content. With `since`, a row already there is not repeated.
pub fn record(
    conn: &Connection,
    who: &Who<'_>,
    audience: &Audience,
    screened: &Screened,
    carries: bool,
    since: Option<&str>,
) -> anyhow::Result<()> {
    let to = audience.describe();
    let sent = screened
        .sent
        .iter()
        .filter(|_| carries && !audience.is_local())
        .map(|p| (p, false));
    for (path, withheld) in sent.chain(screened.withheld.iter().map(|p| (p, true))) {
        let row = ledger::Egress {
            actor: who.actor,
            trace_id: who.trace_id,
            tool: who.tool,
            to: &to,
            path,
            withheld,
        };
        if let Some(since) = since
            && ledger::egress_recorded(conn, &row, since)?
        {
            continue;
        }
        ledger::append_egress(conn, &row)?;
    }
    Ok(())
}

/// The start of the window in which a repeated read is not written again, so a busy agent costs
/// one row an hour for each note and not one a call.
pub fn recent() -> String {
    ledger::format_time(Utc::now() - Duration::hours(1))
}

/// The rules in the config file now, so a change applies to the next call.
pub fn current_rules() -> EgressConfig {
    hq_core::config::HqConfig::load_cached()
        .map(|c| c.egress)
        .unwrap_or_default()
}

/// The gate of one native chat session and its sub-agents' own tools.
pub struct Gate {
    rules: EgressConfig,
    audience: Audience,
    vault_root: PathBuf,
    db: Option<Arc<Database>>,
    trace_id: String,
    /// A ruled note was read in this session, by an audience allowed to.
    held: AtomicBool,
}

impl Gate {
    pub fn new(
        rules: EgressConfig,
        audience: Audience,
        vault_root: PathBuf,
        db: Option<Arc<Database>>,
    ) -> Self {
        Self {
            rules,
            audience,
            vault_root,
            db,
            trace_id: ledger::new_trace_id(),
            held: AtomicBool::new(false),
        }
    }

    /// Whether this session has read something a rule covers. What it read must then not be sent
    /// on to anyone else: no second opinion, no memory capture.
    pub fn holds_ruled_notes(&self) -> bool {
        self.held.load(Ordering::Relaxed)
    }

    fn screen(&self) -> Screen<'_> {
        Screen {
            rules: &self.rules,
            audience: &self.audience,
            vault_root: Some(&self.vault_root),
        }
    }

    fn write(&self, tool: &str, screened: &Screened, carries: bool, since: Option<&str>) {
        if screened.restricted {
            self.held.store(true, Ordering::Relaxed);
        }
        let Some(db) = &self.db else { return };
        let who = Who {
            actor: "hq",
            trace_id: &self.trace_id,
            tool,
        };
        if let Err(e) = db.with_conn(|c| record(c, &who, &self.audience, screened, carries, since))
        {
            tracing::warn!(error = %e, tool, "egress: the ledger row was not written");
        }
    }

    /// Before a read: `Some` is the answer to give instead of running it.
    pub fn refuse_read(&self, tool: &str, args: &Value) -> Option<String> {
        let mut screened = Screened::default();
        let why = self.screen().refuse_args(args, &mut screened)?;
        self.write(tool, &screened, false, Some(&recent()));
        Some(why)
    }

    /// After a read: rewrite `text` when part of it may not go to the model, and record the rest.
    pub fn after_read(&self, tool: &str, category: &str, text: &mut String) {
        let carries = carries_notes(tool, category);
        if !carries && self.rules.is_empty() {
            return;
        }
        let mut screened = Screened::default();
        if let Some(changed) = self.screen().text(text, &mut screened) {
            *text = changed;
        }
        self.write(tool, &screened, carries, Some(&recent()));
    }

    /// Whether a section of this note may join a message HQ looked up for, and record it.
    pub fn allows_looked_up(&self, path: &str) -> bool {
        let mut screened = Screened::default();
        let allowed = self.screen().admit(path, &mut screened);
        self.write("vault_lookup", &screened, true, Some(&recent()));
        allowed
    }

    /// Whether a pinned note may ride in the system prompt, recorded once a day.
    pub fn allows_pinned(&self, path: &str) -> bool {
        let mut screened = Screened::default();
        let allowed = self.screen().admit(path, &mut screened);
        let day_ago = ledger::format_time(Utc::now() - Duration::days(1));
        self.write(PROMPT, &screened, true, Some(&day_ago));
        allowed
    }
}

mod private;
pub use private::hold_private;
pub(crate) use private::marked_private;

#[cfg(test)]
mod tests;
