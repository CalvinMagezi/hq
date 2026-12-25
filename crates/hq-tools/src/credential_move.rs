//! `lockbox_from_file`: a login or key that stands in a file on one of the owner's computers goes into
//! the Lockbox, without the agent that asks ever seeing it.
//!
//! `look` says where credentials stand in one named file, with the value hidden
//! (`hq_core::credential_finder`). `take` names one of them by its id and says what to keep it as. HQ
//! looks at the file again itself, files one card for the owner (`lockbox::door::from_file`) and, on
//! their signed yes, has the computer hand over that one value. The caller sends ids, names and sites
//! and hears names back: no argument and no reply has a value in it. The file is not changed.
//!
//! The computer's half is `crates/hq-host/src/credential_intake.rs`.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use async_trait::async_trait;
use hq_core::types::ValidationResult;
use hq_db::{Database, actors};
use hq_lockbox::{SendAs, Who};
use serde::Deserialize;
use serde_json::{Value, json};
use zeroize::Zeroizing;

use crate::agent_host::{AgentHostError, Host, OLD_LINK_CODE, blocking};
use crate::lockbox::door::{self, Answer, from_file};
use crate::lockbox::request;
use hq_tool_api::registry::HqTool;

pub const TOOL: &str = "lockbox_from_file";

const LOOK: &str = "host.credential_look";
const TAKE: &str = "host.credential_take";
/// How long a call waits for the owner. An MCP client gives up near a minute.
const WAIT: Duration = if cfg!(test) {
    Duration::from_millis(50)
} else {
    Duration::from_secs(25)
};
const POLL: Duration = Duration::from_millis(500);
const MAX_PATH_CHARS: usize = 500;

const BAD_CALL: &str = "`look` takes `path` and optionally `host`. `take` takes those, `sha256` and \
    `id` from a look, `items` (1 to 5 of name, label and account), `sites`, `send_as` (default typed) \
    and `reason`. Neither takes a value.";

#[derive(Deserialize)]
#[serde(deny_unknown_fields, tag = "action", rename_all = "snake_case")]
enum Call {
    Look {
        path: String,
        #[serde(default)]
        host: Option<String>,
    },
    Take(Take),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Take {
    path: String,
    #[serde(default)]
    host: Option<String>,
    sha256: String,
    id: String,
    items: Vec<request::ItemArg>,
    sites: Vec<String>,
    #[serde(default)]
    send_as: Option<String>,
    reason: String,
}

impl Call {
    fn read(args: &Value) -> Result<Self> {
        let call: Self = serde_json::from_value(request::without_runtime(args).context(BAD_CALL)?)
            .map_err(|_| anyhow!(BAD_CALL))?;
        request::plain(call.path(), "the path", MAX_PATH_CHARS)?;
        if let Self::Take(take) = &call {
            take.checked()?;
        }
        Ok(call)
    }

    fn path(&self) -> &str {
        match self {
            Self::Look { path, .. } => path,
            Self::Take(take) => &take.path,
        }
    }

    fn host(&self) -> Option<String> {
        let host = match self {
            Self::Look { host, .. } => host,
            Self::Take(take) => &take.host,
        };
        host.clone().filter(|h| !h.trim().is_empty())
    }
}

impl Take {
    fn checked(&self) -> Result<(crate::secret_intake::LockboxTarget, String)> {
        let (target, reason) = request::checked(
            &self.items,
            &self.sites,
            self.send_as.as_deref(),
            &self.reason,
        )?;
        let named = matches!(target.send_as, SendAs::Nowhere | SendAs::Basic);
        if named && target.items().iter().any(|i| i.account.is_none()) {
            bail!("give the `account` of each item: only the password is taken from the file");
        }
        Ok((target, reason))
    }
}

/// What HQ reads of a look. A computer with a newer build may say more.
#[derive(Deserialize)]
struct Look {
    path: String,
    sha256: String,
    findings: Vec<Seen>,
    accounts: Vec<Named>,
}

#[derive(Deserialize)]
struct Seen {
    id: String,
    #[serde(default)]
    line: u64,
    #[serde(default)]
    accounts: Vec<Named>,
    /// Missing when the finder hid it: then it is said to be doubtful.
    #[serde(default = "yes")]
    doubtful: bool,
}

#[derive(Deserialize)]
struct Named {
    #[serde(default)]
    name: String,
}

fn yes() -> bool {
    true
}

/// One of the two host methods on the computer the file is on.
type Ask = dyn Fn(&str, Value) -> std::result::Result<Value, AgentHostError> + Send + Sync;

fn failed(name: &str, e: &AgentHostError) -> anyhow::Error {
    match e {
        AgentHostError::Api { code, .. }
            if ["unsupported", "unknown_method", "gate_denied"].contains(&code.as_str()) =>
        {
            anyhow!(
                "{name} cannot look for logins in a file yet: HQ's host program there needs an update. Tell the owner."
            )
        }
        AgentHostError::Api { code, message } if code == OLD_LINK_CODE => anyhow!("{message}"),
        AgentHostError::Api { code, message } => {
            anyhow!("{name} did not do it ({code}): {message}")
        }
        other => anyhow!("{name} did not answer: {other}"),
    }
}

fn look(name: &str, ask: &Ask, path: &str) -> Result<Value> {
    ask(LOOK, json!({ "path": path })).map_err(|e| failed(name, &e))
}

/// What the card says and the yes covers, from HQ's own look and never from what the caller repeats.
fn planned(name: &str, ask: &Ask, take: &Take) -> Result<from_file::Move> {
    let (target, _) = take.checked()?;
    let look: Look = serde_json::from_value(look(name, ask, &take.path)?)
        .map_err(|_| anyhow!("{name} answered in a way HQ cannot read"))?;
    let seen = look.findings.iter().find(|f| f.id == take.id);
    let (Some(seen), true) = (seen, look.sha256 == take.sha256) else {
        bail!("the file is not what it was at that look: look again and take its new id");
    };
    // The computer's own name for the place goes on the card, and whoever made the folder chose it.
    let path = request::plain(&look.path, "the file's path", MAX_PATH_CHARS)?;
    let is_in = |list: &[Named], account: &str| list.iter().any(|a| a.name == account);
    let known = target
        .items()
        .iter()
        .map(|item| match item.account.as_deref() {
            Some(a) if is_in(&seen.accounts, a) => from_file::Known::WithValue,
            Some(a) if is_in(&look.accounts, a) => from_file::Known::InFile,
            _ => from_file::Known::No,
        })
        .collect();
    Ok(from_file::Move {
        computer: crate::helper_setup::place_of(name).to_string(),
        path,
        sha256: look.sha256,
        id: take.id.clone(),
        line: seen.line,
        doubtful: seen.doubtful,
        target,
        known,
    })
}

/// The one value, from the computer. What goes wrong here is said without quoting the reply.
fn fetch(name: &str, ask: &Ask, mv: &from_file::Move) -> Result<Zeroizing<String>> {
    let params = json!({ "path": mv.path, "sha256": mv.sha256, "id": mv.id });
    match ask(TAKE, params).map_err(|e| failed(name, &e))? {
        Value::Object(mut map) => match map.remove("value") {
            Some(Value::String(value)) => Ok(Zeroizing::new(value)),
            _ => bail!("{name} answered in a way HQ cannot read"),
        },
        _ => bail!("{name} answered in a way HQ cannot read"),
    }
}

pub struct LockboxFromFileTool {
    db: Arc<Database>,
}

impl LockboxFromFileTool {
    pub fn new(db: Arc<Database>) -> Self {
        Self { db }
    }

    async fn on(&self, host: Host, call: Call, actor: Option<&str>) -> Result<Value> {
        let name = host.name().to_string();
        if matches!(call, Call::Take(_)) {
            // Before the owner is asked. The call that brings the value is held to it again.
            let host = host.clone();
            let may_travel = blocking(move || host.takes_logins()).await?;
            may_travel.map_err(|e| failed(&name, &e))?;
        }
        let ask: Arc<Ask> = Arc::new(move |method, params| host.credential(method, &params));
        self.run(name, ask, call, actor).await
    }

    async fn run(
        &self,
        name: String,
        ask: Arc<Ask>,
        call: Call,
        actor: Option<&str>,
    ) -> Result<Value> {
        let who = door::caller(&self.db, actor)?;
        match call {
            Call::Look { path, .. } => blocking(move || look(&name, &*ask, &path)).await?,
            Call::Take(take) => self.take(name, ask, take, who).await,
        }
    }

    async fn take(&self, name: String, ask: Arc<Ask>, take: Take, who: Who) -> Result<Value> {
        let lockbox = hq_lockbox::installed()?;
        if let Some(why) = lockbox.trouble() {
            bail!(why);
        }
        let (target, reason) = take.checked()?;
        // Before anybody is asked. It is checked once more when storing.
        request::refuse_existing(&lockbox, &target)?;
        let mv = {
            let (name, ask) = (name.clone(), ask.clone());
            blocking(move || planned(&name, &*ask, &take)).await??
        };
        let deadline = tokio::time::Instant::now() + WAIT;
        loop {
            match from_file::ask(&self.db, &who, &mv, &reason)? {
                Answer::Yes => break,
                Answer::No => {
                    bail!("The owner declined. Do not ask again; ask them what they want instead.")
                }
                Answer::Waiting if tokio::time::Instant::now() >= deadline => {
                    return Ok(json!({
                        "status": "waiting",
                        "saved": [],
                        "message": "The owner has not answered yet. The card waits in HQ for them. Make this same call again later: it finds the same card, and runs once they approve.",
                    }));
                }
                Answer::Waiting => tokio::time::sleep(POLL).await,
            }
        }
        let db = self.db.clone();
        blocking(move || {
            from_file::store(&db, &lockbox, &who, &mv, || fetch(&name, &*ask, &mv))?;
            let saved: Vec<String> = mv.target.items().into_iter().map(|i| i.name).collect();
            anyhow::Ok(json!({
                "status": "saved",
                "saved": saved,
                "message": "It is in the Lockbox. HQ uses it for you by those names; you never get the value. The file still holds it.",
            }))
        })
        .await?
    }
}

#[async_trait]
impl HqTool for LockboxFromFileTool {
    fn name(&self) -> &str {
        TOOL
    }
    fn description(&self) -> &str {
        "Move a login or key from a file on one of the owner's computers into the Lockbox without seeing it. Use this instead of opening a file that may hold passwords. `look` (`path`, `host`): where credentials stand in that one file, values hidden. `take` (`path`, `sha256` and `id` from the look, `items`, `sites`, `send_as`, `reason`): the owner approves a card, then HQ moves that one value itself. Up to 5 accounts that share a password go in one call. When it says waiting, make the same call again later. Never replaces an item, never changes the file. Only text files in the home folder, not hidden ones."
    }
    fn parameters(&self) -> Value {
        let items = request::item_schema();
        json!({
            "type": "object",
            "required": ["action", "path"],
            "additionalProperties": false,
            "properties": {
                "action": { "type": "string", "enum": ["look", "take"] },
                "path": { "type": "string", "description": "One file: a full path on that computer, or ~/..." },
                "host": { "type": "string", "description": "The computer the file is on. Default: the only one connected." },
                "sha256": { "type": "string", "description": "take: from the look." },
                "id": { "type": "string", "description": "take: the finding's id from the look." },
                "items": items,
                "sites": { "type": "array", "items": { "type": "string" }, "description": "take: every site it is for, whole https origins such as https://app.example.com." },
                "send_as": { "type": "string", "description": "take: typed (default, a website login), basic, bearer or header:<name>." },
                "reason": { "type": "string", "description": "take: why, in one line the owner reads on the card." }
            }
        })
    }
    fn category(&self) -> &str {
        crate::lockbox::TOOL
    }
    fn is_read_only(&self) -> bool {
        false
    }
    async fn validate(&self, args: &Value) -> ValidationResult {
        ValidationResult::unless(Call::read(args).err().map(|e| e.to_string()))
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let call = Call::read(&args)?;
        let host: Host = match call.host() {
            Some(named) => blocking(move || crate::agent_host::host(Some(&named))).await??,
            None => blocking(crate::host_ready::only_reachable_host).await??,
        };
        let actor = args.get(actors::ACTOR_ARG).and_then(Value::as_str);
        self.on(host, call, actor).await
    }
}

#[cfg(test)]
mod tests;
