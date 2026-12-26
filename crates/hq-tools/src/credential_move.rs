//! `lockbox_from_file`: a login or key that stands in a file on one of the owner's computers goes into
//! the Lockbox, without the agent that asks ever seeing it.
//!
//! `look` says where credentials stand in one named file, with the value hidden
//! (`hq_core::credential_finder`). `take` names one of them by its id and says what to keep it as. HQ
//! looks at the file again itself, files one card for the owner (`lockbox::door::from_file`) and, on
//! their signed yes, has the computer hand over that one value. The caller sends ids, names and sites
//! and hears names back: no argument and no reply has a value in it. The file is not changed by that.
//! `clean` asks the owner once more, on a card of its own, and puts the item's name where the value
//! stood, once HQ has seen that the Lockbox holds exactly that value. `sweep`, for the owner's own chat
//! alone, says which files in whole folders hold one.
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

pub(crate) mod sweep;

pub const TOOL: &str = "lockbox_from_file";

const LOOK: &str = "host.credential_look";
const TAKE: &str = "host.credential_take";
const CLEAN: &str = "host.credential_clean";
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
    and `reason`. `clean` takes `path`, `host`, `sha256`, `id`, `item` (the name it has in the Lockbox) \
    and `reason`. None takes a value.";
const OUTSIDE: &str = "Move a login or key from a file on one of the owner's computers into the Lockbox without seeing it. Use this instead of opening a file that may hold passwords. `look`: where credentials stand in that one file, values hidden. `take`: the owner approves a card, then HQ moves that one value itself; up to 5 accounts that share a password go in one call. `clean`, after a take and only if the owner wants it: on another card, HQ puts the item's name where the value stood (.md, .markdown, .txt). When it says waiting, make the same call again later. Never replaces an item. Text files in the home folder only, not hidden ones except agents' own memory, rules and skills notes.";
const IN_CHAT: &str = "Find logins and keys left in files on the owner's computers and move them into the Lockbox, values hidden from you. Never open such a file yourself. `sweep`: which files in some folders hold one. `look`: where in one file. `take`: on the owner's card, HQ stores that one value; accounts that share a password go in one call. `clean`, after a take and only if the owner wants it: on another card, HQ puts the item's name where the value stood (.md, .markdown, .txt). When it says waiting, make the same call again later. Never replaces an item.";
const NOT_OUTSIDE: &str = "Only HQ's own chat goes through whole folders, since the answer is a map of \
    where the owner's passwords are. Look at one file, or tell the owner to ask HQ.";
const MAX_FOLDERS: usize = 10;

/// Whether a call goes through whole folders.
pub fn scans(args: &Value) -> bool {
    args.get("action").and_then(Value::as_str) == Some("sweep")
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, tag = "action", rename_all = "snake_case")]
enum Call {
    Look {
        path: String,
        #[serde(default)]
        host: Option<String>,
    },
    Take(Take),
    Clean(Clean),
    Sweep {
        folders: Vec<String>,
        #[serde(default)]
        host: Option<String>,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Clean {
    path: String,
    #[serde(default)]
    host: Option<String>,
    sha256: String,
    id: String,
    item: String,
    reason: String,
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
        for path in call.paths() {
            request::plain(path, "a path", MAX_PATH_CHARS)?;
        }
        match &call {
            Self::Look { .. } => {}
            Self::Sweep { folders, .. } => {
                if folders.is_empty() || folders.len() > MAX_FOLDERS {
                    bail!(
                        "name 1 to {MAX_FOLDERS} `folders` the owner chose, ~ for the whole home folder"
                    );
                }
            }
            Self::Take(take) => {
                take.checked()?;
            }
            Self::Clean(clean) => {
                clean.checked()?;
            }
        }
        Ok(call)
    }

    fn paths(&self) -> &[String] {
        match self {
            Self::Look { path, .. } => std::slice::from_ref(path),
            Self::Take(take) => std::slice::from_ref(&take.path),
            Self::Clean(clean) => std::slice::from_ref(&clean.path),
            Self::Sweep { folders, .. } => folders,
        }
    }

    fn host(&self) -> Option<String> {
        let host = match self {
            Self::Look { host, .. } | Self::Sweep { host, .. } => host,
            Self::Take(take) => &take.host,
            Self::Clean(clean) => &clean.host,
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

impl Clean {
    /// The reason, once the rest is seen to be right.
    fn checked(&self) -> Result<String> {
        hq_lockbox::check_name(&self.item)?;
        request::reason(&self.reason)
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

/// One of the host's credential methods on the computer the file is on.
type Ask<'a> = dyn Fn(&str, Value) -> std::result::Result<Value, AgentHostError> + Send + Sync + 'a;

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

fn look(name: &str, ask: &Ask<'_>, path: &str) -> Result<Value> {
    ask(LOOK, json!({ "path": path })).map_err(|e| failed(name, &e))
}

/// HQ's own look at a file, and the value `id` names in it, if the file is still what `sha256` says.
fn seen(name: &str, ask: &Ask<'_>, path: &str, sha256: &str, id: &str) -> Result<(Look, Seen)> {
    let mut look: Look = serde_json::from_value(look(name, ask, path)?)
        .map_err(|_| anyhow!("{name} answered in a way HQ cannot read"))?;
    let at = look.findings.iter().position(|f| f.id == id);
    let (Some(at), true) = (at, look.sha256 == sha256) else {
        bail!("the file is not what it was at that look: look again and take its new id");
    };
    // The computer's own name for the place goes on the card, and whoever made the folder chose it.
    look.path = request::plain(&look.path, "the file's path", MAX_PATH_CHARS)?;
    let seen = look.findings.swap_remove(at);
    Ok((look, seen))
}

/// What the card says and the yes covers, from HQ's own look and never from what the caller repeats.
fn planned(name: &str, ask: &Ask<'_>, take: &Take) -> Result<from_file::Move> {
    let (target, _) = take.checked()?;
    let (look, seen) = seen(name, ask, &take.path, &take.sha256, &take.id)?;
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
        path: look.path,
        sha256: look.sha256,
        id: seen.id,
        line: seen.line,
        doubtful: seen.doubtful,
        target,
        known,
    })
}

/// What the card about cleaning a file says, from HQ's own look and the Lockbox's own list.
fn cleaned(
    name: &str,
    ask: &Ask<'_>,
    clean: &Clean,
    item: hq_lockbox::Meta,
) -> Result<from_file::Clean> {
    let (look, seen) = seen(name, ask, &clean.path, &clean.sha256, &clean.id)?;
    if seen.doubtful {
        bail!(
            "that value may be only part of the password, or hold more than it, so HQ does not take it out. Ask the owner to change line {} by hand.",
            seen.line
        );
    }
    Ok(from_file::Clean {
        computer: crate::helper_setup::place_of(name).to_string(),
        path: look.path,
        sha256: look.sha256,
        id: seen.id,
        line: seen.line,
        item,
    })
}

/// The one value, from the computer. What goes wrong here is said without quoting the reply.
fn fetch(
    name: &str,
    ask: &Ask<'_>,
    path: &str,
    sha256: &str,
    id: &str,
) -> Result<Zeroizing<String>> {
    let params = json!({ "path": path, "sha256": sha256, "id": id });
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
    /// Built for HQ's own chat, not for a helper or outside agent. Never read from a call.
    in_chat: bool,
}

impl LockboxFromFileTool {
    pub fn new(db: Arc<Database>) -> Self {
        Self { db, in_chat: false }
    }

    /// The same tool in HQ's own chat with the owner.
    pub fn for_chat(db: Arc<Database>) -> Self {
        Self { db, in_chat: true }
    }

    async fn on(&self, host: Host, call: Call, actor: Option<&str>) -> Result<Value> {
        let name = host.name().to_string();
        if matches!(call, Call::Take(_) | Call::Clean(_)) {
            // Before the owner is asked. The call that brings the value is held to it again.
            let host = host.clone();
            let may_travel = blocking(move || host.takes_logins()).await?;
            may_travel.map_err(|e| failed(&name, &e))?;
        }
        let ask: Arc<Ask<'static>> =
            Arc::new(move |method, params| host.credential(method, &params));
        self.run(name, ask, call, actor).await
    }

    async fn run(
        &self,
        name: String,
        ask: Arc<Ask<'static>>,
        call: Call,
        actor: Option<&str>,
    ) -> Result<Value> {
        let who = if self.in_chat {
            Who::Hq
        } else {
            door::caller(&self.db, actor)?
        };
        match call {
            Call::Sweep { .. } if !self.in_chat => bail!(NOT_OUTSIDE),
            Call::Sweep { folders, .. } => {
                blocking(move || Ok(sweep::sweep(&name, &*ask, &folders)?.reply(&name))).await?
            }
            Call::Look { path, .. } => blocking(move || look(&name, &*ask, &path)).await?,
            Call::Take(take) => self.take(name, ask, take, who).await,
            Call::Clean(clean) => self.clean(name, ask, clean, who).await,
        }
    }

    /// Waits a little for the owner. `Some` is the reply when they have not answered yet.
    async fn answered(&self, mut ask: impl FnMut() -> Result<Answer>) -> Result<Option<Value>> {
        let deadline = tokio::time::Instant::now() + WAIT;
        loop {
            match ask()? {
                Answer::Yes => return Ok(None),
                Answer::No => {
                    bail!("The owner declined. Do not ask again; ask them what they want instead.")
                }
                Answer::Waiting if tokio::time::Instant::now() >= deadline => {
                    return Ok(Some(json!({
                        "status": "waiting",
                        "saved": [],
                        "message": "The owner has not answered yet. The card waits in HQ for them. Make this same call again later: it finds the same card, and runs once they approve.",
                    })));
                }
                Answer::Waiting => tokio::time::sleep(POLL).await,
            }
        }
    }

    async fn clean(
        &self,
        name: String,
        ask: Arc<Ask<'static>>,
        call: Clean,
        who: Who,
    ) -> Result<Value> {
        let lockbox = hq_lockbox::installed()?;
        if let Some(why) = lockbox.trouble() {
            bail!(why);
        }
        let reason = call.checked()?;
        let item = lockbox.meta(&call.item)?;
        let clean = {
            let (name, ask) = (name.clone(), ask.clone());
            blocking(move || cleaned(&name, &*ask, &call, item)).await??
        };
        let yes = || from_file::ask_to_clean(&self.db, &who, &clean, &reason);
        if let Some(waiting) = self.answered(yes).await? {
            return Ok(waiting);
        }
        let db = self.db.clone();
        blocking(move || {
            let (path, sha256, id) = (&clean.path, &clean.sha256, &clean.id);
            let remove = || {
                let params = json!({ "path": path, "sha256": sha256, "id": id, "item": clean.item.name });
                ask(CLEAN, params).map_err(|e| failed(&name, &e))
            };
            let fetch = || fetch(&name, &*ask, path, sha256, id);
            let done = from_file::clean(&db, &lockbox, &who, &clean, fetch, remove)?;
            let left = done["left"].as_u64().unwrap_or_default();
            let mut message = "The value is out of the file, and the item's name stands there. Ids from older looks are over: look again for the next one.".to_string();
            if left > 0 {
                message.push_str(&format!(
                    " The same characters still stand in {left} more places there that do not look like a login. Tell the owner to read the file."
                ));
            }
            anyhow::Ok(json!({ "status": "cleaned", "lines": done["lines"], "left": left, "message": message }))
        })
        .await?
    }

    async fn take(
        &self,
        name: String,
        ask: Arc<Ask<'static>>,
        take: Take,
        who: Who,
    ) -> Result<Value> {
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
        let yes = || from_file::ask(&self.db, &who, &mv, &reason);
        if let Some(waiting) = self.answered(yes).await? {
            return Ok(waiting);
        }
        let db = self.db.clone();
        blocking(move || {
            let value = || fetch(&name, &*ask, &mv.path, &mv.sha256, &mv.id);
            from_file::store(&db, &lockbox, &who, &mv, value)?;
            let saved: Vec<String> = mv.target.items().into_iter().map(|i| i.name).collect();
            anyhow::Ok(json!({
                "status": "saved",
                "saved": saved,
                "message": "It is in the Lockbox. HQ uses it for you by those names; you never get the value. The file still holds it: `clean` asks the owner whether HQ may take it out there.",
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
        if self.in_chat { IN_CHAT } else { OUTSIDE }
    }
    fn search_hint(&self) -> Option<&str> {
        self.in_chat.then_some("find passwords left in files")
    }
    fn parameters(&self) -> Value {
        let items = request::item_schema();
        let mut schema = json!({
            "type": "object",
            "required": ["action", "path"],
            "additionalProperties": false,
            "properties": {
                "action": { "type": "string", "enum": ["look", "take", "clean"] },
                "path": { "type": "string", "description": "One file: a full path on that computer, or ~/..." },
                "host": { "type": "string", "description": "The computer the file is on. Default: the only one connected." },
                "sha256": { "type": "string", "description": "take, clean: from the look." },
                "id": { "type": "string", "description": "take, clean: the finding's id from the look." },
                "items": items,
                "sites": { "type": "array", "items": { "type": "string" }, "description": "take: every site it is for, whole https origins such as https://app.example.com." },
                "send_as": { "type": "string", "description": "take: typed (default, a website login), basic, bearer or header:<name>." },
                "item": { "type": "string", "description": "clean: the name of the Lockbox item that holds the value now." },
                "reason": { "type": "string", "description": "take, clean: why, in one line the owner reads on the card." }
            }
        });
        if self.in_chat {
            schema["required"] = json!(["action"]);
            schema["properties"]["action"]["enum"] = json!(["sweep", "look", "take", "clean"]);
            schema["properties"]["folders"] = json!({ "type": "array", "items": { "type": "string" },
                "description": "sweep: folders the owner chose, ~/... or ~ for the whole home folder." });
        }
        schema
    }
    fn category(&self) -> &str {
        crate::lockbox::TOOL
    }
    fn is_read_only(&self) -> bool {
        false
    }
    /// What changes anything waits for a signed card of its own.
    fn is_destructive(&self) -> bool {
        false
    }
    /// In HQ's own chat this is for the owner alone: the answer is a map of where their passwords are,
    /// and the cards say that HQ asks.
    fn requires_live_user_turn(&self) -> bool {
        self.in_chat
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
