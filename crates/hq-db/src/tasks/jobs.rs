//! Conditional work: a task that waits on facts, and whose result only its latest claim may hand
//! in. It adds rules to tasks and work leases and starts nothing itself. The queue, `task_claim`
//! and the goal runner stay the only ways work begins.
//!
//! - **Needs.** A job names facts (one measurement, say). Until each is known the queue does not
//!   offer the task and a claim is refused with the reason.
//! - **Fence.** Every claim takes a higher number. A result from a lower one is refused.
//! - **Replay.** A claim that was lost (silent, taken over, session gone) may be taken again only
//!   when the step is marked safe to repeat. Otherwise the owner looks first
//!   ([`reconcile_job`]).
//! - **Results.** One per job, kept by idempotency key, so a resend attaches nothing twice.

use super::leases::{END_RELEASED, hash_token, release_lease};
use super::*;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// The author of the comments a job writes on its task.
pub const JOB_ACTOR: &str = "job";

/// Longest fact name, revision, source, key or checkpoint reference.
const MAX_WORD_CHARS: usize = 200;
/// Most facts one job names.
const MAX_NEEDS: usize = 32;

/// SQL that is true when the task row aliased `t` is not a job, or is one that could start now.
/// The rules of [`job_refusal`] for the queue.
pub(super) const JOB_OFFERABLE: &str = "NOT EXISTS (SELECT 1 FROM task_jobs j WHERE j.task_id = t.id AND (\
     j.cancelled_at IS NOT NULL OR (j.delivered_key IS NULL AND (\
     (j.budget_bytes IS NOT NULL AND j.bytes_moved >= j.budget_bytes) \
     OR EXISTS (SELECT 1 FROM json_each(j.needs) n WHERE NOT EXISTS (\
         SELECT 1 FROM job_facts f WHERE f.name = n.value AND f.revision IS NOT NULL)) \
     OR (j.replay_safe = 0 AND j.fence > j.reconciled_fence AND EXISTS (\
         SELECT 1 FROM task_job_claims c JOIN task_work_sessions s ON s.token_hash = c.token_hash \
         WHERE c.task_id = j.task_id AND c.fence = j.fence \
           AND s.ended_at IS NOT NULL AND s.end_reason <> 'released'))))))";

/// What a job needs, as set by whoever defines it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct JobSpec {
    pub needs: Vec<String>,
    /// `hq_core::capability::Job` fields without `id` and `deadline` (the task has both).
    pub requires: serde_json::Map<String, serde_json::Value>,
    pub replay_safe: bool,
    pub format: String,
    /// The most bytes the whole job may move, over all its attempts.
    pub budget_bytes: Option<u64>,
}

#[derive(Debug, Clone, Serialize, serde::Deserialize, PartialEq)]
pub struct JobCheckpoint {
    /// Where the partial work is: a vault path or an address.
    pub reference: String,
    pub digest: String,
    #[serde(default)]
    pub progress_percent: Option<u8>,
    pub format: String,
    pub inputs: String,
    pub fence: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct TaskJob {
    pub task_id: String,
    #[serde(flatten)]
    pub spec: JobSpec,
    pub fence: i64,
    pub bytes_moved: u64,
    pub checkpoint: Option<JobCheckpoint>,
    pub cancelled_at: Option<String>,
    pub delivered_key: Option<String>,
    #[serde(skip)]
    pub delivered_inputs: Option<String>,
    #[serde(skip)]
    pub reconciled_fence: i64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Fact {
    pub name: String,
    /// `None` when it was withdrawn.
    pub revision: Option<String>,
    pub source: String,
    pub recorded_by: String,
    pub recorded_at: String,
}

/// Whether the next attempt can go on from the checkpoint.
#[derive(Debug, Clone, Serialize)]
pub struct Resume {
    /// `resume` or `restart`.
    pub verdict: &'static str,
    pub why: String,
    pub checkpoint: JobCheckpoint,
}

/// A job as it stands now.
#[derive(Debug, Clone, Serialize)]
pub struct JobView {
    pub job: TaskJob,
    /// Why it cannot start now; empty when it can. Unfinished prerequisite tasks are on the task.
    pub waiting: Vec<String>,
    pub inputs: Vec<Fact>,
    /// The accepted result was made from facts that have changed since.
    pub out_of_date: bool,
    pub resume: Option<Resume>,
}

/// Who is handing something in: the lease token of a claim, or a session HQ launched.
#[derive(Debug, Clone, Copy)]
pub enum Claimer<'a> {
    Token(&'a str),
    Session(&'a str),
}

#[derive(Debug, Clone, Default)]
pub struct CheckpointIn {
    pub reference: String,
    pub digest: String,
    pub progress_percent: Option<u8>,
    /// Bytes moved since the last report.
    pub bytes_moved: u64,
}

#[derive(Debug, Clone, Default)]
pub struct ResultIn {
    /// Chosen by the worker; the same result sent again carries the same key.
    pub key: String,
    pub digest: String,
    /// A vault path or an `http(s)` address of what was made.
    pub artifact: Option<String>,
    pub bytes_moved: u64,
}

/// The answer to something handed in.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Receipt {
    /// `accepted`, `duplicate`, `conflict` or `rejected`.
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<&'static str>,
}

impl Receipt {
    const fn ok(status: &'static str) -> Self {
        Self {
            status,
            reason: None,
        }
    }
    const fn rejected(reason: &'static str) -> Self {
        Self {
            status: "rejected",
            reason: Some(reason),
        }
    }
}

/// What the owner found when they looked at a lost, unrepeatable attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reconcile {
    /// It did not happen, or doing it again is fine.
    Retry,
    /// It did happen; nothing is to be run again.
    Happened,
}

fn word(field: &str, text: &str) -> Result<String> {
    let t = text.trim();
    if t.is_empty() || t.chars().count() > MAX_WORD_CHARS || leases::has_hidden_chars(t) {
        anyhow::bail!("{field} must be 1 to {MAX_WORD_CHARS} printable characters");
    }
    Ok(t.to_string())
}

/// A fact's name: lowercase letters, digits and `. _ / -`, so one measurement has one spelling.
fn fact_name(text: &str) -> Result<String> {
    let t = word("a fact name", text)?;
    let ok = t.chars().all(|c| {
        c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '/' | '-')
    });
    if !ok {
        anyhow::bail!(
            "a fact name uses lowercase letters, digits and . _ / - (such as r1/room.height)"
        );
    }
    Ok(t)
}

fn digest_word(text: &str) -> Result<String> {
    let t = word("a digest", text)?;
    let hex = t.split_once(':').map_or(t.as_str(), |(_, h)| h);
    if hex.len() < 32 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        anyhow::bail!("a digest is the hex hash of the bytes, such as sha256:1a2b...");
    }
    Ok(t.to_ascii_lowercase())
}

const JOB_COLS: &str = "task_id, needs, requires, replay_safe, format, budget_bytes, bytes_moved, \
     fence, reconciled_fence, checkpoint, cancelled_at, delivered_key, delivered_inputs";

fn row_to_job(r: &rusqlite::Row) -> rusqlite::Result<TaskJob> {
    let json = |i: usize| -> rusqlite::Result<String> { r.get(i) };
    let bad = |i: usize, e: serde_json::Error| {
        rusqlite::Error::FromSqlConversionFailure(i, rusqlite::types::Type::Text, Box::new(e))
    };
    let checkpoint: Option<String> = r.get(9)?;
    Ok(TaskJob {
        task_id: r.get(0)?,
        spec: JobSpec {
            needs: serde_json::from_str(&json(1)?).map_err(|e| bad(1, e))?,
            requires: serde_json::from_str(&json(2)?).map_err(|e| bad(2, e))?,
            replay_safe: r.get(3)?,
            format: r.get(4)?,
            budget_bytes: r.get::<_, Option<i64>>(5)?.map(|b| b.max(0) as u64),
        },
        bytes_moved: r.get::<_, i64>(6)?.max(0) as u64,
        fence: r.get(7)?,
        reconciled_fence: r.get(8)?,
        checkpoint: checkpoint
            .map(|c| serde_json::from_str(&c).map_err(|e| bad(9, e)))
            .transpose()?,
        cancelled_at: r.get(10)?,
        delivered_key: r.get(11)?,
        delivered_inputs: r.get(12)?,
    })
}

/// The job on a task, by internal id.
pub fn get_job(conn: &Connection, task_id: &str) -> Result<Option<TaskJob>> {
    Ok(conn
        .query_row(
            &format!("SELECT {JOB_COLS} FROM task_jobs WHERE task_id = ?1"),
            params![task_id],
            row_to_job,
        )
        .optional()?)
}

fn the_task(conn: &Connection, task_ref: &str) -> Result<Task> {
    get_task(conn, task_ref)?.ok_or_else(|| anyhow::anyhow!("no task '{task_ref}'"))
}

fn the_job(conn: &Connection, task: &Task) -> Result<TaskJob> {
    get_job(conn, &task.id)?
        .ok_or_else(|| anyhow::anyhow!("{} has no job rules; set them first", task.display_id))
}

/// Puts job rules on a task, or changes them. A cancelled or delivered job is left as it is.
pub fn set_job(conn: &Connection, task_ref: &str, spec: &JobSpec) -> Result<TaskJob> {
    if spec.needs.len() > MAX_NEEDS {
        anyhow::bail!("a job names at most {MAX_NEEDS} facts");
    }
    let mut needs = spec
        .needs
        .iter()
        .map(|n| fact_name(n))
        .collect::<Result<Vec<_>>>()?;
    needs.sort();
    needs.dedup();
    let mut requires = spec.requires.clone();
    for taken in ["id", "deadline"] {
        if requires.contains_key(taken) {
            anyhow::bail!("`requires` takes no {taken}: the task has its own");
        }
    }
    requires.insert("id".into(), "check".into());
    serde_json::from_value::<hq_core::capability::Job>(requires.clone().into())
        .map_err(|e| anyhow::anyhow!("`requires` is not what a device can be asked for: {e}"))?;
    requires.remove("id");
    let format = match spec.format.trim() {
        "" => String::new(),
        f => word("format", f)?,
    };
    let budget = spec
        .budget_bytes
        .map(|b| i64::try_from(b).unwrap_or(i64::MAX));
    in_write_tx(conn, |conn| {
        let task = the_task(conn, task_ref)?;
        if task.archived_at.is_some() || task.status == STATUS_COMPLETE {
            hq_core::refuse!("{} is finished or archived", task.display_id);
        }
        if get_job(conn, &task.id)?
            .is_some_and(|j| j.cancelled_at.is_some() || j.delivered_key.is_some())
        {
            hq_core::refuse!(
                "the job on {} was cancelled or already delivered; make a new task for new work",
                task.display_id
            );
        }
        conn.execute(
            "INSERT INTO task_jobs (task_id, needs, requires, replay_safe, format, budget_bytes) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT(task_id) DO UPDATE SET \
             needs = ?2, requires = ?3, replay_safe = ?4, format = ?5, budget_bytes = ?6",
            params![
                task.id,
                serde_json::to_string(&needs)?,
                serde_json::to_string(&requires)?,
                spec.replay_safe,
                format,
                budget
            ],
        )?;
        touch_task(conn, &task.id)?;
        let job = the_job(conn, &task)?;
        say_why_waiting(conn, &job)?;
        Ok(job)
    })
}

fn touch_task(conn: &Connection, task_id: &str) -> Result<()> {
    links::touch(conn, task_id)
}

const FACT_COLS: &str = "name, revision, source, recorded_by, recorded_at";

fn row_to_fact(r: &rusqlite::Row) -> rusqlite::Result<Fact> {
    Ok(Fact {
        name: r.get(0)?,
        revision: r.get(1)?,
        source: r.get(2)?,
        recorded_by: r.get(3)?,
        recorded_at: r.get(4)?,
    })
}

pub fn get_fact(conn: &Connection, name: &str) -> Result<Option<Fact>> {
    Ok(conn
        .query_row(
            &format!("SELECT {FACT_COLS} FROM job_facts WHERE name = ?1"),
            params![name],
            row_to_fact,
        )
        .optional()?)
}

/// The facts a job names, as they stand. One never recorded is left out.
fn inputs_of(conn: &Connection, needs: &[String]) -> Result<Vec<Fact>> {
    let mut out = Vec::new();
    for name in needs {
        out.extend(get_fact(conn, name)?);
    }
    Ok(out)
}

/// One digest over the names and revisions a job reads. It changes when any of them does.
fn inputs_digest(conn: &Connection, needs: &[String]) -> Result<String> {
    let mut hash = Sha256::new();
    for name in needs {
        let revision = get_fact(conn, name)?.and_then(|f| f.revision);
        hash.update(name.as_bytes());
        hash.update([0]);
        hash.update(revision.unwrap_or_default().as_bytes());
        hash.update([0]);
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Why a job cannot start now, each reason in plain words. Empty when it can, and once its result
/// is in: going over delivered work is ordinary task work.
fn waiting(conn: &Connection, job: &TaskJob) -> Result<Vec<String>> {
    if job.cancelled_at.is_some() {
        return Ok(vec!["it was cancelled".into()]);
    }
    if job.delivered_key.is_some() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for name in &job.spec.needs {
        match get_fact(conn, name)? {
            Some(f) if f.revision.is_some() => {}
            Some(_) => out.push(format!("{name} was withdrawn")),
            None => out.push(format!("{name} has not been recorded")),
        }
    }
    if let Some(budget) = job.spec.budget_bytes
        && job.bytes_moved >= budget
    {
        out.push(format!(
            "it has moved {} bytes of the {budget} it may",
            job.bytes_moved
        ));
    }
    if lost_claim(conn, job)? {
        out.push(
            "an earlier attempt was lost and the step is not safe to repeat: the owner has to \
             check what happened (hq task job reconcile)"
                .into(),
        );
    }
    Ok(out)
}

/// Whether the latest claim of an unrepeatable job ended without being handed back.
fn lost_claim(conn: &Connection, job: &TaskJob) -> Result<bool> {
    if job.spec.replay_safe || job.fence <= job.reconciled_fence {
        return Ok(false);
    }
    let end: Option<Option<String>> = conn
        .query_row(
            "SELECT s.end_reason FROM task_job_claims c \
             JOIN task_work_sessions s ON s.token_hash = c.token_hash \
             WHERE c.task_id = ?1 AND c.fence = ?2",
            params![job.task_id, job.fence],
            |r| r.get(0),
        )
        .optional()?;
    Ok(end.flatten().is_some_and(|reason| reason != END_RELEASED))
}

/// The one line a claim is refused with, or `None`: for a task that is not a job, or one that
/// can start.
pub fn job_refusal(conn: &Connection, task_id: &str) -> Result<Option<String>> {
    let Some(job) = get_job(conn, task_id)? else {
        return Ok(None);
    };
    let why = waiting(conn, &job)?;
    Ok((!why.is_empty()).then(|| format!("this work is waiting: {}", why.join("; "))))
}

/// Refuses to take a job away from a live holder when doing its step twice could do harm.
pub(super) fn refuse_takeover(conn: &Connection, task: &Task) -> Result<()> {
    if let Some(job) = get_job(conn, &task.id)?
        && !job.spec.replay_safe
        && job.fence > job.reconciled_fence
    {
        hq_core::refuse!(
            "{} is being worked on and its step is not safe to repeat: wait for its holder to \
             finish or hand it back",
            task.display_id
        );
    }
    Ok(())
}

/// Gives the lease just opened on a job the next fence. Nothing for a task that is not a job.
/// Claiming delivered work opens it for a newer result.
pub(super) fn fence_claim(conn: &Connection, task_id: &str, token_hash: &str) -> Result<()> {
    let Some(job) = get_job(conn, task_id)? else {
        return Ok(());
    };
    let fence = job.fence + 1;
    conn.execute(
        "UPDATE task_jobs SET fence = ?2, delivered_key = NULL, delivered_inputs = NULL \
         WHERE task_id = ?1",
        params![task_id, fence],
    )?;
    conn.execute(
        "INSERT INTO task_job_claims (task_id, fence, token_hash, inputs) VALUES (?1, ?2, ?3, ?4)",
        params![
            task_id,
            fence,
            token_hash,
            inputs_digest(conn, &job.spec.needs)?
        ],
    )?;
    Ok(())
}

/// The job with its facts, what it waits on and what a next attempt could resume from.
pub fn job_view(conn: &Connection, task_ref: &str) -> Result<Option<JobView>> {
    let task = the_task(conn, task_ref)?;
    let Some(job) = get_job(conn, &task.id)? else {
        return Ok(None);
    };
    let digest = inputs_digest(conn, &job.spec.needs)?;
    let resume = match &job.checkpoint {
        Some(cp) if job.delivered_key.is_none() && job.cancelled_at.is_none() => {
            let (verdict, why) = if cp.format != job.spec.format {
                ("restart", "the checkpoint is in another format".to_string())
            } else if cp.inputs != digest {
                ("restart", "a fact it was made from has changed".to_string())
            } else {
                (
                    "resume",
                    "same format and same facts; check the digest before using it".to_string(),
                )
            };
            Some(Resume {
                verdict,
                why,
                checkpoint: cp.clone(),
            })
        }
        _ => None,
    };
    Ok(Some(JobView {
        waiting: waiting(conn, &job)?,
        inputs: inputs_of(conn, &job.spec.needs)?,
        out_of_date: job.delivered_inputs.as_ref().is_some_and(|d| *d != digest),
        resume,
        job,
    }))
}

/// Puts the reasons a job waits on its task thread, once for each new set of reasons.
fn say_why_waiting(conn: &Connection, job: &TaskJob) -> Result<()> {
    let why = waiting(conn, job)?;
    let body = match why.is_empty() {
        true => "This work can start now.".to_string(),
        false => format!("This work is waiting: {}.", why.join("; ")),
    };
    let last: Option<String> = conn
        .query_row(
            "SELECT body FROM task_comments WHERE task_id = ?1 AND author = ?2 \
             ORDER BY id DESC LIMIT 1",
            params![job.task_id, JOB_ACTOR],
            |r| r.get(0),
        )
        .optional()?;
    // A job that never waited has nothing to announce.
    if last.as_deref() != Some(body.as_str()) && !(last.is_none() && why.is_empty()) {
        add_comment(conn, &job.task_id, JOB_ACTOR, &body, None)?;
    }
    Ok(())
}

/// Records a fact, a newer revision of it, or (with no revision) its withdrawal. Returns the
/// display ids of open jobs that named it and can start now.
pub fn record_fact(
    conn: &Connection,
    name: &str,
    revision: Option<&str>,
    source: &str,
    by: &str,
) -> Result<Vec<String>> {
    let name = fact_name(name)?;
    let revision = revision.map(|r| word("revision", r)).transpose()?;
    let source = word("source", source)?;
    let by = leases::clean_label(by);
    in_write_tx(conn, |conn| {
        conn.execute(
            "INSERT INTO job_facts (name, revision, source, recorded_by) VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT(name) DO UPDATE SET revision = ?2, source = ?3, recorded_by = ?4, \
             recorded_at = datetime('now')",
            params![name, revision, source, by],
        )?;
        let mut stmt = conn.prepare(
            "SELECT j.task_id FROM task_jobs j JOIN tasks t ON t.id = j.task_id, \
             json_each(j.needs) n WHERE n.value = ?1 AND t.archived_at IS NULL \
             AND t.status <> 'complete' AND j.cancelled_at IS NULL ORDER BY t.display_id",
        )?;
        let ids: Vec<String> = stmt
            .query_map(params![name], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let mut ready = Vec::new();
        for id in ids {
            let Some(job) = get_job(conn, &id)? else {
                continue;
            };
            if job.delivered_key.is_some() {
                continue;
            }
            say_why_waiting(conn, &job)?;
            if waiting(conn, &job)?.is_empty()
                && let Some(task) = get_task(conn, &id)?
                && task.blocked_by.is_empty()
            {
                ready.push(task.display_id);
            }
        }
        Ok(ready)
    })
}

/// The claim `who` holds or last held on a task: its fence, the inputs then and the lease.
struct Held {
    fence: i64,
    inputs: String,
    lease: WorkSession,
}

fn held(conn: &Connection, task: &Task, who: Claimer) -> Result<Held> {
    let (column, value) = match who {
        Claimer::Token(t) => ("s.token_hash", hash_token(t)),
        Claimer::Session(id) => ("s.harness_session_id", id.to_string()),
    };
    let row: Option<(i64, String, String)> = conn
        .query_row(
            &format!(
                "SELECT c.fence, c.inputs, s.id FROM task_job_claims c \
                 JOIN task_work_sessions s ON s.token_hash = c.token_hash \
                 WHERE c.task_id = ?1 AND {column} = ?2 ORDER BY c.fence DESC LIMIT 1"
            ),
            params![task.id, value],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    let Some((fence, inputs, lease)) = row else {
        hq_core::refuse!(
            "you hold no claim on {}; claim it with task_claim and pass that lease",
            task.display_id
        );
    };
    let lease = leases::lease_by_id(conn, &lease)?
        .ok_or_else(|| anyhow::anyhow!("lease vanished while reading a claim"))?;
    Ok(Held {
        fence,
        inputs,
        lease,
    })
}

/// Why something from this claim can no longer be taken.
fn stale(job: &TaskJob, task: &Task, claim: &Held) -> Option<&'static str> {
    if job.cancelled_at.is_some() || task.archived_at.is_some() {
        Some("cancelled")
    } else if claim.fence < job.fence {
        Some("stale_fencing_token")
    } else {
        None
    }
}

/// Saves where partial work got to, so another attempt can go on from it.
pub fn job_checkpoint(
    conn: &Connection,
    task_ref: &str,
    who: Claimer,
    cp: &CheckpointIn,
) -> Result<Receipt> {
    let reference = word("reference", &cp.reference)?;
    let digest = digest_word(&cp.digest)?;
    if cp.progress_percent.is_some_and(|p| p > 100) {
        anyhow::bail!("progress_percent is 0 to 100");
    }
    in_write_tx(conn, |conn| {
        let task = the_task(conn, task_ref)?;
        let job = the_job(conn, &task)?;
        let claim = held(conn, &task, who)?;
        if let Some(reason) = stale(&job, &task, &claim) {
            return Ok(Receipt::rejected(reason));
        }
        if job.delivered_key.is_some() {
            return Ok(Receipt::rejected("already_delivered"));
        }
        let saved = JobCheckpoint {
            reference,
            digest,
            progress_percent: cp.progress_percent,
            format: job.spec.format.clone(),
            inputs: claim.inputs.clone(),
            fence: claim.fence,
        };
        conn.execute(
            "UPDATE task_jobs SET checkpoint = ?2, bytes_moved = bytes_moved + ?3 \
             WHERE task_id = ?1",
            params![
                task.id,
                serde_json::to_string(&saved)?,
                i64::try_from(cp.bytes_moved).unwrap_or(i64::MAX)
            ],
        )?;
        touch_task(conn, &task.id)?;
        Ok(Receipt::ok("accepted"))
    })
}

/// Takes a job's result: once, from the latest claim, made from the facts as they are now. An
/// accepted result is linked to the task, which moves to `ready_for_review`.
pub fn job_result(
    conn: &Connection,
    task_ref: &str,
    who: Claimer,
    result: &ResultIn,
    ttl_secs: i64,
) -> Result<Receipt> {
    let key = word("key", &result.key)?;
    let digest = digest_word(&result.digest)?;
    in_write_tx(conn, |conn| {
        let task = the_task(conn, task_ref)?;
        let job = the_job(conn, &task)?;
        let claim = held(conn, &task, who)?;
        let seen: Option<String> = conn
            .query_row(
                "SELECT digest FROM task_job_results WHERE task_id = ?1 AND idem_key = ?2",
                params![task.id, key],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(first) = seen {
            return Ok(Receipt::ok(match first == digest {
                true => "duplicate",
                false => "conflict",
            }));
        }
        let refused = stale(&job, &task, &claim).or_else(|| {
            if job.delivered_key.is_some() {
                Some("already_delivered")
            } else {
                None
            }
        });
        let refused = match refused {
            Some(r) => Some(r),
            None => {
                (inputs_digest(conn, &job.spec.needs)? != claim.inputs).then_some("inputs_changed")
            }
        };
        if let Some(reason) = refused {
            add_comment(
                conn,
                &task.id,
                JOB_ACTOR,
                &format!("A result from claim {} was refused: {reason}.", claim.fence),
                None,
            )?;
            return Ok(Receipt::rejected(reason));
        }
        conn.execute(
            "INSERT INTO task_job_results (task_id, idem_key, fence, digest) \
             VALUES (?1, ?2, ?3, ?4)",
            params![task.id, key, claim.fence, digest],
        )?;
        conn.execute(
            "UPDATE task_jobs SET delivered_key = ?2, delivered_inputs = ?3, \
             bytes_moved = bytes_moved + ?4 WHERE task_id = ?1",
            params![
                task.id,
                key,
                claim.inputs,
                i64::try_from(result.bytes_moved).unwrap_or(i64::MAX)
            ],
        )?;
        if let Some(artifact) = result.artifact.as_deref().filter(|a| !a.trim().is_empty()) {
            let kind = match artifact.trim_start().starts_with("http") {
                true => LINK_URL,
                false => LINK_VAULT_NOTE,
            };
            add_task_link(
                conn,
                &task.id,
                kind,
                artifact,
                "job result",
                Some(DIRECTION_PRODUCED),
                &claim.lease.actor,
            )?;
        }
        add_comment(
            conn,
            &task.id,
            JOB_ACTOR,
            &format!("Result accepted from claim {}: {digest}.", claim.fence),
            None,
        )?;
        hand_over(conn, &task, claim.lease, ttl_secs)?;
        Ok(Receipt::ok("accepted"))
    })
}

/// Moves a delivered task to review, ending its lease if it is still open.
fn hand_over(conn: &Connection, task: &Task, lease: WorkSession, ttl_secs: i64) -> Result<()> {
    if task.status == STATUS_COMPLETE {
        return Ok(());
    }
    if lease.ended_at.is_none() {
        release_lease(conn, lease, Some(STATUS_READY_FOR_REVIEW), "", ttl_secs)?;
        return Ok(());
    }
    let patch = TaskPatch {
        status: Some(STATUS_READY_FOR_REVIEW.to_string()),
        ..Default::default()
    };
    let ctx = WriteCtx {
        actor: Some(&lease.actor),
        ..Default::default()
    };
    update_task_as(conn, &task.id, &patch, Some(&task.status), &ctx)?;
    Ok(())
}

/// Cancels a job for good. Whatever a worker hands in afterwards is refused, whether or not it
/// heard of the cancel.
pub fn cancel_job(conn: &Connection, task_ref: &str, by: &str) -> Result<TaskJob> {
    let by = leases::clean_label(by);
    in_write_tx(conn, |conn| {
        let task = the_task(conn, task_ref)?;
        let job = the_job(conn, &task)?;
        if job.cancelled_at.is_none() {
            conn.execute(
                "UPDATE task_jobs SET cancelled_at = datetime('now') WHERE task_id = ?1",
                params![task.id],
            )?;
            add_comment(
                conn,
                &task.id,
                JOB_ACTOR,
                &format!("Cancelled by {by}. Later results will be refused."),
                None,
            )?;
            touch_task(conn, &task.id)?;
        }
        the_job(conn, &task)
    })
}

/// The owner's word on a lost attempt at an unrepeatable step. Never a tool a model calls.
pub fn reconcile_job(conn: &Connection, task_ref: &str, found: Reconcile) -> Result<TaskJob> {
    in_write_tx(conn, |conn| {
        let task = the_task(conn, task_ref)?;
        let job = the_job(conn, &task)?;
        if !lost_claim(conn, &job)? {
            hq_core::refuse!("{} has no lost attempt to settle", task.display_id);
        }
        let said = match found {
            Reconcile::Retry => {
                conn.execute(
                    "UPDATE task_jobs SET reconciled_fence = fence WHERE task_id = ?1",
                    params![task.id],
                )?;
                "The owner checked the lost attempt: it may be run again."
            }
            Reconcile::Happened => {
                conn.execute(
                    "UPDATE task_jobs SET delivered_key = 'reconciled' WHERE task_id = ?1",
                    params![task.id],
                )?;
                "The owner checked the lost attempt: it had happened, so nothing is run again."
            }
        };
        add_comment(conn, &task.id, JOB_ACTOR, said, None)?;
        if found == Reconcile::Happened && task.status != STATUS_COMPLETE {
            let patch = TaskPatch {
                status: Some(STATUS_READY_FOR_REVIEW.to_string()),
                ..Default::default()
            };
            let ctx = WriteCtx {
                actor: Some(WEB_ACTOR),
                owner: true,
                ..Default::default()
            };
            update_task_as(conn, &task.id, &patch, Some(&task.status), &ctx)?;
        }
        the_job(conn, &task)
    })
}

/// Open jobs not yet delivered or cancelled, by display id, with the lease holding each.
pub fn open_jobs(conn: &Connection) -> Result<Vec<(Task, TaskJob, Option<String>)>> {
    let mut stmt = conn.prepare(
        "SELECT j.task_id FROM task_jobs j JOIN tasks t ON t.id = j.task_id \
         WHERE t.archived_at IS NULL AND t.status <> 'complete' AND t.hold IS NULL \
           AND j.cancelled_at IS NULL AND j.delivered_key IS NULL ORDER BY t.display_id",
    )?;
    let ids: Vec<String> = stmt
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut holders: BTreeMap<String, String> = BTreeMap::new();
    let mut live = conn.prepare(
        "SELECT task_id, host FROM task_work_sessions WHERE ended_at IS NULL AND host <> ''",
    )?;
    for row in live.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))? {
        let (task, host) = row?;
        holders.insert(task, host);
    }
    let mut out = Vec::new();
    for id in ids {
        if let (Some(task), Some(job)) = (get_task(conn, &id)?, get_job(conn, &id)?) {
            let host = holders.remove(&id);
            out.push((task, job, host));
        }
    }
    Ok(out)
}
