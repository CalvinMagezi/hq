//! `goal_propose`, `goal_control`, `goal_list`, `goal_get`, `goal_post`. None of them starts,
//! widens or reopens a goal: that is a tap on a card HQ made (`super::answers`).

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Result, bail};
use async_trait::async_trait;
use hq_core::goal::{MAX_LINES, Post, Spec, State, card};
use hq_db::Database;
use hq_db::goals::{self, Goal};
use hq_tool_api::registry::HqTool;
use hq_tool_api::util::arg_str;
use serde_json::{Value, json};

use super::answers::{Cx, build_charter, resume, steer, stop};
use super::checks::HqProbe;
use super::{key, note, raise, view};
use crate::harness_session::job_card::scope_of;

pub fn create_goal_tools(db: Arc<Database>, vault: PathBuf) -> Vec<Box<dyn HqTool>> {
    vec![
        Box::new(GoalPropose {
            db: db.clone(),
            vault: vault.clone(),
        }),
        Box::new(GoalControl {
            db: db.clone(),
            vault,
        }),
        Box::new(GoalList { db: db.clone() }),
        Box::new(GoalGet { db: db.clone() }),
        Box::new(GoalPost { db }),
    ]
}

/// The owner's own chat: not a helper, a team key or a connector.
fn is_owner_chat(args: &Value) -> bool {
    args.get(crate::provenance::NATIVE_SESSION_ARG).is_some()
        && !crate::harness_session::is_tasks_scope(args)
        && crate::harness_session::caller_session(args).is_none()
        && !crate::host_update::acting_for_another(args)
}

fn tainted(args: &Value) -> bool {
    args.get(crate::tasks::TAINTED_SESSION_ARG)
        .and_then(Value::as_bool)
        == Some(true)
}

/// Who a post or a draft is from.
fn author(args: &Value) -> String {
    if let Some(session) = crate::harness_session::caller_session(args) {
        return hq_db::actors::helper(session);
    }
    if let Some(label) = crate::harness_session::connector_label(args) {
        return crate::harness_session::connector_actor(label);
    }
    let named = hq_db::tasks::clean_label(&arg_str(args, "actor"));
    if named.is_empty() { "hq".into() } else { named }
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// What the model does once an interview is open.
const NEXT_ASK: &str = "Look first: search the vault, tasks and repositories for what you can learn yourself, and list it under assumptions. Then ask only what you could not find, at most 6 questions on at most 2 ask_owner cards, each with choices and a recommended answer, in this order: how many and how it is checked; by when; what must not be touched; who else is affected; what only the owner can do; what should make HQ stop early. Then call goal_propose again with this goal_id and the full goal.";

struct GoalPropose {
    db: Arc<Database>,
    vault: PathBuf,
}

impl GoalPropose {
    /// Starts an interview: a draft with only its words, so HQ can count the questions. With a
    /// `goal_id`, the interview takes up a draft that is already there.
    fn interview(&self, args: &Value) -> Result<Value> {
        let thread = scope_of(args);
        let goal_id = arg_str(args, "goal_id");
        let goal = if goal_id.is_empty() {
            let title = arg_str(args, "title");
            if title.trim().is_empty() {
                bail!("give `title`: the goal as the owner said it");
            }
            let spec = Spec::draft(&title, &arg_str(args, "why"), &arg_str(args, "area"));
            self.db.with_conn(|c| {
                goals::insert(c, &spec, State::Clarifying, thread.as_deref(), now())
            })?
        } else {
            self.take_up(args, &goal_id, thread.as_deref())?
        };
        Ok(json!({
            "goal_id": goal.id,
            "state": "clarifying",
            "title": goal.spec.title,
            "why": goal.spec.why,
            "next": NEXT_ASK,
        }))
    }

    fn take_up(&self, args: &Value, goal_id: &str, thread: Option<&str>) -> Result<goals::Goal> {
        if !is_owner_chat(args) {
            bail!("only the owner's own chat sets up a draft");
        }
        self.db.with_conn(|c| {
            let open = [State::Draft, State::Clarifying];
            if !goals::transition(c, goal_id, &open, State::Clarifying, None, now())? {
                let goal = goals::require(c, goal_id)?;
                bail!("{goal_id} is {}, not a draft", goal.state.as_str());
            }
            if let Some(thread) = thread {
                goals::set_thread(c, goal_id, thread)?;
            }
            goals::log(c, goal_id, "interview", "Interview started", now())?;
            goals::require(c, goal_id)
        })
    }

    fn propose(&self, args: &Value) -> Result<Value> {
        let spec = Spec::parse(args).map_err(|e| anyhow::anyhow!(e))?;
        build_charter(&spec, vec!["goal".into()]).map_err(|e| anyhow::anyhow!(e))?;
        let goal_id = arg_str(args, "goal_id");
        let existing = if goal_id.is_empty() {
            None
        } else {
            Some(self.db.with_conn(|c| goals::require(c, &goal_id))?)
        };
        if let Some(goal) = &existing
            && !matches!(goal.state, State::Draft | State::Clarifying | State::Ready)
        {
            return self.change(args, goal, spec);
        }
        if args.get("overlap_ok").and_then(Value::as_bool) != Some(true) {
            let open = self.db.with_conn(|c| goals::list(c, true))?;
            if let Some(other) = open.iter().find(|g| {
                existing.as_ref().is_none_or(|e| e.id != g.id)
                    && (g.state.is_running() || g.state == State::Ready)
                    && spec.clashes_with(&g.spec)
            }) {
                bail!(
                    "push back: this overlaps {} (\"{}\"). Steer or change that goal, or if the owner wants both, pass overlap_ok: true",
                    other.id,
                    other.spec.title
                );
            }
        }
        let owner = is_owner_chat(args);
        let state = if owner { State::Ready } else { State::Draft };
        let thread = scope_of(args);
        let goal = self.db.with_conn(|c| match &existing {
            Some(g) => {
                goals::set_spec(c, &g.id, &spec, state, now())?;
                goals::require(c, &g.id)
            }
            None => goals::insert(c, &spec, state, thread.as_deref(), now()),
        })?;
        if !owner {
            return Ok(json!({
                "goal_id": goal.id,
                "state": "draft",
                "next": "Kept as a draft. Only the owner's own chat puts a goal card in front of the owner.",
            }));
        }
        let mut card = card::goal_card(&goal.spec);
        if tainted(args) {
            card.context.push_str(
                "\n\nHQ read outside text while drafting this: check the folders, repositories and commands.",
            );
        }
        raise(&self.db, key("card", &goal, ""), &card, chrono::Utc::now())?;
        Ok(json!({
            "goal_id": goal.id,
            "state": "ready",
            "next": "The goal card is in front of the owner. Say so in one line and stop: nothing starts until they tap Start. Do not ask again.",
        }))
    }

    /// New done lines, scope or end date for a goal already running: a card, never applied here.
    fn change(&self, args: &Value, goal: &Goal, spec: Spec) -> Result<Value> {
        if !is_owner_chat(args) {
            bail!("only the owner's own chat proposes a change to a running goal");
        }
        let mut spec = spec;
        spec.steering = goal.spec.steering.clone();
        self.db
            .with_conn(|c| goals::set_pending(c, &goal.id, Some(&spec)))?;
        let extra = now().to_string();
        let change = card::ask(
            &format!("Change goal: {}", goal.spec.title),
            card::goal_context(&spec),
            ("change", "Apply this change?"),
            &[("yes", "Apply it", false), ("no", "Keep as it was", true)],
            hq_core::ask::Risk::R2,
        );
        raise(
            &self.db,
            key("change", goal, &extra),
            &change,
            chrono::Utc::now(),
        )?;
        note::append(&self.vault, goal, "A change was proposed", now())?;
        Ok(json!({
            "goal_id": goal.id,
            "state": goal.state.as_str(),
            "next": "The change waits for the owner's tap on its card.",
        }))
    }
}

#[async_trait]
impl HqTool for GoalPropose {
    fn name(&self) -> &str {
        "goal_propose"
    }
    fn description(&self) -> &str {
        "Turn what the owner is trying to achieve (\"Goal: ...\", \"set a goal\") into a goal card. \
         First stage \"interview\" with the title, then look things up, ask only what is unknown, \
         and call again with goal_id and the full goal. Pushes back when nothing can be checked or \
         nobody benefits. Starts nothing: the owner taps Start. Also proposes changes to a running \
         goal, and takes up a draft the owner names (interview with its goal_id)."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "stage": { "type": "string", "enum": ["interview", "propose"] },
                "goal_id": { "type": "string" },
                "title": { "type": "string", "description": "The goal in one sentence" },
                "why": { "type": "string", "description": "Who benefits and how" },
                "area": { "type": "string", "description": "A venture name, personal or experiment" },
                "done": {
                    "type": "array",
                    "description": format!("1 to {MAX_LINES} lines of {{text, check: count|command|file|link|judged, target (count), cwd+argv+frozen+host (command), path (file), url (link)}}"),
                    "items": { "type": "object" }
                },
                "in_scope": { "type": "object", "description": "{repos: [owner/repo], folders: [whole paths], hosts: [], other: []}" },
                "out_of_scope": { "type": "array", "items": { "type": "string" } },
                "needs_owner": { "type": "array", "items": { "type": "string" } },
                "assumptions": { "type": "array", "items": { "type": "string" } },
                "first_steps": {
                    "type": "array",
                    "description": "The first tasks: {title, line, skill: code|research|writing|browser, acceptance: [], waits_on: [n], folder, repo, key (for a counted item)}",
                    "items": { "type": "object" }
                },
                "ends_in_days": { "type": "integer" },
                "review_every_days": { "type": "integer" },
                "helpers_at_once": { "type": "integer" },
                "owner_reserve_percent": { "type": "number" },
                "stream": { "type": "boolean", "description": "Work that keeps arriving, not a list to fill" },
                "overlap_ok": { "type": "boolean" }
            },
            "required": []
        })
    }
    fn category(&self) -> &str {
        "tasks"
    }
    fn search_hint(&self) -> Option<&str> {
        Some("set a goal, plan until it is met")
    }
    async fn execute(&self, args: Value) -> Result<Value> {
        if crate::harness_session::is_tasks_scope(&args)
            || crate::harness_session::caller_session(&args).is_some()
        {
            bail!("a helper or a team does not propose goals; post what you think with goal_post");
        }
        if arg_str(&args, "stage") == "interview" {
            self.interview(&args)
        } else {
            self.propose(&args)
        }
    }
}

struct GoalControl {
    db: Arc<Database>,
    vault: PathBuf,
}

#[async_trait]
impl HqTool for GoalControl {
    fn name(&self) -> &str {
        "goal_control"
    }
    fn description(&self) -> &str {
        "The owner's own steering of a goal, from their words in this chat: steer (\"less tech, more \
         farmers\"), pause, resume or drop. Takes effect at once. New done lines, scope or end date go \
         through goal_propose, which asks the owner."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "goal_id": { "type": "string" },
                "action": { "type": "string", "enum": ["steer", "pause", "resume", "drop"] },
                "text": { "type": "string", "description": "The owner's words, for steer" }
            },
            "required": ["goal_id", "action"]
        })
    }
    fn category(&self) -> &str {
        "tasks"
    }
    fn search_hint(&self) -> Option<&str> {
        Some("steer, pause, drop a goal")
    }
    async fn execute(&self, args: Value) -> Result<Value> {
        if !is_owner_chat(&args) {
            bail!("only the owner's own chat steers, pauses or drops a goal");
        }
        let goal = self
            .db
            .with_conn(|c| goals::require(c, &arg_str(&args, "goal_id")))?;
        let action = arg_str(&args, "action");
        let now = now();
        let cx = Cx {
            db: &self.db,
            vault: &self.vault,
            probe: &HqProbe,
        };
        match action.as_str() {
            "pause" | "drop" => {
                let to = if action == "pause" {
                    State::Paused
                } else {
                    State::Dropped
                };
                let moved = stop(&cx, &goal, to, "the owner asked in chat", now)?;
                Ok(json!({ "goal_id": goal.id, "changed": moved, "state": to.as_str() }))
            }
            "steer" | "resume" => {
                if tainted(&args) {
                    bail!(
                        "this chat read outside text, so that goes through goal_propose, which asks the owner"
                    );
                }
                if action == "resume" {
                    let done = resume(&cx, &goal, now)?;
                    return Ok(json!({ "goal_id": goal.id, "done": done }));
                }
                steer(&cx, &goal, &arg_str(&args, "text"), now)?;
                Ok(json!({
                    "goal_id": goal.id,
                    "steered": true,
                    "note": "Claims made before this must be read again before saving.",
                }))
            }
            _ => bail!("action is steer, pause, resume or drop"),
        }
    }
}

struct GoalList {
    db: Arc<Database>,
}

#[async_trait]
impl HqTool for GoalList {
    fn is_read_only(&self) -> bool {
        true
    }
    fn name(&self) -> &str {
        "goal_list"
    }
    fn description(&self) -> &str {
        "The owner's goals: state, each done line's progress and what waits on the owner."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": { "all": { "type": "boolean", "description": "Include met and dropped" } }
        })
    }
    fn category(&self) -> &str {
        "tasks"
    }
    fn search_hint(&self) -> Option<&str> {
        Some("goals and their progress")
    }
    async fn execute(&self, args: Value) -> Result<Value> {
        let all = args.get("all").and_then(Value::as_bool).unwrap_or(false);
        let goals = self.db.with_conn(|c| goals::list(c, !all))?;
        let now = now();
        let rows = goals
            .iter()
            .map(|g| view::summary(&self.db, g, now))
            .collect::<Result<Vec<_>>>()?;
        Ok(json!({ "goals": rows }))
    }
}

struct GoalGet {
    db: Arc<Database>,
}

#[async_trait]
impl HqTool for GoalGet {
    fn is_read_only(&self) -> bool {
        true
    }
    fn name(&self) -> &str {
        "goal_get"
    }
    fn description(&self) -> &str {
        "One goal in full: done lines, scope, the owner's steering, tasks and who holds them, the \
         latest 10 posts and recent history. Read it before claiming a goal task."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": { "goal_id": { "type": "string" } },
            "required": ["goal_id"]
        })
    }
    fn category(&self) -> &str {
        "tasks"
    }
    fn search_hint(&self) -> Option<&str> {
        Some("one goal and its board")
    }
    async fn execute(&self, args: Value) -> Result<Value> {
        view::full(&self.db, &arg_str(&args, "goal_id"), now())
    }
}

struct GoalPost {
    db: Arc<Database>,
}

#[async_trait]
impl HqTool for GoalPost {
    fn name(&self) -> &str {
        "goal_post"
    }
    fn description(&self) -> &str {
        "Post on a goal's board about a task or a done line: finding (evidence and source, no \
         verdict; `item` proposes a new list item), handoff (what finished), blocked (with what was \
         tried), question (one; `answers` answers one once), or tried_failed. A post never starts \
         work; HQ plans from it. No \
         greetings, thanks or votes."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "goal_id": { "type": "string", "description": "Optional when `task` is given" },
                "kind": { "type": "string", "enum": ["finding", "handoff", "blocked", "question", "tried_failed"] },
                "body": { "type": "string" },
                "task": { "type": "string" },
                "line": { "type": "integer", "description": "Done line number" },
                "source": { "type": "string" },
                "tried": { "type": "string" },
                "answers": { "type": "integer", "description": "The number of the question this answers" },
                "evidence": { "type": "array", "description": "{type: link, url} | {type: file, path} | {type: command, argv, exit} | {type: count, n}", "items": { "type": "object" } },
                "item": { "type": "object", "description": "finding only: {key, title}, such as person:jane-doe" },
                "actor": { "type": "string" }
            },
            "required": ["kind", "body"]
        })
    }
    fn category(&self) -> &str {
        "tasks"
    }
    fn search_hint(&self) -> Option<&str> {
        Some("post on a goal board")
    }
    async fn execute(&self, args: Value) -> Result<Value> {
        let task_ref = arg_str(&args, "task");
        let task = if task_ref.is_empty() {
            None
        } else {
            let found = self.db.with_conn(|c| goals::task(c, &task_ref))?;
            Some(found.ok_or_else(|| anyhow::anyhow!("{task_ref} is not a goal's task"))?)
        };
        let mut goal_id = arg_str(&args, "goal_id");
        if let Some(t) = &task {
            if !goal_id.is_empty() && goal_id != t.goal_id {
                bail!("{task_ref} belongs to {}, not {goal_id}", t.goal_id);
            }
            goal_id = t.goal_id.clone();
        }
        if goal_id.is_empty() {
            bail!("give `goal_id`, or a goal `task`");
        }
        let goal = self.db.with_conn(|c| goals::require(c, &goal_id))?;
        let mut post = Post::parse(&args, goal.spec.done.len()).map_err(|e| anyhow::anyhow!(e))?;
        if let Some(t) = &task {
            post.task = Some(t.display_id.clone());
            post.line = post.line.or(Some(t.line as usize));
        }
        if !goal.state.takes_work() {
            bail!(goal.state.refusal());
        }
        let author = author(&args);
        let now = now();
        let (id, repeat) = self.db.with_conn(|c| {
            if let Some(t) = &task {
                goals::write_refusal(c, &t.task_id)?;
            }
            if let Some(why) = goals::post_refusal(c, &goal.id, &post)? {
                bail!(why);
            }
            if let Some(id) = goals::same_post(c, &goal.id, &post)? {
                return Ok((id, true));
            }
            Ok((goals::add_post(c, &goal.id, &post, &author, now)?, false))
        })?;
        let mut out = json!({ "posted": id, "goal_id": goal.id });
        if repeat {
            out["already_there"] = json!(true);
        }
        Ok(out)
    }
}
