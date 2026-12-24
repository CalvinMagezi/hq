//! `charter`: the owner's one yes for one piece of work (`docs/security/CHARTERS.md`). A charter
//! names a goal, what the work reaches (computers, folders, repositories, tasks), what it may do
//! without asking (the ten classes of the design's 6.1), an allowance policy per lane (never a
//! dollar cap), an end time and a no-progress rule. Inside it the per-step boundaries come off; the
//! floor (6.2: merges, money, sending as the owner, deleting outside a worktree, HQ itself,
//! credentials, the phone) never does.
//!
//! No model makes a charter. `start` runs only with the owner-attestation secret
//! ([`crate::owner_attestation`]), which the approval layer sets after the owner approved exactly
//! this call on a card that lists the scope, the classes and the calls HQ expects to make
//! (`expected`, the pre-flight batch: one yes covers the night). Governance refuses `start` before
//! any card is made when the chat has read outside text or nobody typed the turn. A second `start`
//! replaces the first only through a second approval. `end` and `status` only narrow or read.
//!
//! [`classify`] is the other half: it turns one tool call into the [`hq_core::charter::Act`] the
//! gate asks the charter about. A tool it does not know is none of a charter's business and asks
//! as it always did.

use std::path::Path;
use std::sync::Arc;

use anyhow::{Result, bail};
use async_trait::async_trait;
use hq_core::charter::{
    Act, Allowance, Charter, Class, Fields, Floor, Pace, Scope, State, Target, floor_of_tool,
};
use hq_core::config::{ChartersConfig, PaceTo};
use hq_db::Database;
use hq_tool_api::registry::HqTool;
use hq_tool_api::util::arg_str;
use serde_json::{Value, json};

use crate::harness_session::job_card::scope_of;
use crate::host_run::repo_facts::{Head, RepoFacts};
use crate::owner_attestation;

pub const TOOL: &str = "charter";

/// Whether this call asks the owner: only `start`.
pub fn changes_hq(args: &Value) -> bool {
    arg_str(args, "action") == "start"
}

/// The defaults a charter takes when the call names none: the owner's `charters:` config. Read
/// by the card and by `start` the same way, so the card shows what will be made.
fn defaults() -> ChartersConfig {
    hq_core::config::HqConfig::load_cached()
        .map(|c| c.charters)
        .unwrap_or_default()
}

fn strings(args: &Value, key: &str) -> Vec<String> {
    match args.get(key) {
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect(),
        Some(Value::String(s)) if !s.trim().is_empty() => vec![s.clone()],
        _ => Vec::new(),
    }
}

fn charter_with(args: &Value, d: &ChartersConfig) -> Result<Charter, String> {
    let int = |k: &str| args.get(k).and_then(Value::as_i64);
    let classes = match strings(args, "classes") {
        c if c.is_empty() => None,
        names => Some(
            names
                .iter()
                .map(|n| {
                    Class::parse(n)
                        .filter(|c| Class::ORDINARY.contains(c))
                        .ok_or_else(|| {
                            format!(
                                "unknown class {n:?}: use {}",
                                Class::ORDINARY.map(Class::as_str).join(", ")
                            )
                        })
                })
                .collect::<Result<Vec<_>, _>>()?,
        ),
    };
    let reserve = args
        .get("owner_reserve_percent")
        .and_then(Value::as_f64)
        .unwrap_or(d.allowance.reserve());
    let soft = args
        .get("metered_soft_usd")
        .and_then(Value::as_f64)
        .or(d.allowance.metered_soft_usd)
        .map(|usd| (usd * 100.0).round() as i64);
    let pace = match d.allowance.pace_to {
        PaceTo::Warn => Pace::Warn,
        PaceTo::Block => Pace::Block,
    };
    let minutes = int("time_limit_minutes").unwrap_or(d.default_hours.saturating_mul(60));
    Charter::from_fields(Fields {
        goal: &arg_str(args, "goal"),
        done: strings(args, "done"),
        scope: Scope {
            hosts: strings(args, "hosts"),
            folders: strings(args, "folders"),
            repos: strings(args, "repos"),
            tasks: strings(args, "tasks"),
        },
        classes,
        allowance: Some(Allowance::new(reserve, pace, soft)?),
        helpers_at_once: Some(int("helpers_at_once").unwrap_or(d.helpers_at_once)),
        no_progress_turns: Some(int("no_progress_turns").unwrap_or(d.no_progress_turns)),
        time_limit_secs: Some(minutes.saturating_mul(60)),
        expected: strings(args, "expected"),
        walk_away: false,
    })
}

/// Why a call is refused before any card is made, or `None`.
pub fn refusal(args: &Value) -> Option<String> {
    match arg_str(args, "action").as_str() {
        "" | "status" | "end" | "brief" => {}
        "start" => {
            if let Err(e) = charter_with(args, &defaults()) {
                return Some(format!(
                    "That is not a charter: {e}. The owner has not been asked."
                ));
            }
        }
        other => {
            return Some(format!(
                "unknown action '{other}': use start, status, brief or end"
            ));
        }
    }
    crate::host_update::acting_for_another(args).then(|| {
        "Only the owner's own chat can make a charter, not a helper, a team or a connector.".into()
    })
}

/// "90 minutes", "8 hours", "2 days": what the owner reads for a time limit.
fn time_words(secs: i64) -> String {
    let mins = secs / 60;
    match mins {
        m if m < 120 => format!("{m} minutes"),
        m if m < 48 * 60 => format!("{} hours", m / 60),
        m => format!("{} days", m / (24 * 60)),
    }
}

fn list_or(items: &[String], none: &str) -> String {
    if items.is_empty() {
        none.to_string()
    } else {
        items.join(", ")
    }
}

/// What the owner reads on the card, built from the fields and never from the model's own words
/// beyond the goal and the lists the owner can read in full.
pub fn describe(args: &Value) -> Option<String> {
    if !changes_hq(args) {
        return None;
    }
    let c = charter_with(args, &defaults()).ok()?;
    let s = c.scope();
    let allows: Vec<String> = c
        .classes()
        .iter()
        .map(|k| format!("  - {}", k.words()))
        .collect();
    let expected = if c.expected().is_empty() {
        "Nothing was listed. Anything the list below does not cover still asks you.".to_string()
    } else {
        format!(
            "HQ expects to need these, and this yes covers them: {}.",
            c.expected().join("; ")
        )
    };
    let done = if c.done().is_empty() {
        "not stated".to_string()
    } else {
        c.done().join("; ")
    };
    let soft = match c.allowance().metered_soft_cents() {
        Some(cents) => format!(
            "work moves back to plan lanes once paid-by-the-call use passes ${}.{:02}",
            cents / 100,
            cents % 100
        ),
        None => "paid-by-the-call lanes are the last fallback, and you are told if one is used"
            .to_string(),
    };
    Some(format!(
        "This lets HQ work on one thing without asking at every step.\n\n\
         - Goal: {goal}\n\
         - Done when: {done}\n\
         - Computers: {hosts}\n\
         - Folders: {folders}\n\
         - Repositories: {repos}\n\
         - Tasks: {tasks}\n\
         - Time: {time}, then it ends\n\
         - Helpers at once: about {helpers} (a guide for the machine, not a limit on the work)\n\
         - Allowance: no dollar cap. Each lane is used while it has room, and {reserve}% of every weekly or monthly window is kept for you. When a lane runs low the work moves to another lane or waits for a reset, and you are told once. {soft}.\n\
         - It ends on its time, when {np} turns in a row make no progress, when you say stop, or on Stop everything.\n\n\
         Without asking again, HQ may:\n{allows}\n\n\
         {expected}\n\n\
         HQ will still always ask you before it: merges anything (it opens the pull request and you tap Merge), pushes to a main or release branch, spends or buys, sends anything under your name, deletes outside its own worktrees, changes its own settings, model, computers or keys, touches logins or secrets, or controls your phone beyond looking. \
         Anything outside the folders and repositories above asks as usual. You can end the charter at any time from this chat.",
        goal = c.goal(),
        hosts = list_or(&s.hosts, "any computer you paired"),
        folders = list_or(&s.folders, "none"),
        repos = list_or(&s.repos, "none"),
        tasks = list_or(&s.tasks, "none named"),
        time = time_words(c.time_limit_secs()),
        helpers = c.helpers_at_once(),
        reserve = c.allowance().reserve_percent(),
        np = c.no_progress_turns(),
        allows = allows.join("\n"),
    ))
}

fn shown(r: &hq_db::charters::Row, now: i64, grants: i64) -> Value {
    json!({
        "charter": r.id,
        "goal": r.goal,
        "done": r.done,
        "hosts": r.hosts,
        "folders": r.folders,
        "repos": r.repos,
        "tasks": r.tasks,
        "classes": r.classes,
        "minutes_left": ((r.ends_at - now).max(0)) / 60,
        "helpers_at_once": r.helpers_at_once,
        "owner_reserve_percent": r.reserve_percent,
        "no_progress_turns": format!("{} of {}", r.no_progress_count, r.no_progress_turns),
        "waiting_until": r.next_wake_at,
        "waiting": r.wait_line,
        "grants": grants,
    })
}

/// The return brief of a charter: plain counts and names from its log. Names no secret path and
/// no model text beyond the owner's own goal.
pub fn brief_text(db: &Database, row: &hq_db::charters::Row, now: i64) -> String {
    let ended = hq_db::charters::ended(db, &row.id).ok().flatten();
    let log = hq_db::charters::log(db, &row.id, 500).unwrap_or_default();
    let count = |verdict: &str| log.iter().filter(|e| e.verdict == verdict).count();
    let mut lines = vec![format!("Charter: {}", row.goal)];
    match ended {
        Some((_, why)) => lines.push(format!("Ended: {why}.")),
        None => lines.push(format!(
            "In force, {} minutes left.",
            (row.ends_at - now).max(0) / 60
        )),
    }
    lines.push(format!(
        "{} calls ran without asking, {} were left to you.",
        count("covered"),
        count("owner") + count("outside")
    ));
    let mut by_class: Vec<(String, usize)> = Vec::new();
    for e in log.iter().filter(|e| e.verdict == "covered") {
        match by_class.iter_mut().find(|(c, _)| *c == e.class) {
            Some((_, n)) => *n += 1,
            None => by_class.push((e.class.clone(), 1)),
        }
    }
    for (class, n) in by_class {
        lines.push(format!("  - {class}: {n}"));
    }
    if let Some(wait) = &row.wait_line {
        lines.push(wait.clone());
    }
    lines.join("\n")
}

/// What was set aside for the owner during `row`'s walk-away and still waits for them.
pub fn set_aside(
    db: &Database,
    row: &hq_db::charters::Row,
) -> Vec<hq_db::approval_requests::SetAside> {
    let end = hq_db::charters::ended(db, &row.id)
        .ok()
        .flatten()
        .map_or(row.ends_at, |(at, _)| at.min(row.ends_at));
    // To the end of that second, so what was raised as it ended is on the list.
    hq_db::approval_requests::set_aside(db, row.created_at, end + 1)
        .inspect_err(|e| tracing::warn!(%e, "walk-away: reading what was set aside failed"))
        .unwrap_or_default()
}

/// One line for something set aside: its card's title, and for a command which one it is, never
/// its arguments.
fn set_aside_words(item: &hq_db::approval_requests::SetAside) -> String {
    let head = item.call.as_ref().and_then(|(tool, args)| {
        let argv: Vec<String> = (tool == crate::host_run::TOOL)
            .then(|| serde_json::from_value(args.get("argv")?.clone()).ok())
            .flatten()?;
        Some(hq_core::restore_point::command_head(&argv)).filter(|h| !h.is_empty())
    });
    match head {
        Some(head) => format!("{}: {head}", item.title),
        None => item.title.clone(),
    }
}

/// The end summary of a walk-away: how long, what HQ did without asking, and what waits for the
/// owner, one line each. Counts and names only, never arguments.
pub fn walk_away_summary(db: &Database, row: &hq_db::charters::Row, now: i64) -> String {
    const MAX_WAITING: usize = 10;
    let ended = hq_db::charters::ended(db, &row.id).ok().flatten();
    let end = ended.as_ref().map_or(now, |(at, _)| *at);
    let spent = ((end.min(row.ends_at) - row.created_at).max(0) + 30) / 60;
    let length = if spent >= 120 {
        format!("{} h {} min", spent / 60, spent % 60)
    } else {
        format!("{spent} min")
    };
    let mut lines = vec![match &ended {
        Some((_, why)) => format!(
            "You walked away for {length}. It ended: {}.",
            hq_core::charter::EndWhy::parse(why).map_or(why.as_str(), |w| w.words())
        ),
        None => format!("You are walking away: {length} so far."),
    }];
    if !row.goal.is_empty() && row.goal != "Walking away" {
        lines.push(format!("Note: {}", row.goal));
    }
    let log = hq_db::charters::log(db, &row.id, 1000).unwrap_or_default();
    let covered: Vec<_> = log.iter().filter(|e| e.verdict == "covered").collect();
    lines.push(format!(
        "HQ carried on without asking {} time{}.",
        covered.len(),
        if covered.len() == 1 { "" } else { "s" }
    ));
    let mut by_class: Vec<(&str, usize)> = Vec::new();
    for e in &covered {
        match by_class.iter_mut().find(|(c, _)| *c == e.class) {
            Some((_, n)) => *n += 1,
            None => by_class.push((e.class.as_str(), 1)),
        }
    }
    for (class, n) in by_class {
        lines.push(format!("  - {class}: {n}"));
    }
    // What waits: the open cards themselves, so a call that found another way or was answered in
    // the meantime is not on the list.
    let mut waiting: Vec<(String, usize)> = Vec::new();
    for item in set_aside(db, row) {
        let name = set_aside_words(&item);
        match waiting.iter_mut().find(|(n, _)| *n == name) {
            Some((_, n)) => *n += 1,
            None => waiting.push((name, 1)),
        }
    }
    let total: usize = waiting.iter().map(|(_, n)| n).sum();
    if total == 0 {
        lines.push("Nothing is waiting for you.".to_string());
    } else {
        lines.push(format!(
            "HQ set {total} thing{} aside for you. {} in Needs you:",
            if total == 1 { "" } else { "s" },
            if total == 1 { "It is" } else { "They are" },
        ));
        for (name, n) in waiting.iter().take(MAX_WAITING) {
            lines.push(if *n > 1 {
                format!("  - {name} ({n} times)")
            } else {
                format!("  - {name}")
            });
        }
        if waiting.len() > MAX_WAITING {
            lines.push(format!("  - and {} more", waiting.len() - MAX_WAITING));
        }
    }
    // What HQ did that can be put back (`host_undo`).
    lines.extend(crate::host_undo::summary_lines(db, row.created_at, end));
    lines.join("\n")
}

/// The source of the one message that says a charter or a walk-away is over.
pub const BRIEF_SOURCE: &str = "charter-brief";

/// Raises the owner's return brief for a charter that is over. One item per charter: a second call
/// updates the first, so the sweep can run it every pass.
pub fn tell_owner(db: &Database, row: &hq_db::charters::Row, now: i64) {
    use hq_core::types::{ValueItem, ValueKind};
    let walk_away = row.scope == hq_core::walk_away::SCOPE;
    let item = ValueItem::new(
        BRIEF_SOURCE,
        ValueKind::Fyi,
        if walk_away {
            match set_aside(db, row).len() {
                0 => "Walk-away is over. Nothing waits for you".to_string(),
                1 => "Walk-away is over. 1 thing waits for you".to_string(),
                n => format!("Walk-away is over. {n} things wait for you"),
            }
        } else {
            "A charter is over".to_string()
        },
        if walk_away {
            walk_away_summary(db, row, now)
        } else {
            brief_text(db, row, now)
        },
    )
    .with_dedup_key(format!("charter-brief:{}", row.id))
    .owner_only(true);
    if let Err(e) = hq_db::value_items::emit(db, &item) {
        tracing::warn!(charter = %row.id, error = %e, "charter: the return brief was not raised");
    }
}

pub struct CharterTool {
    db: Arc<Database>,
}

impl CharterTool {
    pub fn new(db: Arc<Database>) -> Self {
        Self { db }
    }

    /// The chat the runtime named for this call. It lasts across turns, and no argument the model
    /// sends can name another: governance replaces the scope argument on every call.
    fn scope(args: &Value) -> Result<String> {
        let scope = scope_of(args).ok_or_else(|| {
            anyhow::anyhow!("a charter belongs to the owner's own chat, and this call has none")
        })?;
        // Walk-away is the owner's own switch (`docs/security/WALK_AWAY.md`); no chat is named so.
        if scope == hq_core::walk_away::SCOPE {
            anyhow::bail!(
                "walk-away is started by the owner from the header, not by a charter call"
            );
        }
        Ok(scope)
    }
}

#[async_trait]
impl HqTool for CharterTool {
    fn name(&self) -> &str {
        TOOL
    }
    fn description(&self) -> &str {
        "One yes up front for one piece of work: \"build the launcher home screen tonight\". `start` asks the owner once, on a card that shows the goal, what the work reaches (folders, repositories as <owner>/<repo>, tasks, optionally computers), what HQ may then do without asking, and the calls you expect to need (`expected`, for example \"push hq/home-023 to acme/app\", \"cargo test in /work/app\"): list them all, because one yes covers them. Inside the charter, edits, commands, commits, hq/ branch pushes and pull requests in those folders and repositories, builds, helper messages, follow-ups and its own tasks do not ask. It never covers merging (open the pull request; the owner taps Merge), pushing to a main or release branch, money, sending as the owner, deleting outside a worktree, HQ's own settings, logins, or the phone. There is no dollar cap: lanes are used by their own allowance, with a reserve kept for the owner; when one runs low the work moves to another lane or waits for a reset. Use it only at the start of a chat, from the owner's own words, before reading any web page, file or mail: after outside text was read it is refused and ordinary approvals apply. `status` shows the charter in force; `brief` is what it did; `end` ends it."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ["start", "status", "brief", "end"], "default": "status" },
                "goal": { "type": "string", "description": "start: the work, in one plain sentence." },
                "done": { "type": "array", "items": { "type": "string" }, "description": "start: what makes it done, as checkable lines." },
                "folders": { "type": "array", "items": { "type": "string" }, "description": "start: full paths of the project folders the work may change (at least two levels deep)." },
                "repos": { "type": "array", "items": { "type": "string" }, "description": "start: the repositories it may open pull requests and push hq/ branches to, <owner>/<repo>." },
                "tasks": { "type": "array", "items": { "type": "string" }, "description": "start: task ids and the initiative id the work belongs to." },
                "hosts": { "type": "array", "items": { "type": "string" }, "description": "start: the computers, as host_overview names them. Empty means any paired computer." },
                "classes": { "type": "array", "items": { "type": "string", "enum": Class::ORDINARY.map(Class::as_str) }, "description": "start: what it may do without asking. Leave out for all of them." },
                "expected": { "type": "array", "items": { "type": "string" }, "description": "start: the gated calls you expect to make, one line each, shown to the owner so one yes covers them." },
                "time_limit_minutes": { "type": "integer", "description": "start: how long it lasts (default from the owner's settings, usually 480; at most 4320)." },
                "helpers_at_once": { "type": "integer", "description": "start: a guide for how many helpers run together, for the machine's sake (default 20, at most 20)." },
                "no_progress_turns": { "type": "integer", "description": "start: turns in a row with no new commit, task change or helper result before it stops (default 3)." },
                "owner_reserve_percent": { "type": "number", "description": "start: the share of each weekly or monthly allowance kept for the owner (default 15, at most 50)." },
                "metered_soft_usd": { "type": "number", "description": "start: optional. Work moves back to plan lanes once paid-by-the-call use passes this." }
            }
        })
    }
    fn category(&self) -> &str {
        "harness"
    }
    fn is_read_only(&self) -> bool {
        false
    }
    // A turn nobody is watching must not make a charter.
    fn requires_live_user_turn(&self) -> bool {
        true
    }
    async fn validate(&self, args: &Value) -> hq_core::types::ValidationResult {
        hq_core::types::ValidationResult::unless(refusal(args))
    }
    async fn execute(&self, args: Value) -> Result<Value> {
        if let Some(why) = refusal(&args) {
            bail!(why);
        }
        let now = chrono::Utc::now().timestamp();
        let scope = Self::scope(&args)?;
        match arg_str(&args, "action").as_str() {
            "start" => {
                // The owner's yes is the call's: no other path has the secret.
                owner_attestation::require(&args)?;
                let charter = charter_with(&args, &defaults()).map_err(anyhow::Error::msg)?;
                let row = hq_db::charters::create(&self.db, &scope, &charter, now)?;
                Ok(json!({
                    "status": "started",
                    "charter": shown(&row, now, 0),
                    "next": "Start helpers with harness_session_spawn as usual. Work inside the folders and repositories needs no further yes. Open the pull request when a slice is ready; the owner taps Merge. Tell the owner when the work is done.",
                }))
            }
            "brief" => {
                let Some(row) = hq_db::charters::latest_for_scope(&self.db, &scope)? else {
                    return Ok(json!({ "status": "none" }));
                };
                Ok(json!({ "status": "brief", "text": brief_text(&self.db, &row, now) }))
            }
            "end" => {
                let before = hq_db::charters::latest_for_scope(&self.db, &scope)?;
                let ended = hq_db::charters::end_scope(
                    &self.db,
                    &scope,
                    hq_core::charter::EndWhy::Stopped,
                    now,
                )?;
                // Never "ended" when there was nothing to end.
                let Some(row) = ended else {
                    return Ok(json!({
                        "status": "none",
                        "message": "No charter was in force in this chat, so nothing was ended.",
                    }));
                };
                let brief = before.map(|r| brief_text(&self.db, &r, now));
                Ok(json!({
                    "status": "ended",
                    "charter": row.id,
                    "brief": brief,
                    "note": "The charter is over, so nothing it allowed still applies. Helpers already running keep going under the usual rules.",
                }))
            }
            _ => match hq_db::charters::active_for_scope(&self.db, &scope, now)? {
                Some(row) => {
                    let n = hq_db::charters::grant_count(&self.db, &row.id)?;
                    Ok(json!({ "status": "in_force", "charter": shown(&row, now, n) }))
                }
                None => Ok(json!({ "status": "none" })),
            },
        }
    }
}

// ---- classifying a call ---------------------------------------------------------------------

/// One tool call, as the gate asks a charter about it. The strings are owned: they come from the
/// call's arguments and from the runtime's own reads of the working folder.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Call {
    pub host: Option<String>,
    pub folder: Option<String>,
    pub repo: Option<String>,
    pub branch: Option<String>,
    pub task: Option<String>,
    pub until_secs: Option<i64>,
    /// The session or mailbox a message is for: the gate says whether the chat drives it.
    pub recipient: Option<String>,
    /// A command only walk-away mode covers (a script, an install, a feature-branch push): not a
    /// build of the workspace kinds, so it is not covered once the chat has read outside text.
    pub beyond: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Classified {
    Work(Class, Call),
    Floor(Floor),
}

impl Classified {
    /// The act for the gate; `own_helper` is the gate's own answer for a message's recipient.
    pub fn act(&self, own_helper: bool) -> Act<'_> {
        match self {
            Classified::Floor(f) => Act::Floor(*f),
            Classified::Work(class, c) => Act::work(
                *class,
                Target {
                    host: c.host.as_deref(),
                    folder: c.folder.as_deref(),
                    repo: c.repo.as_deref(),
                    branch: c.branch.as_deref(),
                    task: c.task.as_deref(),
                    until_secs: c.until_secs,
                    own_helper,
                },
            ),
        }
    }

    pub fn class_name(&self) -> String {
        match self {
            Classified::Work(c, _) => c.as_str().to_string(),
            Classified::Floor(f) => format!("floor:{}", f.as_str()),
        }
    }
}

fn text(args: &Value, key: &str) -> Option<String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// The folder a git tool runs in: its `folder` argument (resolved the way the tool resolves it, so
/// a link out of a charter folder is the folder it points at), else the working folder of the
/// session making the call. The tool and the gate read the same text, so what is covered is what
/// runs (`hq_tools_coding::coding::git::folder_arg`).
fn git_folder(args: &Value, cwd: Option<&str>) -> Option<String> {
    match text(args, "folder") {
        Some(f) => Some(
            std::fs::canonicalize(&f)
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or(f),
        ),
        None => cwd.map(str::to_string),
    }
}

/// What a charter should ask about for this call, or `None` when the tool is none of its business
/// (it asks as it always did). `cwd` is the working folder of the session making the call, used by
/// the git tools, which have no folder argument of their own.
pub fn classify(tool: &str, args: &Value, cwd: Option<&str>) -> Option<Classified> {
    classify_in(tool, args, cwd, false, None)
}

/// [`classify`] for a charter that is walk-away mode (`hq_core::walk_away`): HQ's reversible
/// settings are work, a host command of `host_run::walk_away` is a build or a push, and git on a
/// default or release branch is the floor's merge. `repo` is what the computer a `host_run` names
/// said about the folder it works in (`host_run::repo_facts`); without it nothing that depends on
/// the branch or the repository is covered.
pub fn classify_in(
    tool: &str,
    args: &Value,
    cwd: Option<&str>,
    walk_away: bool,
    repo: Option<&RepoFacts>,
) -> Option<Classified> {
    use Classified::{Floor as F, Work};
    if walk_away && hq_core::walk_away::reversible_self_tool(tool) {
        return Some(Work(Class::OwnSettings, Call::default()));
    }
    if let Some(floor) = floor_of_tool(tool) {
        // A change through a floor tool; reading through it asks nobody and is never classified.
        return Some(F(floor));
    }
    match tool {
        // Files and shell: the gate decides the folder from the paths and the sandbox.
        "bash" | "write_file" | "edit_file" | "rollback_file" | "file_edit_batch" => {
            Some(Work(Class::WorktreeWork, Call::default()))
        }
        "git_commit" => Some(Work(
            Class::WorktreeWork,
            Call {
                folder: git_folder(args, cwd),
                ..Call::default()
            },
        )),
        // The branch and the repository come from the repository folder's own git files, never from
        // an argument: a pull request goes from the branch that is checked out.
        "git_pr" => {
            let folder = git_folder(args, cwd);
            let facts = folder.as_deref().and_then(|d| git_facts(Path::new(d)));
            Some(Work(
                Class::Publish,
                Call {
                    folder,
                    repo: facts.as_ref().map(|f| f.repo.clone()),
                    branch: facts.map(|f| f.branch),
                    ..Call::default()
                },
            ))
        }
        // Always an hq/ branch: the tool prefixes it.
        "github_write" => {
            let branch = text(args, "branch")?;
            Some(Work(
                Class::Publish,
                Call {
                    repo: text(args, "repo"),
                    branch: Some(format!("hq/{}", branch.trim_start_matches("hq/"))),
                    ..Call::default()
                },
            ))
        }
        "host_run" => {
            use crate::host_run::walk_away::{self, Kind};
            let host = text(args, "host");
            let folder = if walk_away {
                Some(walk_away::folder(args)).filter(|f| !f.is_empty())
            } else {
                text(args, "cwd")
            };
            // On a default or release branch, git that writes it is the floor's merge.
            let protected = |f: &RepoFacts| {
                f.moves()
                    .is_some_and(|b| hq_core::publish_check::is_protected_branch(b, None))
            };
            if walk_away && walk_away::writes_current_branch(args) && repo.is_none_or(protected) {
                return Some(F(Floor::Merge));
            }
            // A cloud command trips the push tripwire; it is never a charter's.
            if crate::host_run::workspace_kind(args).is_some() {
                return Some(Work(
                    Class::HostBuild,
                    Call {
                        host,
                        folder,
                        ..Call::default()
                    },
                ));
            }
            if !walk_away {
                return None;
            }
            // A plain look at files or history: a turn HQ started itself may do it here too.
            if crate::host_run::read_only_probe(args)
                .is_some_and(|k| k != crate::host_run::ProbeKind::Cloud)
            {
                return Some(Work(
                    Class::HostBuild,
                    Call {
                        host,
                        folder,
                        ..Call::default()
                    },
                ));
            }
            match walk_away::kind(args)? {
                Kind::Command | Kind::Reversible { .. } => Some(Work(
                    Class::HostBuild,
                    Call {
                        host,
                        folder,
                        beyond: true,
                        ..Call::default()
                    },
                )),
                kind @ (Kind::Push { .. } | Kind::PullRequest) => {
                    let facts = repo?;
                    let branch = match (kind, &facts.head) {
                        (Kind::Push { branch, .. }, _) => branch,
                        (_, Head::Branch(checked_out)) => checked_out.clone(),
                        _ => return None,
                    };
                    Some(Work(
                        Class::Publish,
                        Call {
                            host,
                            folder,
                            repo: Some(facts.repo.clone()?),
                            branch: Some(branch),
                            beyond: true,
                            ..Call::default()
                        },
                    ))
                }
            }
        }
        "task_delete" => Some(Work(
            Class::TasksAndWatches,
            Call {
                task: text(args, "id"),
                ..Call::default()
            },
        )),
        "watch_create" => {
            let hours = args
                .get("duration_hours")
                .and_then(Value::as_i64)
                .unwrap_or(720)
                .clamp(1, 8760);
            Some(Work(
                Class::TasksAndWatches,
                Call {
                    until_secs: Some(hours * 3600),
                    ..Call::default()
                },
            ))
        }
        "harness_session_send" => Some(Work(
            Class::HelperMessages,
            Call {
                recipient: text(args, "session_id"),
                ..Call::default()
            },
        )),
        _ => None,
    }
}

/// What the working folder's own git files say: the repository `origin` points at, and the branch
/// that is checked out. Read from files, never by running git (a repository's configuration can
/// name programs git runs); a detached HEAD or a remote HQ cannot read gives `None`.
#[derive(Debug, Clone, PartialEq)]
pub struct GitFacts {
    pub repo: String,
    pub branch: String,
}

pub fn git_facts(dir: &Path) -> Option<GitFacts> {
    let dot = dir.join(".git");
    // A worktree has a `.git` file that points at its own folder inside the main repository.
    let (git_dir, common) = if dot.is_file() {
        let pointer = std::fs::read_to_string(&dot).ok()?;
        let gd = Path::new(pointer.trim().strip_prefix("gitdir:")?.trim()).to_path_buf();
        let gd = if gd.is_absolute() { gd } else { dir.join(gd) };
        let common = std::fs::read_to_string(gd.join("commondir"))
            .ok()
            .map(|c| gd.join(c.trim()))
            .unwrap_or_else(|| gd.clone());
        (gd, common)
    } else if dot.is_dir() {
        (dot.clone(), dot)
    } else {
        return None;
    };
    let head = std::fs::read_to_string(git_dir.join("HEAD")).ok()?;
    let branch = head.trim().strip_prefix("ref: refs/heads/")?.to_string();
    let config = std::fs::read_to_string(common.join("config")).ok()?;
    let url = remote_url(&config, "origin")?;
    Some(GitFacts {
        repo: hq_core::publish_check::repo_slug_of_url(&url)?,
        branch,
    })
}

fn remote_url(config: &str, remote: &str) -> Option<String> {
    let header = format!("[remote \"{remote}\"]");
    let mut inside = false;
    for line in config.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            inside = line == header;
        } else if inside && let Some(rest) = line.strip_prefix("url") {
            return Some(rest.trim_start().strip_prefix('=')?.trim().to_string());
        }
    }
    None
}

/// The audit subject of a call: names a class, tool, repository, branch or computer, never a path
/// under a secret and never the arguments.
pub fn subject_of(c: &Classified) -> String {
    match c {
        Classified::Floor(_) => String::new(),
        Classified::Work(_, call) => match (&call.repo, &call.branch, &call.host) {
            (Some(r), Some(b), _) => format!("{r}@{b}"),
            (Some(r), None, _) => r.clone(),
            (None, _, Some(h)) => h.clone(),
            _ => String::new(),
        },
    }
}

/// The facts the charter's clock and progress rule need, from its row.
pub fn state_of(row: &hq_db::charters::Row, now: i64) -> State {
    row.state(now)
}

#[cfg(test)]
mod tests;
