//! `lockbox_request`: a helper or an outside agent asks the owner to put a login or a key in the
//! Lockbox. HQ's own chat has `secret_request` for this; this is the door for everybody else.
//!
//! The call holds no value and has no field for one: unknown fields are refused. It files the same
//! masked card (`secret_intake`), and the owner types the value into HQ's own owner-only route. The
//! reply says only whether the card waits, was filled, declined or ran out, and what was saved
//! by name. The same call again finds the same card.
//!
//! Who asks comes from what the gateway proved (`door::caller`), never from the call. The card names
//! them and the site, since a hostile site is the main way to abuse this.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use async_trait::async_trait;
use hq_core::types::{ValidationResult, ValueItem, ValueKind};
use hq_db::{Database, actors, value_items};
use hq_lockbox::{Lockbox, LockboxError, SendAs, Who};
use serde::Deserialize;
use serde_json::{Value, json};

use super::door;
use crate::secret_intake::{
    DEFAULT_TTL_SECS, Keyed, LockboxExtra, LockboxTarget, MAX_LOCKBOX_ITEMS, PendingSecretView,
    SECRET_REQUEST_SOURCE, SecretIntake, SecretRequestCreate, SecretResolution, SecretStatus,
    TARGET_LOCKBOX, dedup_key,
};
use hq_tool_api::registry::HqTool;

pub const REQUEST_TOOL: &str = "lockbox_request";

/// How long a call waits for the owner. An MCP client gives up near a minute.
const WAIT: Duration = if cfg!(test) {
    Duration::from_millis(100)
} else {
    Duration::from_secs(25)
};
/// Keys of a call that the runtime sets, never the caller.
const RUNTIME_PREFIX: &str = "_hq_";
const KEY_SEP: char = '\u{1f}';
const MAX_REASON_CHARS: usize = 300;
const MAX_ACCOUNT_CHARS: usize = 128;
/// Sites one request may name.
const MAX_SITES: usize = 5;
const WAY_TYPED: &str = "typed";

const NO_WEB: &str = "HQ cannot ask the owner from here: this server has no screen where they \
    could type it. Ask for the login or key from a session HQ started, or tell the owner to run \
    `hq lockbox add` on the machine HQ runs on.";
const BAD_CALL: &str = "The call takes `items` (1 to 5 of name, label and optionally account), \
    `sites` (https origins), `send_as` (default typed) and `reason`, and nothing else. It never \
    takes a value: the owner types that on a card.";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Call {
    items: Vec<ItemArg>,
    sites: Vec<String>,
    #[serde(default)]
    send_as: Option<String>,
    reason: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ItemArg {
    name: String,
    label: String,
    #[serde(default)]
    account: Option<String>,
}

/// A call that passed every check, with who asks.
struct Ask {
    who: Who,
    target: LockboxTarget,
    reason: String,
}

/// What a caller could write to end a quoted name early on a card, or to make a link or markup.
const NOT_ON_A_CARD: &[char] = &['"', '<', '>', '[', ']', '`', '*', '\u{201c}', '\u{201d}'];

pub(crate) fn plain(text: &str, what: &str, max: usize) -> Result<String> {
    let text = text.trim();
    if text.contains(NOT_ON_A_CARD) {
        bail!("{what} has no quotes, brackets, backticks or asterisks in it");
    }
    if text.is_empty() || text.chars().count() > max || hq_db::tasks::has_hidden_chars(text) {
        bail!("{what} is one visible line of up to {max} characters");
    }
    Ok(text.to_string())
}

/// A call's own arguments, without what the runtime sets. `None` when they are not an object.
pub(crate) fn without_runtime(args: &Value) -> Option<Value> {
    let mut map = args.as_object().cloned()?;
    map.retain(|k, _| !k.starts_with(RUNTIME_PREFIX));
    Some(Value::Object(map))
}

/// The call read as the one shape it may have.
fn read(args: &Value) -> Result<Call> {
    serde_json::from_value(without_runtime(args).context(BAD_CALL)?)
        .map_err(|_| anyhow::anyhow!(BAD_CALL))
}

fn sites_of(sites: &[String]) -> Result<Vec<String>> {
    if sites.is_empty() || sites.len() > MAX_SITES {
        bail!(
            "name the sites, 1 to {MAX_SITES}, each a whole https origin like https://app.example.com"
        );
    }
    let mut out: Vec<String> = Vec::new();
    for site in sites {
        if !site.trim().to_ascii_lowercase().starts_with("https://") {
            bail!("a site is a whole https origin like https://app.example.com");
        }
        let origin = hq_lockbox::parse_origin(site)?;
        if !origin.starts_with("https://") {
            bail!("a site is a whole https origin like https://app.example.com");
        }
        if !out.contains(&origin) {
            out.push(origin);
        }
    }
    Ok(out)
}

fn item_of(arg: &ItemArg, send_as: &SendAs) -> Result<LockboxExtra> {
    let account = match arg.account.as_deref() {
        None => None,
        Some(_) if matches!(send_as, SendAs::Bearer | SendAs::Header(_)) => {
            bail!("an account name goes with `typed` or `basic`, not a key")
        }
        Some(a) => Some(plain(a, "an account", MAX_ACCOUNT_CHARS)?),
    };
    Ok(LockboxExtra {
        name: plain(&arg.name, "a name", MAX_ACCOUNT_CHARS)?,
        label: plain(&arg.label, "a label", MAX_ACCOUNT_CHARS)?,
        account,
    })
}

impl Call {
    fn target(&self) -> Result<LockboxTarget> {
        target_of(&self.items, &self.sites, self.send_as.as_deref())
    }
}

/// The items, sites and reason of a call that asks for something to go into the Lockbox, checked.
pub(crate) fn checked(
    items: &[ItemArg],
    sites: &[String],
    send_as: Option<&str>,
    reason: &str,
) -> Result<(LockboxTarget, String)> {
    let target = target_of(items, sites, send_as)?.checked()?;
    Ok((target, plain(reason, "the reason", MAX_REASON_CHARS)?))
}

fn target_of(args: &[ItemArg], sites: &[String], send_as: Option<&str>) -> Result<LockboxTarget> {
    if args.is_empty() || args.len() > MAX_LOCKBOX_ITEMS {
        bail!("name 1 to {MAX_LOCKBOX_ITEMS} items");
    }
    let way = send_as.map(str::trim).filter(|s| !s.is_empty());
    let send_as = SendAs::parse(way.unwrap_or(WAY_TYPED))?;
    let mut items = Vec::new();
    for arg in args {
        items.push(item_of(arg, &send_as)?);
    }
    if items.len() > 1 {
        // One password goes into each, so it must be a login, and the account is known.
        if send_as != SendAs::Nowhere || items.iter().any(|i| i.account.is_none()) {
            bail!("several items share one password only as `typed`, with an account on each");
        }
    }
    let mut names: Vec<&str> = items.iter().map(|i| i.name.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    if names.len() != items.len() {
        bail!("each item has a name of its own");
    }
    let first = items.remove(0);
    Ok(LockboxTarget {
        name: first.name,
        label: first.label,
        sites: sites_of(sites)?,
        send_as,
        replaces: false,
        account: first.account,
        more: items,
    })
}

pub(crate) fn item_schema() -> Value {
    json!({
        "type": "array",
        "minItems": 1,
        "maxItems": MAX_LOCKBOX_ITEMS,
        "items": {
            "type": "object",
            "required": ["name", "label"],
            "additionalProperties": false,
            "properties": {
                "name": { "type": "string", "description": "Short name: lowercase letters, digits, _ and -." },
                "label": { "type": "string", "description": "What the owner calls it, such as 'Acme staging, alice'." },
                "account": { "type": "string", "description": "The account name, when known. Shown on the card and stored." }
            }
        }
    })
}

impl Ask {
    fn new(db: &Database, args: &Value) -> Result<Self> {
        let call = read(args)?;
        let actor = args.get(actors::ACTOR_ARG).and_then(Value::as_str);
        Ok(Self {
            who: door::caller(db, actor)?,
            target: call.target()?,
            reason: plain(&call.reason, "the reason", MAX_REASON_CHARS)?,
        })
    }

    /// The same request from the same caller makes the same key. The reason is not in it.
    fn key(&self) -> String {
        let mut items: Vec<String> = self
            .target
            .items()
            .iter()
            .map(|i| {
                format!(
                    "{}:{}:{}",
                    i.name,
                    i.label,
                    i.account.as_deref().unwrap_or("")
                )
            })
            .collect();
        items.sort_unstable();
        let mut sites = self.target.sites.clone();
        sites.sort_unstable();
        let parts = [
            format!("{}ask", door::prefix(&self.who)),
            format!("{:?}", self.target.send_as),
            sites.join(","),
            items.join(","),
        ];
        parts.join(&KEY_SEP.to_string())
    }

    fn keyed(&self) -> Keyed {
        Keyed {
            key: self.key(),
            caller: door::prefix(&self.who),
            max_open: door::MAX_WAITING_PER_CALLER as usize,
        }
    }

    fn typed(&self) -> bool {
        self.target.send_as == SendAs::Nowhere
    }

    fn sites(&self) -> String {
        self.target
            .sites
            .iter()
            .map(|s| s.strip_prefix("https://").unwrap_or(s))
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// Names who asks and the first site, as the owner reads it before anything else.
    fn title(&self) -> String {
        let n = self.target.items().len();
        let thing = match (self.typed(), n) {
            (true, 1) => "a login".to_string(),
            (true, n) => format!("{n} logins"),
            (false, _) => "a key".to_string(),
        };
        let site = self.target.sites[0]
            .strip_prefix("https://")
            .unwrap_or("a site");
        let more = match self.target.sites.len() {
            1 => String::new(),
            n => format!(" and {} more", n - 1),
        };
        format!(
            "{} asks you for {thing} for {site}{more}",
            door::shown(&self.who.to_string())
        )
    }

    /// The card's line of reasons: who, what it says, and that nothing is lost by dismissing it.
    fn card_reason(&self) -> String {
        format!(
            "{} asks for this. Its reason: \"{}\". It never sees what you type. If you did not ask \
             for this, dismiss it.",
            door::shown(&self.who.to_string()),
            self.reason
        )
    }

    /// The inbox item's body: every item and account, and where it may be typed or sent.
    fn body(&self) -> String {
        let items: Vec<String> = self
            .target
            .items()
            .iter()
            .map(|i| match &i.account {
                Some(a) => format!("{} (\"{}\", account {a})", i.name, i.label),
                None => format!("{} (\"{}\")", i.name, i.label),
            })
            .collect();
        let way = if self.typed() {
            "HQ would only type it into a sign-in form on"
        } else {
            "HQ would only send it, over https, to"
        };
        let same = if self.target.items().len() > 1 {
            " The one password you type is kept in each of them."
        } else {
            ""
        };
        format!(
            "{} asks you to put into the Lockbox: {}. {way} {}.{same} It never sees what you type. \
             Its reason: \"{}\". If you did not ask for this, dismiss it.",
            door::shown(&self.who.to_string()),
            items.join("; "),
            self.sites(),
            self.reason
        )
    }

    fn create(&self) -> SecretRequestCreate {
        SecretRequestCreate {
            host: "HQ".into(),
            target_kind: TARGET_LOCKBOX.into(),
            reason: self.card_reason(),
            ttl_secs: DEFAULT_TTL_SECS,
            lockbox: Some(self.target.clone()),
            ..Default::default()
        }
    }
}

/// An item of that name, or one that cannot be read, is never replaced for somebody outside.
pub(crate) fn refuse_existing(lockbox: &Lockbox, target: &LockboxTarget) -> Result<()> {
    for item in target.items() {
        match lockbox.meta(&item.name) {
            Err(LockboxError::NotFound(_)) => {}
            _ => bail!(
                "\"{}\" is in the Lockbox already, and a request from outside never replaces \
                 anything. Ask for a different name, or tell the owner.",
                item.name
            ),
        }
    }
    Ok(())
}

fn reply(status: &str, saved: &[String], message: &str) -> Value {
    json!({ "status": status, "saved": saved, "message": message })
}

fn names(target: &LockboxTarget) -> Vec<String> {
    target.items().into_iter().map(|i| i.name).collect()
}

fn answer(res: &SecretResolution, target: &LockboxTarget) -> Value {
    match res.status {
        SecretStatus::Delivered => reply(
            "saved",
            &names(target),
            "The owner put it in the Lockbox. HQ uses it for you by those names; you never get the value.",
        ),
        SecretStatus::Cancelled => reply(
            "declined",
            &[],
            "The owner declined. Do not ask again; ask them what they want instead.",
        ),
        SecretStatus::Expired => reply(
            "expired",
            &[],
            "The card ran out before the owner answered. Make the call again to file a new one.",
        ),
    }
}

async fn wait_for(
    mut rx: tokio::sync::watch::Receiver<Option<SecretResolution>>,
    target: &LockboxTarget,
) -> Value {
    let waited = tokio::time::timeout(WAIT, async {
        loop {
            if let Some(res) = rx.borrow().clone() {
                return Some(res);
            }
            if rx.changed().await.is_err() {
                return None;
            }
        }
    })
    .await;
    match waited {
        Ok(Some(res)) => answer(&res, target),
        _ => reply(
            "waiting",
            &[],
            "The owner has not answered yet. The card waits in HQ for them. Make this same call \
             again later: it finds the same card and files no second one.",
        ),
    }
}

/// The card in the owner's inbox, beside the masked card their app shows.
fn announce(
    db: &Database,
    intake: &SecretIntake,
    view: &PendingSecretView,
    ask: &Ask,
) -> Result<()> {
    let key = dedup_key(view.thread_id.as_deref(), &view.request_id);
    let mut item = ValueItem::new(
        SECRET_REQUEST_SOURCE,
        ValueKind::ActionNeeded,
        ask.title(),
        ask.body(),
    )
    .with_dedup_key(key)
    .owner_only(true);
    item.expires_at = Some(view.expires_at);
    if value_items::insert(db, &item).is_err() {
        // A card with no inbox item would be easy to miss: take it back rather than leave it.
        let _ = intake.store.cancel(&view.request_id);
        bail!("HQ could not file the card for the owner. Nothing was asked.");
    }
    if let Some(callback) = &intake.on_created {
        callback(view);
    }
    Ok(())
}

pub struct LockboxRequestTool {
    db: Arc<Database>,
    /// `None` where no web server runs in this process.
    intake: Option<SecretIntake>,
}

impl LockboxRequestTool {
    pub fn new(db: Arc<Database>, intake: Option<SecretIntake>) -> Self {
        Self { db, intake }
    }

    /// Whether this call was already answered with a saved item that is still there.
    fn saved_already(intake: &SecretIntake, lockbox: &Lockbox, ask: &Ask) -> Option<Value> {
        let res = intake.store.delivered(&ask.key())?;
        let there = names(&ask.target).iter().all(|n| lockbox.meta(n).is_ok());
        there.then(|| answer(&res, &ask.target))
    }
}

#[async_trait]
impl HqTool for LockboxRequestTool {
    fn name(&self) -> &str {
        REQUEST_TOOL
    }
    fn description(&self) -> &str {
        "Ask the owner to put a login or a key in the Lockbox, on a masked card in HQ. `items` (1 to 5 of { name, label, account? }), `sites` (whole https origins it is for), `send_as` (default `typed`, a website login), `reason`. Give `account` when you know it: the owner then types only the password. Several items share one password, only as `typed` with an account on each. You never send or receive a value. The reply says waiting, saved, declined or expired; when it waits, make the same call again later and it finds the same card. Never replaces an item that is there. Afterwards use the login with `test_browser` or the key with `lockbox_call`."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "required": ["items", "sites", "reason"],
            "additionalProperties": false,
            "properties": {
                "items": item_schema(),
                "sites": { "type": "array", "items": { "type": "string" }, "description": "Every site it is for, whole https origins such as https://app.example.com." },
                "send_as": { "type": "string", "description": "typed (default, a website login), basic, bearer or header:<name>." },
                "reason": { "type": "string", "description": "Why, in one line the owner reads on the card." }
            }
        })
    }
    fn category(&self) -> &str {
        super::TOOL
    }
    fn is_read_only(&self) -> bool {
        false
    }
    async fn validate(&self, args: &Value) -> ValidationResult {
        ValidationResult::unless(
            read(args)
                .and_then(|c| c.target())
                .err()
                .map(|e| e.to_string()),
        )
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let intake = self.intake.as_ref().context(NO_WEB)?;
        let ask = Ask::new(&self.db, &args)?;
        let lockbox = hq_lockbox::installed()?;
        if let Some(why) = lockbox.trouble() {
            bail!(why);
        }
        if let Some(done) = Self::saved_already(intake, &lockbox, &ask) {
            return Ok(done);
        }
        refuse_existing(&lockbox, &ask.target)?;
        let made = intake.store.create_keyed(ask.create(), &ask.keyed())?;
        if made.fresh {
            announce(&self.db, intake, &made.view, &ask)?;
        }
        Ok(wait_for(made.rx, &ask.target).await)
    }
}

#[cfg(test)]
mod tests;
