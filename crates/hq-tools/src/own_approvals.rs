//! What a connected app may do about its own requests for the owner's yes: see where each stands
//! (`approval_status`), take back one that still waits (`approval_withdraw`) and run an approved
//! one without typing the call again (`approval_run`).
//!
//! The caller is the connection the transport proved (`_hq_actor`), so one connection never sees
//! another's requests. None of these answers a card. `approval_run` does nothing here: the
//! connector guard (`hq-web` `oauth::guard`) swaps in the held call and puts it through the same
//! gate as a call sent again.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, bail};
use async_trait::async_trait;
use chrono::{DateTime, SecondsFormat, Utc};
use hq_db::Database;
use hq_db::connector_requests::{self as requests, Request, State};
use hq_tool_api::registry::HqTool;
use serde_json::{Value, json};

pub const STATUS_TOOL: &str = "approval_status";
pub const WITHDRAW_TOOL: &str = "approval_withdraw";
pub const RUN_TOOL: &str = "approval_run";
/// The three, for the gateway, which opens them to connections only.
pub const TOOLS: [&str; 3] = [STATUS_TOOL, WITHDRAW_TOOL, RUN_TOOL];

/// Requests one list answers with.
const LIST_LIMIT: usize = 15;
/// Characters of the arguments a list shows; one request by id shows all of them.
const PREVIEW_CHARS: usize = 160;
/// The longest a look may hold for an answer.
const MAX_WAIT_SECS: u64 = 120;
/// How often a held look reads the request again.
const ANSWER_POLL: Duration = Duration::from_millis(500);
const GRANT_ACTOR_PREFIX: &str = "grant:";
const NOT_A_CONNECTION: &str = "Only a connected app has approval requests of its own, and this \
                                call did not come from one.";

/// Where the owner sees a waiting request, said to the app that raised it.
pub const WHERE: &str =
    "The owner sees it in HQ under Needs you, on their phone and the web, and answers there.";

/// Said when the owner has stepped away, so the app does not expect an answer soon.
pub fn away_line(db: &Database) -> Option<String> {
    let (_, end) = hq_db::charters::last_walk_away(db).ok().flatten()?;
    let now = Utc::now().timestamp();
    let until = DateTime::from_timestamp(end, 0)?;
    (now < end).then(|| {
        format!(
            "They have stepped away until {}, and requests are held quietly until then.",
            stamp(until)
        )
    })
}

pub fn stamp(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn grant_of(args: &Value) -> Result<&str> {
    args[hq_db::actors::ACTOR_ARG]
        .as_str()
        .and_then(|a| a.strip_prefix(GRANT_ACTOR_PREFIX))
        .filter(|id| !id.is_empty())
        .ok_or_else(|| anyhow::anyhow!(NOT_A_CONNECTION))
}

/// What the app should do next about a request in this state.
pub fn next_step(state: State, id: &str) -> String {
    match state {
        State::Waiting => format!(
            "Nothing has run. Do not send the call again. To wait for the answer, call \
             {STATUS_TOOL} with id {id} and wait_seconds up to {MAX_WAIT_SECS}. To take it back: \
             {WITHDRAW_TOOL} with id {id}."
        ),
        State::Approved => format!(
            "Approved and not yet run. Run it with {RUN_TOOL} and id {id} before lapses_at."
        ),
        State::ApprovalLapsed => {
            "Nothing ran: the approval ran out unused. Send the call again to ask anew.".into()
        }
        State::Started => {
            "The approval was used and HQ has no record of how the call ended. Check \
                           whether it happened before asking again."
                .into()
        }
        State::Done => "It ran. Do not run it again.".into(),
        State::Failed => "It was run and reported an error. Check what happened before asking \
                          again."
            .into(),
        State::Refused => "Nothing ran. See detail for why.".into(),
        State::Declined => "The owner said no. Do not send it again as it is; see owner_note, or \
                            ask them what they want instead."
            .into(),
        State::Lapsed => {
            "Nobody answered in time and nothing ran. Ask again only if it still matters.".into()
        }
        State::Withdrawn => "Taken back before an answer. Nothing ran.".into(),
        State::Replaced => "Set aside for a newer request. Nothing ran.".into(),
    }
}

fn view(request: &Request, whole: bool) -> Value {
    let args = crate::approval_note::args_in_body(&request.body).unwrap_or_default();
    let mut out = json!({
        "id": request.id,
        "tool": request.tool,
        "state": request.state.as_str(),
        "next": next_step(request.state, &request.id),
    });
    out["arguments"] = if whole {
        serde_json::from_str(args).unwrap_or_else(|_| json!(args))
    } else {
        json!(hq_db::card_withdraw::plain_line(args, PREVIEW_CHARS))
    };
    for (key, at) in [
        ("asked_at", request.asked_at),
        ("lapses_at", request.lapses_at),
        ("answered_at", request.answered_at),
    ] {
        if let Some(at) = at {
            out[key] = json!(stamp(at));
        }
    }
    if let Some(note) = &request.owner_note {
        out["owner_note"] = json!(note);
    }
    if let Some(detail) = &request.detail {
        out["detail"] = json!(detail);
    }
    out
}

fn id_of(args: &Value) -> Result<&str> {
    args["id"]
        .as_str()
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| anyhow::anyhow!("id is required: {STATUS_TOOL} lists your requests."))
}

pub struct ApprovalStatusTool {
    db: Arc<Database>,
}

pub struct ApprovalWithdrawTool {
    db: Arc<Database>,
}

pub struct ApprovalRunTool;

impl ApprovalStatusTool {
    pub fn new(db: Arc<Database>) -> Self {
        Self { db }
    }

    /// How many of the connection's requests still wait, or whether the one named does.
    fn waiting(&self, grant: &str, id: Option<&str>) -> Result<usize> {
        Ok(match id {
            Some(id) => usize::from(
                requests::get(&self.db, grant, id)?.is_some_and(|r| r.state == State::Waiting),
            ),
            None => requests::list(&self.db, grant, LIST_LIMIT)?
                .iter()
                .filter(|r| r.state == State::Waiting)
                .count(),
        })
    }

    /// Returns when the owner has answered one of what waits, or `wait` has passed. It only reads.
    /// Not at all while they are away: nothing will be answered until they are back.
    async fn hold(&self, grant: &str, id: Option<&str>, wait: Duration) -> Result<()> {
        if wait.is_zero() || away_line(&self.db).is_some() {
            return Ok(());
        }
        let until = tokio::time::Instant::now() + wait;
        let before = self.waiting(grant, id)?;
        while before > 0
            && tokio::time::Instant::now() < until
            && self.waiting(grant, id)? >= before
        {
            tokio::time::sleep(ANSWER_POLL).await;
        }
        Ok(())
    }
}

/// How long a look holds for an answer.
fn wait_of(args: &Value) -> Duration {
    let asked = args["wait_seconds"].as_u64().unwrap_or(0);
    Duration::from_secs(asked.min(MAX_WAIT_SECS))
}

impl ApprovalWithdrawTool {
    pub fn new(db: Arc<Database>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl HqTool for ApprovalStatusTool {
    fn name(&self) -> &str {
        STATUS_TOOL
    }

    fn description(&self) -> &str {
        "Your own calls that needed the owner's approval: whether each is still waiting, approved \
         and ready to run, done, failed, declined (with their reason if they gave one) or lapsed. \
         Look here instead of sending the call again. Pass id for one request with its full \
         arguments, and wait_seconds to hold until they answer it, so they need not tell you."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "id": {"type": "string", "description": "One request, by the id HQ gave."},
                "wait_seconds": {"type": "integer", "description": "Hold this long for an answer, at most 120: to the request with that id, or without an id to any that waits. 0 or left out looks and returns at once."}
            }
        })
    }

    fn category(&self) -> &str {
        "system"
    }

    fn search_hint(&self) -> Option<&str> {
        Some("is my call approved yet, waiting for the owner, pending approval, declined why")
    }

    fn is_read_only(&self) -> bool {
        true
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let grant = grant_of(&args)?;
        let id = args["id"].as_str().map(str::trim).filter(|s| !s.is_empty());
        self.hold(grant, id, wait_of(&args)).await?;
        if let Some(id) = id {
            let Some(request) = requests::get(&self.db, grant, id)? else {
                bail!("No request of yours has that id.");
            };
            let mut out = view(&request, true);
            if request.state == State::Waiting {
                out["where"] = json!(WHERE);
                if let Some(away) = away_line(&self.db) {
                    out["owner_away"] = json!(away);
                }
            }
            return Ok(out);
        }
        let list = requests::list(&self.db, grant, LIST_LIMIT)?;
        let waiting = list.iter().filter(|r| r.state == State::Waiting).count();
        let mut out = json!({
            "waiting": waiting,
            "requests": list.iter().map(|r| view(r, false)).collect::<Vec<_>>(),
        });
        if waiting > 0 {
            out["where"] = json!(WHERE);
            if let Some(away) = away_line(&self.db) {
                out["owner_away"] = json!(away);
            }
        }
        Ok(out)
    }
}

#[async_trait]
impl HqTool for ApprovalWithdrawTool {
    fn name(&self) -> &str {
        WITHDRAW_TOOL
    }

    fn description(&self) -> &str {
        "Take back one of your own requests that still waits for the owner, when you no longer need \
         it or are about to ask for something else instead. It answers nothing and runs nothing."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "id": {"type": "string", "description": "The request's id."},
                "why": {"type": "string", "description": "One short line the owner can read."}
            },
            "required": ["id"]
        })
    }

    fn category(&self) -> &str {
        "system"
    }

    fn search_hint(&self) -> Option<&str> {
        Some("cancel my pending approval request, take it back, withdraw")
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let grant = grant_of(&args)?;
        let id = id_of(&args)?;
        let who = args["_hq_connector"].as_str().unwrap_or("The app");
        let why = match args["why"].as_str().map(str::trim) {
            Some(why) if !why.is_empty() => format!("{who} took it back, saying: {why}"),
            _ => format!("{who} took it back"),
        };
        match requests::withdraw(&self.db, grant, id, &why)? {
            Some(key) => {
                let now = Utc::now().timestamp();
                self.db
                    .with_conn(|c| hq_db::mcp_tasks::cancel_for_key(c, grant, &key, now))?;
                Ok(json!({"id": id, "state": State::Withdrawn.as_str()}))
            }
            None => match requests::get(&self.db, grant, id)? {
                Some(request) => bail!(
                    "Not taken back: it is {} now. {}",
                    request.state.as_str(),
                    next_step(request.state, id)
                ),
                None => bail!("No request of yours has that id."),
            },
        }
    }
}

#[async_trait]
impl HqTool for ApprovalRunTool {
    fn name(&self) -> &str {
        RUN_TOOL
    }

    fn description(&self) -> &str {
        "Run a call of yours that the owner has approved, by its request id, so you need not send \
         its arguments again. It runs exactly what they approved, once."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "id": {"type": "string", "description": "The approved request's id."}
            },
            "required": ["id"]
        })
    }

    fn category(&self) -> &str {
        "system"
    }

    fn search_hint(&self) -> Option<&str> {
        Some("owner approved my call, now run it")
    }

    async fn execute(&self, _args: Value) -> Result<Value> {
        bail!("{RUN_TOOL} is for a connected app, called on its own with hq_write. Nothing ran.")
    }
}
