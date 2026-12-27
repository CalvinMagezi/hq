//! Who is at the Lockbox, and what they need before it opens for them.
//!
//! HQ in the owner's own chat needs nothing: the owner put the item in for it. Everybody who comes in
//! over MCP (a coding helper, an outside agent with its own key, a claude.ai connection, a program on
//! another of the owner's devices) is named from what the gateway proved, never from what the call
//! says, and needs the owner's permission for each item. The first use files one card; the owner's
//! signed yes becomes a permission that lasts until they take it back in Settings. The owner can also say
//! ahead of time how far each caller goes with each item (`levels`); what they said there wins.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use hq_core::types::{ValueItem, ValueKind};
use hq_db::actors::{self, Kind};
use hq_db::approval_requests::{self, PlainLine};
use hq_db::{Database, value_items};
use hq_lockbox::{Access, Lockbox, LockboxError, Meta, Opened, Who};
use serde_json::Value;
use value_items::RequestState;

pub const SOURCE: &str = "lockbox";
const KEY_PREFIX: &str = "lockbox:";
const KEY_SEP: char = '\u{1f}';
/// Cards one caller may have waiting at once.
pub(crate) const MAX_WAITING_PER_CALLER: i64 = 3;
/// How long a card, and a decline, lasts.
const REQUEST_TTL_HOURS: i64 = 24;
/// How long a tool call waits for the owner. An MCP client gives up near a minute.
const WAIT: Duration = if cfg!(test) {
    Duration::from_millis(50)
} else {
    Duration::from_secs(30)
};
const POLL: Duration = Duration::from_millis(500);
/// Characters of a name put on a card.
const MAX_NAME_CHARS: usize = 40;
const KEY_MARK_CHARS: usize = 12;

/// What a caller with no card of its own hears about a change.
pub const NOT_FROM_HERE: &str = "Not done: from here only looking runs. Sending, sharing, \
    deleting and other changes to the owner's accounts are done by HQ in the owner's chat, which asks \
    them first. Say in your report what should be done.";

/// Why something was not done, as the Lockbox's record says it.
pub(crate) mod why {
    pub const SHUT_OUT: &str = "you shut it out";
    pub const PAST_LEVEL: &str = "more than you allow";
    pub const SAID_NO: &str = "you said no";
    pub const ONLY_WITH_A_YES: &str = "needs your yes for each";
}

/// What a record line ends with when the owner said yes to exactly that call.
pub const WITH_YES: &str = ", with your yes";

/// Writes in the Lockbox's record that `actor` did not get to do `what` with `item`. Never stops the
/// refusal it describes: a record that cannot be written is logged.
pub(crate) fn note_refused(
    db: &Database,
    lockbox: &Lockbox,
    actor: Option<&str>,
    item: &str,
    what: &str,
    why: &str,
) {
    let done = caller(db, actor)
        .and_then(|who| Ok(lockbox.refused(item, &who, &format!("{what} ({why})"))?));
    if let Err(e) = done {
        tracing::debug!(error = %e, "lockbox: a refusal was not written down");
    }
}

/// Set by the gateway on a call whose tool this caller has only through a level the owner gave it: an item
/// without one is then no business of its own, and nobody is asked.
pub const BY_LEVEL_ARG: &str = "_hq_by_level";

pub(crate) fn by_level(args: &Value) -> bool {
    args.get(BY_LEVEL_ARG) == Some(&Value::Bool(true))
}

/// The way a call came in.
#[derive(Clone)]
pub enum Door {
    /// HQ's own chat.
    Chat,
    /// The MCP server.
    Mcp(Arc<Database>),
}

impl Door {
    pub fn is_outside(&self) -> bool {
        matches!(self, Self::Mcp(_))
    }

    /// Writes down a call turned away before [`Self::open`]: it acts, and nobody said yes to it.
    pub fn refused_without_yes(&self, lockbox: &Lockbox, args: &Value, item: &str, what: &str) {
        if let Self::Mcp(db) = self {
            let actor = args.get(actors::ACTOR_ARG).and_then(Value::as_str);
            note_refused(db, lockbox, actor, item, what, why::ONLY_WITH_A_YES);
        }
    }

    /// Opens `item` for whoever made the call. `approved`: the owner said yes to exactly this call.
    pub async fn open(
        &self,
        lockbox: &Lockbox,
        args: &Value,
        item: &Meta,
        access: Access,
        what: &str,
        approved: bool,
    ) -> Result<Opened> {
        let Self::Mcp(db) = self else {
            return Ok(lockbox.open(&item.name, &Who::Hq, access, what)?);
        };
        let actor = args.get(actors::ACTOR_ARG).and_then(Value::as_str);
        let who = caller(db, actor)?;
        let refused = |why| note_refused(db, lockbox, actor, &item.name, what, why);
        let level = lockbox.standing(&who, &item.name)?.map(|g| g.access);
        if level.is_none() && by_level(args) {
            return Err(LockboxError::NotFound(item.name.clone()).into());
        }
        if approved {
            if let Some(level) = level.filter(|l| *l < access || *l == Access::Off) {
                refused(match level {
                    Access::Off => why::SHUT_OUT,
                    _ => why::PAST_LEVEL,
                });
                bail!(levels::too_far(&who, item, level));
            }
            let what = format!("{what}{WITH_YES}");
            return Ok(lockbox.open_approved(&item.name, &who, &what)?);
        }
        // A level to act is leave to ask each time, never leave to do it.
        if access == Access::Act {
            refused(why::ONLY_WITH_A_YES);
            bail!(NOT_FROM_HERE);
        }
        let deadline = tokio::time::Instant::now() + WAIT;
        loop {
            match ask(db, lockbox, &who, item, access)? {
                Answer::Yes => return Ok(lockbox.open(&item.name, &who, access, what)?),
                Answer::No if level == Some(Access::Off) => {
                    refused(why::SHUT_OUT);
                    bail!(levels::too_far(&who, item, Access::Off))
                }
                Answer::No => {
                    refused(why::SAID_NO);
                    bail!(
                        "The owner declined this for {}. Do not ask again; ask them what they want instead.",
                        item.label
                    )
                }
                Answer::Waiting if tokio::time::Instant::now() >= deadline => bail!(
                    "Not done yet: HQ asked the owner whether {who} may use {}. Tell them it waits in \
                     HQ, then make the same call again: it runs once they approve.",
                    item.label
                ),
                Answer::Waiting => tokio::time::sleep(POLL).await,
            }
        }
    }
}

/// The name the owner knows a caller by, one per kind of caller, so an agent key called like a device
/// is never taken for it. All helpers of one kind on one computer share a name: a new helper is not a
/// new question.
pub fn caller(db: &Database, actor: Option<&str>) -> Result<Who> {
    let actor = actor.context("HQ could not tell who is asking, so nothing was opened")?;
    let id = actor.split_once([':', '@']).map_or(actor, |(_, id)| id);
    Ok(match actors::kind_of(actor) {
        Some(Kind::Helper) => {
            let row = db
                .with_conn(|c| hq_db::harness_sessions_registry::get(c, id))?
                .context("that helper is not running")?;
            Who::Helper(format!(
                "{} helpers on {}",
                told_apart(&row.harness),
                told_apart(&row.host)
            ))
        }
        Some(Kind::AgentKey) => Who::Agent(format!("{} (its own key)", told_apart(id))),
        Some(Kind::Grant) => {
            let label = db
                .with_conn(|c| hq_db::mcp_connector::list_grants(c, false, 0))?
                .into_iter()
                .find(|g| g.id == id)
                .context("that connection has ended")?
                .label;
            let mark = id.strip_prefix("grant-").unwrap_or(id);
            Who::Agent(format!(
                "{} (connection {})",
                shown(&label),
                told_apart(mark)
            ))
        }
        Some(Kind::OwnerDevice) => {
            let label = hq_db::bridge::list(db, false)?
                .into_iter()
                .find(|p| p.id.starts_with(id))
                .context("that device is not paired")?
                .label;
            Who::Device(format!("{} (device {})", shown(&label), told_apart(id)))
        }
        Some(Kind::Env) if actor == actors::env("full") => {
            Who::Agent("a program with HQ's main key".into())
        }
        _ => bail!("this key may not use the Lockbox"),
    })
}

pub(crate) fn shown(name: &str) -> String {
    name.chars()
        .filter(|c| !c.is_control() && !hq_db::tasks::has_hidden_chars(&c.to_string()))
        .take(MAX_NAME_CHARS)
        .collect()
}

/// A name or id, with a mark of the whole of it when the card cannot show it whole: two long names that
/// begin alike are not one caller.
fn told_apart(id: &str) -> String {
    let name = shown(id);
    if name == id {
        return name;
    }
    let digest = hex::encode(<sha2::Sha256 as sha2::Digest>::digest(id));
    format!("{name}~{}", &digest[..KEY_MARK_CHARS])
}

/// Where a permission stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Yes,
    No,
    /// A card waits for the owner.
    Waiting,
}

/// Whether `who` may use `item`, filing a card the first time. A yes the owner has signed becomes the
/// permission here and nowhere else.
pub fn ask(
    db: &Database,
    lockbox: &Lockbox,
    who: &Who,
    item: &Meta,
    access: Access,
) -> Result<Answer> {
    if lockbox.may(who, &item.name, access)? {
        return Ok(Answer::Yes);
    }
    let set = lockbox.standing(who, &item.name)?;
    if set.as_ref().is_some_and(|g| g.access == Access::Off) {
        return Ok(Answer::No);
    }
    let word = match access {
        Access::Read => "read",
        Access::Change => "change",
        // Sending and deleting are asked call by call, never for good.
        Access::Off | Access::Act => bail!(NOT_FROM_HERE),
    };
    // The item's own time is part of the key: a yes for one key is not a yes for its successor. So is
    // the time of what the owner said before: a yes from then does not undo what they said since.
    let since = set.map_or(String::new(), |g| format!("{KEY_SEP}{}", g.at));
    let key = format!(
        "{}{}{KEY_SEP}{word}{KEY_SEP}{}{since}",
        prefix(who),
        item.name,
        item.created_at
    );
    match standing(db, &key)? {
        Some(Answer::Yes) => {
            // Written before the yes is used up, so a failed write loses nothing.
            lockbox.allow(who.clone(), &item.name, access, None)?;
            value_items::consume_approval(db, &key)?;
            Ok(Answer::Yes)
        }
        Some(answer) => Ok(answer),
        None => {
            let title = match access {
                Access::Read => format!("Let {who} use {}?", item.label),
                _ => format!("Let {who} save in {}?", item.label),
            };
            file(
                db,
                who,
                key,
                title,
                words(who, item, access),
                line(who, item, access),
            )
        }
    }
}

pub(crate) fn prefix(who: &Who) -> String {
    format!("{KEY_PREFIX}{who}{KEY_SEP}")
}

/// What the owner said to the newest card with this key: a yes they signed that is neither used nor
/// too old, a no, or nothing so far. `None` when no such card is open.
fn standing(db: &Database, key: &str) -> Result<Option<Answer>> {
    let latest = value_items::latest_engagement_by_dedup(db, key)?;
    let now = chrono::Utc::now();
    let unspent = latest.as_ref().is_some_and(|l| {
        l.engagement.as_deref() == Some("approved") && l.expires_at.is_none_or(|at| at > now)
    });
    if unspent && value_items::is_signed_approval(db, key)? {
        return Ok(Some(Answer::Yes));
    }
    Ok(match RequestState::from_latest(latest, now) {
        RequestState::Declined => Some(Answer::No),
        RequestState::Wait => Some(Answer::Waiting),
        RequestState::Ask => None,
    })
}

/// Uses up a signed yes that is good for one time, or says that it is over.
fn spend(db: &Database, key: &str) -> Result<()> {
    if !value_items::consume_approval(db, key)? {
        bail!("the owner's yes to this is over: ask again");
    }
    Ok(())
}

/// Puts one card in front of the owner, with the one line of it a phone's notice shows.
fn file(
    db: &Database,
    who: &Who,
    key: String,
    title: String,
    body: String,
    line: PlainLine,
) -> Result<Answer> {
    if value_items::count_waiting_with_prefix(db, &prefix(who))? >= MAX_WAITING_PER_CALLER {
        bail!("{MAX_WAITING_PER_CALLER} requests from {who} already wait for the owner");
    }
    let mut card = ValueItem::new(SOURCE, ValueKind::ActionNeeded, title, body).with_dedup_key(key);
    card.expires_at = Some(chrono::Utc::now() + chrono::Duration::hours(REQUEST_TTL_HOURS));
    approval_requests::file_with_line(db, &card, &line)?;
    Ok(Answer::Waiting)
}

fn words(who: &Who, item: &Meta, access: Access) -> String {
    let may = match access {
        Access::Off | Access::Read => {
            "It could read whatever this sign-in or key can read. It could not send, share, change or \
             delete anything."
        }
        Access::Change | Access::Act if levels::is_tool(item) => {
            "It could read whatever this sign-in can read, and add or edit things there. Where a place is \
             shared, others see that. Sending, sharing and deleting stay out of its reach, or ask you \
             each time."
        }
        Access::Change | Access::Act => {
            "It could read whatever this sign-in or key can read, and save things only you can see. \
             Sending, sharing and deleting stay out of its reach, or ask you each time."
        }
    };
    format!(
        "{who} asks to use \"{}\", for {}. {may} It never gets the key itself. This lasts until you \
         take it back in Settings, Lockbox. If you did not ask for this, dismiss it.",
        item.label,
        item.origins.join(", ")
    )
}

/// The card for [`words`] in one line. It lasts, so a yes is given with the card open.
fn line(who: &Who, item: &Meta, access: Access) -> PlainLine {
    let may = match access {
        Access::Off | Access::Read => "to read only",
        Access::Change | Access::Act if levels::is_tool(item) => {
            "to read, and to add or edit things there, which others see where a place is shared"
        }
        Access::Change | Access::Act => "to read and save private things",
    };
    PlainLine {
        text: opening(&format!(
            "{who} asks to use \"{}\" on {}, {may}. It never gets the key. This lasts until you \
             take it back.",
            item.label,
            hosts(&item.origins)
        )),
        may_allow: false,
    }
}

/// A line starts with a capital, whoever it names.
fn opening(line: &str) -> String {
    let mut chars = line.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// Sites as a line names them. https is what HQ sends over, so only another scheme is worth saying.
fn hosts(sites: &[String]) -> String {
    let said: Vec<&str> = sites
        .iter()
        .map(|s| s.strip_prefix("https://").unwrap_or(s))
        .collect();
    said.join(", ")
}

/// A path inside a home folder, written the short way.
fn from_home(path: &str) -> String {
    let inside = path
        .strip_prefix("/Users/")
        .or_else(|| path.strip_prefix("/home/"))
        .and_then(|rest| rest.split_once('/'));
    inside.map_or_else(|| path.to_string(), |(_, rest)| format!("~/{rest}"))
}

pub(crate) mod chrome;
pub(crate) mod from_file;
pub mod levels;
pub(crate) mod test_run;

#[cfg(test)]
mod tests;
