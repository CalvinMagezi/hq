//! Post-session skill review. One LLM call reads the session and the skills
//! loaded recently, then patches, extends or creates skills. A change that
//! passes the checks goes live with nobody in the loop: every change is
//! archived and audited, the owner gets one quiet FYI, and `hq skills revert`
//! undoes any of them. The checks look at the change itself, not at the
//! session that produced it (`skills::widening`, `skills::security_flags`, the
//! skill's fixtures). Only a change that widens what a skill may do waits in
//! `_proposed/`, as one item in Needs you that the owner approves or declines
//! (`hold`): wording that skips a check, a removed safety rule, a network
//! command, credentials or an address, a big rewrite, or a broken fixture.
//! `triage` re-screens what an earlier version held for a weaker reason.
//! `note` keeps what a session found out as a solution note, from the same call.

mod hold;
mod note;
mod quality;
mod retire;
mod triage;

pub use hold::{Answer, HOLD_SOURCE, answer_hold};
pub use triage::{Triage, triage};

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use hq_core::redact::redact_secrets;
use hq_core::types::{ChatMessage, SessionResult, ValueItem, ValueKind};
use hq_db::skill_invocations::{InvocationTrigger, RecentSkill, Used};
use hq_tools::skill_audit::{AuditEntry, Disposition, append_audit, audit_all, audit_history};
use hq_tools::skill_edit::{SkillEdit, edited_from, edited_text, is_managed, write_live};
use hq_tools::skill_model::parse::SkillDefinition;
use hq_tools::skill_model::parse::SkillProvenance;
use hq_tools::skill_model::parse::list_skills;
use hq_tools::skill_model::parse::parse_skill;
use hq_tools::skills::{
    added_text, blocks_adoption, holds_for_review, render_skill, security_flags, widening,
    write_proposal_text,
};
use serde::Deserialize;

/// Provenance marker on skills this reviewer wrote.
pub const REVIEWER: &str = hq_tools::skill_edit::REVIEWER;
/// Tool calls since the last review (or the agent's own `skill_manage` call)
/// before a session is worth reviewing on its own merits.
pub const MIN_TOOL_CALLS: u32 = 10;
/// Enough when a skill was loaded recently: the owner is often reacting to its output.
pub const LIGHT_MIN_TOOL_CALLS: u32 = 2;
/// How far back a loaded skill still counts as "in play" for a review.
pub const RECENT_SKILL_HOURS: u32 = 6;
const MAX_RECENT_SKILLS: u32 = 5;
/// A later review still reads the earlier messages, so a correction is not lost by waiting, and
/// each review is a model call of its own.
const LIGHT_REVIEW_GAP: Duration = Duration::from_secs(20 * 60);
/// `value_items.source_task` for the FYI; the value bus keeps it web-only.
pub const VALUE_SOURCE: &str = "skill_review";
/// `skill_invocations.outcome_source` for scores taken from how the session ended. Weak
/// evidence: a clean exit says the process finished, not that the work was accepted, so any
/// observed outcome (`hq_db::skill_outcomes::settle`) replaces it.
pub const OUTCOME_SOURCE_SESSION: &str = hq_db::skill_outcomes::SOURCE_SESSION;
const OUTCOME_SOURCE_REVIEW: &str = hq_db::skill_outcomes::SOURCE_REVIEW;
const SCORE_GOOD: f64 = 1.0;
const SCORE_PARTIAL: f64 = 0.5;
const SCORE_BAD: f64 = 0.0;
/// Skills averaging below this are listed first as patch candidates.
const LOW_OUTCOME: f64 = 0.5;

const MAX_OPS: usize = 3;
const MAX_CHANGES_PER_SKILL_PER_DAY: usize = 3;
/// New skills cost a catalog line in every prompt, so the review adds a few a day at most.
const MAX_NEW_SKILLS_PER_DAY: usize = 3;
/// How much of what a change adds the owner sees when it waits for them.
const EXCERPT_CHARS: usize = 400;
const TRANSCRIPT_LOOKBACK: usize = 40;
const MAX_MESSAGE_CHARS: usize = 600;
/// The owner's own words carry the corrections, so they are cut least.
const MAX_OWNER_MESSAGE_CHARS: usize = 1_500;
const MAX_LOADED_SKILL_CHARS: usize = 6_000;
const MAX_SKILL_CHARS: usize = 8_000;
const MAX_DESCRIPTION_CHARS: usize = 120;
const MAX_NAME_CHARS: usize = 64;
/// Why a change waits for the owner, in the words the Needs you item uses.
const HELD_FLAGGED: &str = "names a network command, credentials or an email address";
const HELD_APPROVAL_ON: &str =
    "you turned on approval for every skill change (governance.skills_write_approval)";
/// Audit-only: the session read text an outsider could have written, so the change was
/// judged on its own text and nothing else.
const NOTE_OUTSIDE: &str =
    "note: the session read content from outside; the change was screened on its own text";

const SYSTEM: &str = "You maintain an AI agent's skill library: short markdown procedures the \
agent loads before similar tasks. A small model follows them, so every rule must be plain and \
usable on its own. Read the session and the skills loaded recently, then record only what a later \
run should do differently.\n\n\
Change something when the session taught something, strongest first: the owner corrected the work \
or was unhappy with a delivered document, sheet or other output (formatting, layout, tone, \
structure); a loaded skill was wrong or missing a step; something failed before it worked; the \
owner stated a preference. An empty ops list is the right answer when the skills already cover it \
or the lesson is ordinary good sense, such as checking results.\n\n\
Write each rule as one action on one line, under 200 characters, in the imperative, naming the \
exact tool or setting. No paragraphs, and no names, ids, file names or dates from this session.\n\n\
Prefer, in order: add a line to a [managed] skill loaded recently; add one to another [managed] \
skill that covers the domain; create one new class-level skill only when none covers it. Owner \
output preferences go in section `Preferences` of the skill for that domain (sheet column widths \
belong in the sheets skill). Use patch only to correct a line that is wrong: `old` is copied \
exactly from the skill body and appears there once. Skills not marked [managed] are read-only: \
put lessons about them in the managed skill for that domain. Never write a skill about a single \
tool call or a one-off fact.\n\n\
Recently loaded skills may belong to earlier messages; change one only when this session bears \
on it.\n\n\
A skill loaded via load_skill was picked by the model because no hint matched. If the same kind \
of request will come again, add 1 to 3 hints: phrases of 2 to 4 words that a differently worded \
request would also contain, never a whole sentence, a name or one-off wording. A skill that \
already lists 8 hints takes no more.\n\n\
Reply with one JSON object and nothing else, at most 3 ops:\n\
{\"ops\":[\
{\"op\":\"add\",\"name\":\"skill\",\"section\":\"heading to add under\",\"line\":\"one rule\",\"reason\":\"one sentence for the owner\"},\
{\"op\":\"patch\",\"name\":\"skill\",\"old\":\"exact body text\",\"new\":\"replacement\",\"reason\":\"...\"},\
{\"op\":\"create\",\"name\":\"kebab-case-name\",\"description\":\"one sentence under 110 chars: what it does and when\",\
\"hints\":[\"phrase\"],\"content\":\"title, then numbered steps of one line each\",\"reason\":\"...\"},\
{\"op\":\"hints\",\"name\":\"skill\",\"add\":[\"phrase\"],\"reason\":\"...\"}],\
\"verdicts\":{\"<each recently loaded skill>\":\"helped|hurt|unused\"}}";

#[derive(Debug, Default, Deserialize)]
struct Reply {
    /// Parsed one by one so a malformed op cannot sink its siblings.
    #[serde(default)]
    ops: Vec<serde_json::Value>,
    #[serde(default)]
    verdicts: HashMap<String, String>,
    /// The pre-ops reply shape; only `none` is still meaningful.
    #[serde(default)]
    action: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "lowercase")]
enum Op {
    Add {
        name: String,
        #[serde(default)]
        section: String,
        line: String,
        #[serde(default)]
        reason: String,
    },
    Patch {
        name: String,
        old: String,
        new: String,
        #[serde(default)]
        reason: String,
    },
    Create {
        name: String,
        description: String,
        #[serde(default)]
        hints: Vec<String>,
        content: String,
        #[serde(default)]
        reason: String,
    },
    Hints {
        name: String,
        add: Vec<String>,
        #[serde(default)]
        reason: String,
    },
    Note(note::NoteOp),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Change {
    Created,
    Patched,
    HintsLearned,
    /// A solution note, not a skill: `Applied::name` is its title.
    Noted,
}

/// A skill change the review made, for the notice and the caller's log.
#[derive(Debug, PartialEq)]
pub struct Applied {
    pub name: String,
    pub change: Change,
    pub reason: String,
    /// Staged in `_proposed/` for the owner: `governance.skills_write_approval` is on, or one
    /// of the reasons in `why_held`.
    pub held: bool,
    /// Everything on the audit line: security flags, notes and `held: ...` reasons.
    pub flags: Vec<String>,
    /// Why it waits, in plain words; empty when the change went live.
    pub why_held: Vec<String>,
    /// What the change adds, redacted and clipped, for the owner's decision.
    pub excerpt: String,
    /// Hash of the text that was written or staged: what an approval is tied to.
    pub sha: String,
    /// Where a solution note was written; `None` for a skill change.
    pub path: Option<String>,
}

/// A staged change nobody has answered yet.
struct Pending {
    text: String,
    entry: AuditEntry,
}

/// What `commit` did with a change.
struct Committed {
    held: bool,
    why_held: Vec<String>,
    flags: Vec<String>,
    excerpt: String,
    sha: String,
}

fn owner_session(agent_name: &str, enabled: bool) -> bool {
    enabled && agent_name == "hq"
}

/// Only the owner's own sessions teach skills: a named agent's
/// transcript must not become text in the owner's catalog.
pub fn due(agent_name: &str, enabled: bool, tool_calls_since_last: u32) -> bool {
    owner_session(agent_name, enabled) && tool_calls_since_last >= MIN_TOOL_CALLS
}

/// A short owner session is worth a look if a skill was loaded recently.
pub fn light_due(agent_name: &str, enabled: bool, tool_calls_since_last: u32) -> bool {
    owner_session(agent_name, enabled) && tool_calls_since_last >= LIGHT_MIN_TOOL_CALLS
}

// ponytail: one gap for the whole process, per-chat gaps if several owners ever share a daemon.
static LAST_LIGHT_REVIEW: Mutex<Option<Instant>> = Mutex::new(None);

fn claim_light_slot() -> bool {
    let mut last = LAST_LIGHT_REVIEW.lock().unwrap_or_else(|e| e.into_inner());
    if last.is_some_and(|t| t.elapsed() < LIGHT_REVIEW_GAP) {
        return false;
    }
    *last = Some(Instant::now());
    true
}

/// Score for every skill a session loaded, from how the session ended.
pub fn outcome_score(result: &SessionResult) -> Option<f64> {
    match result {
        SessionResult::Complete(_) => Some(SCORE_GOOD),
        SessionResult::BudgetExhausted(_) | SessionResult::TimeLimitReached(_) => {
            Some(SCORE_PARTIAL)
        }
        SessionResult::Failed { .. } => Some(SCORE_BAD),
        SessionResult::Cancelled(_) => None,
    }
}

/// Build the router-backed LLM and run the review. `full` is [`due`]; without
/// it the review runs only when a skill was loaded recently and the light-path
/// gap has passed. `tainted` says the session read untrusted content, which
/// stages every change. Errors are the caller's to log.
pub async fn run(
    vault_path: &Path,
    session_id: &str,
    messages: &[ChatMessage],
    db: Option<&hq_db::Database>,
    full: bool,
    tainted: bool,
) -> Result<Vec<Applied>> {
    triage::run_throttled(vault_path);
    if let Some(db) = db {
        retire::run_throttled(vault_path, db);
    }
    let loaded = db
        .and_then(|db| {
            db.with_conn(|c| {
                hq_db::skill_invocations::recent_skills(c, RECENT_SKILL_HOURS, MAX_RECENT_SKILLS)
            })
            .ok()
        })
        .unwrap_or_default();
    if !full && (loaded.is_empty() || !claim_light_slot()) {
        return Ok(Vec::new());
    }
    // Nobody waits on a review, so the `background` backend takes it when its scope says so.
    let router = std::sync::Arc::new(hq_llm::router::LlmRouter::from_env_for(Some(
        hq_core::config::BackgroundWork::Background,
    ))) as std::sync::Arc<dyn hq_llm::provider::LlmProvider>;
    let llm = hq_memory::MemoryLlm::with_provider(router, "bulk".to_string());
    // An unreadable config holds every write rather than guessing it allows them.
    let write_approval = hq_core::config::HqConfig::load_cached()
        .map_or(true, |c| c.governance.skills_write_approval);
    let review = Review {
        vault_path,
        session_id,
        write_approval,
        tainted,
        // Only after real work, and not when the turn already wrote its own note.
        notes: full && !write_approval && !note::turn_wrote_one(messages),
    };
    review.run(messages, &loaded, db, &llm).await
}

struct Review<'a> {
    vault_path: &'a Path,
    session_id: &'a str,
    write_approval: bool,
    /// The session read text an outsider could have written. It does not hold a change by
    /// itself (the change is screened on its own text) but the audit line says so.
    tainted: bool,
    /// Whether this review may also keep a solution note.
    notes: bool,
}

impl Review<'_> {
    fn skills_dir(&self) -> std::path::PathBuf {
        hq_core::skills_dir(self.vault_path)
    }

    async fn run(
        &self,
        messages: &[ChatMessage],
        loaded: &[RecentSkill],
        db: Option<&hq_db::Database>,
        llm: &hq_memory::MemoryLlm,
    ) -> Result<Vec<Applied>> {
        let mut system = SYSTEM.to_string();
        let mut prompt = build_prompt(&self.skills_dir(), messages, loaded, db, self.notes);
        if self.notes {
            system.push_str(note::INSTRUCTION);
            prompt = format!("{}{prompt}", note::on_file_section(self.vault_path));
        }
        let reply =
            hq_llm::with_origin(hq_llm::origin::SKILL_REVIEW, llm.chat(&system, &prompt)).await?;
        let reply = parse_reply(&reply)?;
        if let Some(action) = reply.action.as_deref().filter(|a| *a != "none") {
            tracing::warn!(
                action,
                "skill review used the retired single-action reply; ignored"
            );
        }
        if let Some(db) = db {
            record_verdicts(db, loaded, &reply.verdicts);
        }
        // One note a review, on top of the skill ops.
        let (notes, skills): (Vec<_>, Vec<_>) =
            reply.ops.into_iter().partition(|op| op["op"] == "note");
        let applied: Vec<Applied> = skills
            .into_iter()
            .take(MAX_OPS)
            .chain(notes.into_iter().take(1))
            .filter_map(|op| match self.apply(op, db) {
                Ok(a) => Some(a),
                Err(e) => {
                    tracing::warn!(%e, "skill review op skipped");
                    None
                }
            })
            .collect();
        if !applied.is_empty() {
            notify(self.vault_path, &applied);
        }
        Ok(applied)
    }

    fn apply(&self, op: serde_json::Value, db: Option<&hq_db::Database>) -> Result<Applied> {
        match serde_json::from_value::<Op>(op)? {
            Op::Note(_) if !self.notes => bail!("this review keeps no notes"),
            Op::Note(op) => note::keep(self.vault_path, db, self.session_id, op),
            Op::Create {
                name,
                description,
                hints,
                content,
                reason,
            } => self.create(&name, &description, &hints, &content, reason),
            Op::Patch {
                name,
                old,
                new,
                reason,
            } => {
                let new = redact_secrets(&new);
                let edit = SkillEdit {
                    patch: Some((&old, &new)),
                    ..Default::default()
                };
                self.edit(&name, &edit, reason, Change::Patched)
            }
            Op::Add {
                name,
                section,
                line,
                reason,
            } => {
                let line = redact_secrets(&line);
                let edit = SkillEdit {
                    add: Some((&section, &line)),
                    ..Default::default()
                };
                self.edit(&name, &edit, reason, Change::Patched)
            }
            Op::Hints { name, add, reason } => {
                let add = quality::learnable_hints(&self.skills_dir(), &name, &add)?;
                let edit = SkillEdit {
                    add_hints: &add,
                    ..Default::default()
                };
                self.edit(&name, &edit, reason, Change::HintsLearned)
            }
        }
    }

    fn edit(
        &self,
        name: &str,
        edit: &SkillEdit,
        reason: String,
        change: Change,
    ) -> Result<Applied> {
        check_name(name)?;
        let skills_dir = self.skills_dir();
        if !is_managed(&skills_dir, name) {
            bail!("skill {name:?} is not managed by the review; refusing to edit it");
        }
        if changes_today(&skills_dir, name) >= MAX_CHANGES_PER_SKILL_PER_DAY {
            bail!("skill {name:?} already changed {MAX_CHANGES_PER_SKILL_PER_DAY} times today");
        }
        let reason = redact_secrets(reason.trim());
        let edited = edited_text(&skills_dir, name, edit)?;
        let before = std::fs::read_to_string(skills_dir.join(name).join("SKILL.md"))?;
        // Scanned on what the change adds, not on the replacement text, which repeats the old
        // line it is anchored on.
        let added = added_text(Some(&before), &edited.text);
        let flags = self.screen(name, &added, &reason)?;
        let pending = self.pending(name);
        // Both wait: put the new change on top of the one already waiting, so staging it does
        // not replace that one and lose what it learned.
        let waits = !self
            .hold_reasons(Some(&before), &edited.text, &flags)
            .is_empty()
            || !hq_tools::skill_model::fixtures::candidate_failures(
                &skills_dir,
                name,
                &edited.text,
            )
            .is_empty();
        let stacked = pending
            .as_ref()
            .filter(|_| waits)
            .and_then(|p| edited_from(&skills_dir, name, &p.text, edit).ok());
        let (text, version) = stacked
            .map(|s| (s.text, s.version))
            .unwrap_or((edited.text, edited.version));
        let done = self.commit(name, &text, version, &reason, flags, Some(&before))?;
        if let Some(pending) = pending.filter(|_| !done.held) {
            self.rebase(name, edit, &pending);
        }
        Ok(applied(name, change, reason, done))
    }

    /// The change to `name` this review staged earlier and nobody has answered, if the live
    /// skill has not moved past it.
    fn pending(&self, name: &str) -> Option<Pending> {
        let skills_dir = self.skills_dir();
        let root = skills_dir.join("_proposed");
        let text = std::fs::read_to_string(root.join(name).join("SKILL.md")).ok()?;
        let sha = text_sha(&text);
        let entry = audit_history(&skills_dir, name)
            .into_iter()
            .rev()
            .find(|e| e.sha256 == sha && e.run_id.is_some())?;
        let newer = parse_skill(&root, name)?.provenance.version
            > parse_skill(&skills_dir, name)?.provenance.version;
        (entry.disposition == Disposition::Held && newer).then_some(Pending { text, entry })
    }

    /// A change just went live under a waiting one. Carry it into the waiting text too, or
    /// approving that would take it back out, and ask again with the text as it now is.
    fn rebase(&self, name: &str, edit: &SkillEdit, pending: &Pending) {
        let skills_dir = self.skills_dir();
        let done = edited_from(&skills_dir, name, &pending.text, edit).and_then(|next| {
            write_proposal_text(&skills_dir, name, &next.text)?;
            let entry = &pending.entry;
            self.audit(
                name,
                next.version,
                &next.text,
                Disposition::Held,
                &entry.reason,
                &entry.flags,
            )?;
            let live = std::fs::read_to_string(skills_dir.join(name).join("SKILL.md"))?;
            Ok(Committed {
                held: true,
                why_held: entry
                    .flags
                    .iter()
                    .filter_map(|f| f.strip_prefix("held: ").map(str::to_string))
                    .collect(),
                flags: entry.flags.clone(),
                excerpt: clip(
                    &redact_secrets(&added_text(Some(&live), &next.text)),
                    EXCERPT_CHARS,
                ),
                sha: text_sha(&next.text),
            })
        });
        match done {
            Ok(done) => {
                let again = applied(name, Change::Patched, pending.entry.reason.clone(), done);
                hold::ask(self.vault_path, &[&again]);
            }
            Err(e) => tracing::warn!(%e, skill = %name, "a waiting change could not be rebased"),
        }
    }

    fn create(
        &self,
        name: &str,
        description: &str,
        hints: &[String],
        content: &str,
        reason: String,
    ) -> Result<Applied> {
        check_name(name)?;
        hq_tools::skill_model::shipped::refuse_builtin(name, "created by the review")?;
        if description.trim().is_empty() || description.len() > MAX_DESCRIPTION_CHARS {
            bail!("skill description missing or over {MAX_DESCRIPTION_CHARS} chars");
        }
        if content.trim().is_empty() || content.len() > MAX_SKILL_CHARS {
            bail!("skill body missing or over {MAX_SKILL_CHARS} chars");
        }
        if parse_skill(&self.skills_dir(), name).is_some() {
            bail!("skill {name:?} already exists; refusing to overwrite on create");
        }
        if let Some(other) = quality::near_duplicate(&self.skills_dir(), name, description) {
            bail!("skill {name:?} repeats {other:?}; add to that one instead");
        }
        if created_today(&self.skills_dir()) >= MAX_NEW_SKILLS_PER_DAY {
            bail!("already made {MAX_NEW_SKILLS_PER_DAY} new skills today; {name:?} skipped");
        }
        let skill = new_skill(name, description, hints, content, self.session_id);
        let reason = redact_secrets(reason.trim());
        let added = format!(
            "{}\n{}\n{}",
            skill.description,
            skill.content,
            skill.hints.join("\n")
        );
        let flags = self.screen(name, &added, &reason)?;
        let done = self.commit(name, &render_skill(&skill), 1, &reason, flags, None)?;
        Ok(applied(name, Change::Created, reason, done))
    }

    /// Flags for the audit line; text that could steer the agent or hide a payload is refused.
    fn screen(&self, name: &str, added: &str, reason: &str) -> Result<Vec<String>> {
        let flags = security_flags(added);
        if !blocks_adoption(&flags) {
            return Ok(flags);
        }
        self.audit(name, 0, added, Disposition::Rejected, reason, &flags)?;
        bail!("skill {name:?} change rejected: {}", flags.join("; "))
    }

    /// Why this change may not go live by itself. Read from the change, never from how the
    /// session that produced it went: a clean change from a session that read the web is as
    /// safe as the same text from one that read nothing, and a bad one is bad either way.
    fn hold_reasons(&self, old: Option<&str>, text: &str, flags: &[String]) -> Vec<String> {
        let mut why = Vec::new();
        if self.write_approval {
            why.push(HELD_APPROVAL_ON.to_string());
        }
        why.extend(widening(old, text));
        if holds_for_review(flags) {
            why.push(HELD_FLAGGED.to_string());
        }
        why
    }

    fn commit(
        &self,
        name: &str,
        text: &str,
        version: u32,
        reason: &str,
        flags: Vec<String>,
        old: Option<&str>,
    ) -> Result<Committed> {
        let skills_dir = self.skills_dir();
        // A change has to pass the skill's regression fixtures before it goes live. One that
        // does not waits for the owner, with what it broke on the audit line.
        let failures = hq_tools::skill_model::fixtures::candidate_failures(&skills_dir, name, text);
        let mut why_held = self.hold_reasons(old, text, &flags);
        why_held.extend(failures.iter().map(|f| format!("a fixture fails: {f}")));
        let held = !why_held.is_empty();
        if held {
            write_proposal_text(&skills_dir, name, text)?;
        } else {
            write_live(&skills_dir, name, text)?;
        }
        let disposition = if held {
            Disposition::Held
        } else {
            Disposition::Adopted
        };
        let mut all = flags;
        if self.tainted {
            all.push(NOTE_OUTSIDE.to_string());
        }
        all.extend(why_held.iter().map(|w| format!("held: {w}")));
        self.audit(name, version, text, disposition, reason, &all)?;
        let excerpt = clip(&redact_secrets(&added_text(old, text)), EXCERPT_CHARS);
        Ok(Committed {
            held,
            why_held,
            flags: all,
            excerpt,
            sha: text_sha(text),
        })
    }

    fn audit(
        &self,
        name: &str,
        version: u32,
        text: &str,
        d: Disposition,
        reason: &str,
        flags: &[String],
    ) -> Result<()> {
        let mut entry = AuditEntry::new(name, version, text, d);
        entry.run_id = Some(self.session_id.to_string());
        entry.reason = reason.to_string();
        entry.flags = flags.to_vec();
        append_audit(&self.skills_dir(), &entry)
    }
}

fn applied(name: &str, change: Change, reason: String, done: Committed) -> Applied {
    Applied {
        name: name.to_string(),
        change,
        reason,
        held: done.held,
        flags: done.flags,
        why_held: done.why_held,
        excerpt: done.excerpt,
        sha: done.sha,
        path: None,
    }
}

/// The digest an audit line keeps, so a held change and its audit line can be matched.
fn text_sha(text: &str) -> String {
    hq_tools::skills::hold::text_sha(text)
}

fn new_skill(
    name: &str,
    description: &str,
    hints: &[String],
    content: &str,
    session_id: &str,
) -> SkillDefinition {
    let kept = quality::reusable(hints, quality::MAX_SKILL_HINTS);
    SkillDefinition {
        name: name.to_string(),
        description: redact_secrets(description.trim()),
        // autoLoad with no hints can never fire, and validation rejects it.
        auto_load: !kept.is_empty(),
        load_full: true,
        hints: kept,
        next_skills: Vec::new(),
        bundle_only: false,
        requires_bins: Vec::new(),
        requires_host: None,
        context_need: None,
        provenance: SkillProvenance {
            minted_by: REVIEWER.to_string(),
            minted_from_run_id: Some(session_id.to_string()),
            version: 1,
        },
        content: redact_secrets(content.trim()),
    }
}

fn check_name(name: &str) -> Result<()> {
    let ok = !name.is_empty()
        && name.len() <= MAX_NAME_CHARS
        && !name.starts_with(['-', '_'])
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    if !ok {
        bail!("invalid skill name {name:?}");
    }
    Ok(())
}

/// Review changes adopted today; only the review stamps a run id on its audit lines.
fn changes_today(skills_dir: &Path, name: &str) -> usize {
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    audit_history(skills_dir, name)
        .iter()
        .filter(|e| {
            e.disposition == Disposition::Adopted && e.run_id.is_some() && e.ts.starts_with(&today)
        })
        .count()
}

/// Skills the review made today, applied or waiting.
fn created_today(skills_dir: &Path) -> usize {
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    audit_all(skills_dir)
        .iter()
        .filter(|e| {
            e.version == 1
                && e.run_id.is_some()
                && matches!(e.disposition, Disposition::Adopted | Disposition::Held)
                && e.ts.starts_with(&today)
        })
        .count()
}

/// Only skills that were actually loaded get a verdict, so the model cannot score arbitrary ones.
fn record_verdicts(
    db: &hq_db::Database,
    loaded: &[RecentSkill],
    verdicts: &HashMap<String, String>,
) {
    for (name, verdict) in verdicts {
        let (used, outcome) = match verdict.as_str() {
            "helped" => (Used::Helped, Some((SCORE_GOOD, OUTCOME_SOURCE_REVIEW))),
            "hurt" => (Used::Hurt, Some((SCORE_BAD, OUTCOME_SOURCE_REVIEW))),
            // Loaded and not applied: worth knowing, says nothing about whether the work was good.
            "unused" => (Used::Unused, None),
            _ => continue,
        };
        if !loaded.iter().any(|l| &l.skill_name == name) {
            continue;
        }
        let result = db.with_conn(|c| {
            hq_db::skill_invocations::set_latest_verdict(c, name, RECENT_SKILL_HOURS, used, outcome)
        });
        if let Err(e) = result {
            tracing::warn!(%e, skill = %name, "skill review: verdict not recorded");
        }
    }
}

fn build_prompt(
    skills_dir: &Path,
    messages: &[ChatMessage],
    loaded: &[RecentSkill],
    db: Option<&hq_db::Database>,
    roomy_answer: bool,
) -> String {
    let catalog = catalog(skills_dir, db, loaded);
    let bodies = loaded_bodies(skills_dir, loaded);
    format!(
        "## Skill library (weakest first)\n{}\n## Skills loaded recently\n{}\n## Session (most recent last)\n{}",
        if catalog.is_empty() {
            "(empty)\n"
        } else {
            &catalog
        },
        if bodies.is_empty() {
            "(none)\n"
        } else {
            &bodies
        },
        transcript(messages, roomy_answer),
    )
}

/// One line a skill. Hints are listed only for the skills in play: they are the bulk of a
/// large library, and the review adds hints only to a skill it can see was loaded.
fn catalog(skills_dir: &Path, db: Option<&hq_db::Database>, loaded: &[RecentSkill]) -> String {
    let mut rows: Vec<(bool, String)> = list_skills(skills_dir)
        .iter()
        .map(|m| {
            let (count, mean) = db.map_or((0, None), |db| usage(db, &m.name));
            let managed = is_managed(skills_dir, &m.name);
            let tag = if managed { " [managed]" } else { "" };
            let in_play = loaded.iter().any(|l| l.skill_name == m.name);
            let hints = if managed && in_play && !m.hints.is_empty() {
                format!(" hints: {}", m.hints.join(", "))
            } else {
                String::new()
            };
            let stats = match mean {
                Some(mean) => format!(" (loads {count}, mean outcome {mean:.2})"),
                None if count > 0 => format!(" (loads {count})"),
                None => String::new(),
            };
            let weak = mean.is_some_and(|m| m < LOW_OUTCOME);
            (
                weak,
                format!("- {}{tag}: {}{hints}{stats}\n", m.name, m.description),
            )
        })
        .collect();
    rows.sort_by_key(|(weak, _)| !weak);
    rows.into_iter().map(|(_, line)| line).collect()
}

fn usage(db: &hq_db::Database, name: &str) -> (u32, Option<f64>) {
    db.with_conn(|c| {
        Ok((
            hq_db::skill_invocations::count_invocations(c, name)?,
            hq_db::skill_invocations::mean_outcome(c, name)?,
        ))
    })
    .unwrap_or((0, None))
}

fn loaded_bodies(skills_dir: &Path, loaded: &[RecentSkill]) -> String {
    loaded
        .iter()
        .filter_map(|l| {
            let skill = parse_skill(skills_dir, &l.skill_name)?;
            let tag = if is_managed(skills_dir, &skill.name) {
                "managed"
            } else {
                "read-only"
            };
            let how = if l.trigger == InvocationTrigger::AutoLoad.as_str() {
                "auto_load: a hint matched the owner's message"
            } else {
                "load_skill: the model picked it, no hint matched"
            };
            Some(format!(
                "### {} [{tag}] ({how})\n{}\n\n",
                skill.name,
                clip(&skill.content, MAX_LOADED_SKILL_CHARS)
            ))
        })
        .collect()
}

/// Redacted before truncation, so a cut can only land inside a placeholder.
fn transcript(messages: &[ChatMessage], roomy_answer: bool) -> String {
    use hq_core::types::MessageRole;
    // The system prompt is HQ's own text: nothing to learn from, and paid for every time.
    let said: Vec<&ChatMessage> = messages
        .iter()
        .filter(|m| m.role != MessageRole::System)
        .collect();
    let start = said.len().saturating_sub(TRANSCRIPT_LOOKBACK);
    let answer = roomy_answer
        .then(|| said.iter().rposition(|m| m.role == MessageRole::Assistant))
        .flatten();
    said.iter()
        .enumerate()
        .skip(start)
        .map(|(i, m)| {
            let max = match m.role {
                _ if answer == Some(i) => note::FINAL_ANSWER_CHARS,
                MessageRole::User => MAX_OWNER_MESSAGE_CHARS,
                _ => MAX_MESSAGE_CHARS,
            };
            let role = format!("{:?}", m.role).to_lowercase();
            let calls: Vec<&str> = m.tool_calls.iter().map(|t| t.name.as_str()).collect();
            let calls = if calls.is_empty() {
                String::new()
            } else {
                format!(" [calls: {}]", calls.join(", "))
            };
            format!("{role}{calls}: {}", clip(&redact_secrets(&m.content), max))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn clip(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    format!("{}...", &s[..s.floor_char_boundary(max)])
}

/// Models wrap JSON in prose or code fences often enough to tolerate both.
fn parse_reply(reply: &str) -> Result<Reply> {
    let (Some(start), Some(end)) = (reply.find('{'), reply.rfind('}')) else {
        bail!("skill review reply has no JSON object");
    };
    if end < start {
        bail!("skill review reply has no JSON object");
    }
    Ok(serde_json::from_str(&reply[start..=end])?)
}

fn change_label(change: Change) -> &'static str {
    match change {
        Change::Created => "learned",
        Change::Patched => "improved",
        Change::HintsLearned => "hints learned",
        Change::Noted => "kept",
    }
}

/// One quiet FYI for what went live, and one Needs you item for each change that waits. The
/// FYI is a tip: no push, no badge, no count (`inbox_prefs`, `web_push::alerts_owner`).
fn notify(vault_path: &Path, applied: &[Applied]) {
    for noted in applied.iter().filter(|a| a.change == Change::Noted) {
        note::notify(vault_path, noted);
    }
    let live: Vec<&Applied> = applied
        .iter()
        .filter(|a| !a.held && a.change != Change::Noted)
        .collect();
    if !live.is_empty() {
        notify_live(vault_path, &live);
    }
    let waiting: Vec<&Applied> = applied.iter().filter(|a| a.held).collect();
    if !waiting.is_empty() {
        hold::ask(vault_path, &waiting);
    }
}

fn notify_live(vault_path: &Path, live: &[&Applied]) {
    let mut names: Vec<&str> = live.iter().map(|a| a.name.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    let title = format!("Skills improved: {}", names.join(", "));
    let mut body: Vec<String> = live
        .iter()
        .map(|a| format!("{} ({}): {}", a.name, change_label(a.change), a.reason))
        .collect();
    body.push(
        "Already in use. Undo any of them with `hq skills revert <name>`, or ask HQ to revert it."
            .to_string(),
    );
    let dedup_key = format!(
        "{}:{}",
        chrono::Utc::now().format("%Y-%m-%d"),
        names.join(",")
    );
    let item = ValueItem::new(VALUE_SOURCE, ValueKind::Fyi, title, body.join("\n"))
        .with_dedup_key(&dedup_key);
    if let Err(e) = hq_db::value_items::emit_at(vault_path, &item) {
        tracing::warn!(%e, "skill review: notice failed");
    }
}

#[cfg(test)]
mod tests;
