//! `hq task unblocks` and `hq task job`: conditional work from the owner's terminal, read from
//! this machine's database. `reconcile` lives only here: saying what became of a lost attempt is
//! the owner's word, never a tool a model calls.

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use hq_core::capability::{self, Job, Plan};
use hq_core::config::HqConfig;
use hq_db::Database;
use hq_db::tasks as t;
use serde_json::{Value, json};
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Subcommand, Debug)]
pub enum JobCmd {
    /// Why a task's job waits, its inputs and what could be resumed (JSON)
    Show { id: String },
    /// Make a task wait for facts, and say what a device needs for it
    Set {
        id: String,
        /// A fact it waits for, such as r1/room.height (repeatable)
        #[arg(long = "need")]
        needs: Vec<String>,
        /// What a device must have, as JSON: {"programs":["git"],"bytes":6000000}
        #[arg(long)]
        requires: Option<String>,
        /// Doing the step twice does no harm
        #[arg(long)]
        replay_safe: bool,
        /// What its checkpoints are written in
        #[arg(long, default_value = "")]
        format: String,
        /// Most it may move over all attempts
        #[arg(long)]
        budget_bytes: Option<u64>,
    },
    /// Record a fact jobs wait on, or a newer revision of it
    Fact {
        /// Such as r1/room.height
        name: String,
        /// The evidence's own id or version
        #[arg(long, required_unless_present = "withdrawn")]
        revision: Option<String>,
        /// It no longer stands
        #[arg(long, conflicts_with = "revision")]
        withdrawn: bool,
        /// Where it came from
        #[arg(long)]
        source: String,
    },
    /// Settle a lost attempt at a step that is not safe to repeat
    Reconcile {
        id: String,
        /// It did not happen, or doing it again is fine
        #[arg(
            long,
            required_unless_present = "happened",
            conflicts_with = "happened"
        )]
        retry: bool,
        /// It did happen: nothing is run again
        #[arg(long)]
        happened: bool,
    },
    /// Which of your devices could take the jobs that can start now. Starts nothing
    Plan {
        /// An `hq.placement_plan.v1` file with your declarations and an empty `jobs` list
        file: PathBuf,
    },
}

fn open(config: &HqConfig) -> Result<Database> {
    Database::open(&config.db_path())
}

pub fn run(config: &HqConfig, cmd: JobCmd) -> Result<()> {
    let db = open(config)?;
    let mut out = std::io::stdout();
    match cmd {
        JobCmd::Show { id } => {
            let view = db.with_conn(|c| t::job_view(c, &id))?;
            writeln!(out, "{}", serde_json::to_string_pretty(&view)?)?;
        }
        JobCmd::Set {
            id,
            needs,
            requires,
            replay_safe,
            format,
            budget_bytes,
        } => {
            let requires = match requires {
                Some(text) => serde_json::from_str(&text).context("--requires is a JSON object")?,
                None => Default::default(),
            };
            let spec = t::JobSpec {
                needs,
                requires,
                replay_safe,
                format,
                budget_bytes,
            };
            let view = db.with_conn(|c| {
                t::set_job(c, &id, &spec)?;
                t::job_view(c, &id)
            })?;
            writeln!(out, "{}", serde_json::to_string_pretty(&view)?)?;
        }
        JobCmd::Fact {
            name,
            revision,
            withdrawn: _,
            source,
        } => {
            let ready =
                db.with_conn(|c| t::record_fact(c, &name, revision.as_deref(), &source, "owner"))?;
            match ready.is_empty() {
                true => writeln!(out, "Recorded. No job became ready.")?,
                false => writeln!(out, "Recorded. Can start now: {}.", ready.join(", "))?,
            }
        }
        JobCmd::Reconcile { id, happened, .. } => {
            let found = match happened {
                true => t::Reconcile::Happened,
                false => t::Reconcile::Retry,
            };
            db.with_conn(|c| t::reconcile_job(c, &id, found))?;
            writeln!(out, "Settled.")?;
        }
        JobCmd::Plan { file } => plan(config, &db, &file, &mut out)?,
    }
    Ok(())
}

/// Places the open jobs with the device dry run (`docs/DEVICE_PLACEMENT.md`). A job already
/// claimed on a named device goes first, so its bytes are held there before anything else is
/// offered them.
fn plan(config: &HqConfig, db: &Database, file: &Path, out: &mut impl Write) -> Result<()> {
    let text = std::fs::read_to_string(file)
        .with_context(|| format!("could not read {}", file.display()))?;
    let mut plan = Plan::parse(&text)
        .with_context(|| format!("{} is not a plan HQ can read", file.display()))?;
    if !plan.jobs.is_empty() {
        bail!("leave `jobs` empty: they are read from your tasks (hq machines plan takes a list)");
    }
    let (devices, now) = match plan.devices.take() {
        Some(devices) => (
            devices,
            plan.now
                .context("a plan that lists its own devices must say `now`")?,
        ),
        None => (
            super::machines::advertisements(db)?,
            chrono::Utc::now().timestamp(),
        ),
    };
    let gib = config.agent_host.placement.need_gib();
    plan.compute_free_bytes
        .get_or_insert((gib * f64::from(1u32 << 30)) as u64);
    let node_ids: Vec<String> = devices.iter().map(|d| d.node_id.clone()).collect();
    let mut waiting = Vec::new();
    for (task, job, held_on) in db.with_conn(t::open_jobs)? {
        let view = db
            .with_conn(|c| t::job_view(c, &task.id))?
            .context("a job vanished while it was read")?;
        let mut why = view.waiting;
        if !task.blocked_by.is_empty() {
            why.push(format!("it waits on {}", task.blocked_by.join(", ")));
        }
        if !why.is_empty() {
            waiting.push(json!({ "task": task.display_id, "why": why }));
            continue;
        }
        let mut wanted = job.spec.requires.clone();
        wanted.insert("id".into(), task.display_id.clone().into());
        let mut wanted: Job = serde_json::from_value(Value::Object(wanted))
            .with_context(|| format!("{} asks for something HQ cannot read", task.display_id))?;
        wanted.deadline = task
            .due_date
            .as_deref()
            .and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
            .and_then(|d| d.and_hms_opt(23, 59, 59))
            .map(|d| d.and_utc().timestamp());
        if let Some(host) = held_on.filter(|h| node_ids.contains(h)) {
            wanted.only_nodes = vec![host];
            wanted.deadline = Some(i64::MIN);
        }
        plan.jobs.push(wanted);
    }
    let report = capability::decide(&plan, &devices, now);
    writeln!(
        out,
        "{}",
        serde_json::to_string_pretty(&json!({ "placement": report, "waiting": waiting }))?
    )?;
    Ok(())
}

pub fn unblocks(config: &HqConfig, fact: Option<&str>) -> Result<()> {
    let db = open(config)?;
    let answers = db.with_conn(|c| t::unblocks(c, fact, None))?;
    render(&answers, &mut std::io::stdout())
}

fn render(answers: &[t::Unblocks], out: &mut impl Write) -> Result<()> {
    if answers.is_empty() {
        writeln!(out, "No open job is waiting on a fact.")?;
    }
    for a in answers {
        let effort = match a.unestimated {
            0 => format!("{} min planned", a.effort_minutes),
            n => format!("{} min planned plus {n} not estimated", a.effort_minutes),
        };
        writeln!(
            out,
            "{} ({}): {} tasks behind it, {effort}",
            a.fact,
            a.evidence.replace('_', " "),
            a.blocked_outcomes
        )?;
        for d in &a.direct {
            let mut also = d.also_needs.clone();
            if d.also_waits_on_work {
                also.push("other work".into());
            }
            let also = match also.is_empty() {
                true => String::new(),
                false => format!("  (also waits on {})", also.join(", ")),
            };
            writeln!(out, "  {} {}{also}", d.task.task, d.task.title)?;
        }
        for l in &a.later {
            writeln!(
                out,
                "  then {} {}  (via {})",
                l.task.task,
                l.task.title,
                l.path.join(" > ")
            )?;
        }
        for r in &a.possibly_related {
            writeln!(
                out,
                "  maybe {} {}  (shares a note; confirm before counting it)",
                r.task, r.title
            )?;
        }
    }
    Ok(())
}
