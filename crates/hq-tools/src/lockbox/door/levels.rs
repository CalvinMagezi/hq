//! How far the owner lets each caller go with each item, said ahead of time in Settings, Lockbox:
//! Off, Look, Save or Act. Nothing here gives a level: the owner's own screen does, and a signed yes on a card (`super::ask`).

use anyhow::Result;
use hq_db::mcp_connector::GrantScope;
use hq_db::{Database, actors};
use hq_lockbox::{Access, Grant, Kind, Lockbox, Meta, Who};
use serde::Serialize;
use serde_json::Value;

use super::{Door, by_level, caller, shown};

/// What a level is called in front of a model and the owner.
pub fn word(level: Access) -> &'static str {
    match level {
        Access::Off => "off",
        Access::Read => "look",
        Access::Change => "save",
        Access::Act => "act",
    }
}

/// Said to a caller that wants more than the owner's level gives.
pub(crate) fn too_far(who: &Who, item: &Meta, level: Access) -> String {
    let label = &item.label;
    match level {
        // By the name the caller used: the label can say more, such as whose account it is.
        Access::Off => format!(
            "The owner has shut {who} out of {}. Do not ask again. They can change it in Settings, \
             Lockbox.",
            item.name
        ),
        _ => format!(
            "Not done, and the owner was not asked: they let {who} {} in {label}, and this goes further. \
             If they want it, they set {label} to \"Act\" for you in Settings, Lockbox. Then each such call \
             asks them.",
            match level {
                Access::Read => "only look",
                _ => "look and save",
            }
        ),
    }
}

/// A sign-in to a tool with an MCP server, as against Google or a plain key.
pub fn is_tool(item: &Meta) -> bool {
    item.kind == Kind::SignIn && !crate::google::sign_in::is_google(item)
}

/// Why a call that would put a card in front of the owner is refused instead: it goes further with the
/// item than the level they set. `None` for a caller they set nothing for.
pub fn refusal(db: &Database, actor: &str, item: &str, needs: Access) -> Option<String> {
    let lockbox = hq_lockbox::installed().ok()?;
    let item = lockbox.meta(item).ok()?;
    let who = caller(db, Some(actor)).ok()?;
    let level = lockbox.standing(&who, &item.name).ok()??.access;
    (level == Access::Off || level < needs).then(|| too_far(&who, &item, level))
}

/// The item a `google` or `lockbox_call` call uses, and how far it goes with it.
pub fn wants(tool: &str, args: &Value) -> Option<(String, Access)> {
    let lockbox = hq_lockbox::installed().ok()?;
    let (item, needs) = match tool {
        crate::google::TOOL => crate::google::wants(&lockbox, args)?,
        crate::lockbox::CALL_TOOL => crate::lockbox::wants(&lockbox, args)?,
        _ => return None,
    };
    Some((item.name, needs))
}

pub fn is_look(needs: Access) -> bool {
    needs == Access::Read
}

/// Where a caller stands with an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    /// The owner let it use the item, on a card or in Settings.
    Given,
    Off,
    /// They said nothing.
    Unsaid,
}

/// An item as far as its tools go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    pub name: String,
    pub google: bool,
    /// A plain key, for `lockbox_call`.
    pub key: bool,
}

/// Every item a caller could use and where it stands with it. Nothing for a caller HQ cannot name, or while
/// the Lockbox is shut.
pub fn of_caller(db: &Database, actor: &str) -> Vec<(Named, Level)> {
    let found = || {
        let lockbox = hq_lockbox::installed().ok().filter(|b| !b.is_frozen())?;
        let who = caller(db, Some(actor)).ok()?;
        let (grants, now) = (lockbox.grants().ok()?, lockbox.now());
        let items = lockbox.list().into_iter();
        Some(
            items
                .filter(|m| m.on && m.kind != Kind::WebsiteLogin)
                .map(|m| {
                    let level = match hq_lockbox::standing(&grants, &who, &m.name, now) {
                        None => Level::Unsaid,
                        Some(g) if g.access == Access::Off => Level::Off,
                        Some(_) => Level::Given,
                    };
                    let named = Named {
                        google: crate::google::sign_in::is_google(&m),
                        key: m.kind == Kind::ApiKey,
                        name: m.name,
                    };
                    (named, level)
                })
                .collect(),
        )
    };
    found().unwrap_or_default()
}

/// Which items a caller hears of.
pub(crate) enum Theirs {
    /// HQ's own chat.
    All,
    Levels {
        who: Who,
        grants: Vec<Grant>,
        /// Only what the owner gave a level for; an item they said nothing about is not named.
        only_given: bool,
        now: i64,
    },
}

impl Theirs {
    pub(crate) fn of(door: &Door, lockbox: &Lockbox, args: &Value) -> Result<Self> {
        let Door::Mcp(db) = door else {
            return Ok(Self::All);
        };
        let actor = args.get(actors::ACTOR_ARG).and_then(Value::as_str);
        Self::of_actor(db, lockbox, actor, by_level(args))
    }

    pub(crate) fn of_actor(
        db: &Database,
        lockbox: &Lockbox,
        actor: Option<&str>,
        only_given: bool,
    ) -> Result<Self> {
        // One HQ cannot name can use nothing, and hears the names as before.
        let Ok(who) = caller(db, actor) else {
            return Ok(Self::All);
        };
        Ok(Self::Levels {
            grants: lockbox.grants()?,
            who,
            only_given,
            now: lockbox.now(),
        })
    }

    /// What the caller may do with an item, in a word (none for HQ's own chat); `None` when it is not
    /// told of the item.
    pub(crate) fn may(&self, item: &str) -> Option<&'static str> {
        let Self::Levels {
            who,
            grants,
            only_given,
            now,
        } = self
        else {
            return Some("");
        };
        match hq_lockbox::standing(grants, who, item, *now).map(|g| g.access) {
            Some(Access::Off) => None,
            Some(level) => Some(word(level)),
            None if *only_given => None,
            None => Some("asks the owner first"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CallerKind {
    /// Claude, ChatGPT, Gemini: an app the owner connected to HQ.
    Connection,
    /// An agent with a key of its own.
    Key,
    Helpers,
}

/// Somebody the owner can set a level for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Caller {
    pub who: Who,
    pub name: String,
    pub kind: CallerKind,
    /// The furthest level it can have. Only a connection can put a card for one call in front of the
    /// owner, so only a connection can act.
    pub max: Access,
    /// Where the owner said nothing, its first use asks them. Otherwise it does not know the item.
    pub asks: bool,
}

/// Everybody the owner can set a level for: the apps connected to HQ now, the agents with a key, and all
/// coding helpers together.
pub fn callers(db: &Database) -> Result<Vec<Caller>> {
    let (grants, keys) = db.with_conn(|c| {
        Ok((
            hq_db::mcp_connector::list_grants(c, false, 0)?,
            hq_db::principals::list(c)?,
        ))
    })?;
    let connections = grants.iter().filter_map(|g| {
        let scope = GrantScope::parse(&g.grant_scope)?;
        // One that may only work on tasks sits on a machine that is not the owner's.
        let (max, asks) = match scope {
            GrantScope::Tasks => return None,
            GrantScope::ReadOnly => (Access::Read, false),
            GrantScope::Notes => (Access::Act, false),
            GrantScope::Agent | GrantScope::Full => (Access::Act, true),
        };
        Some(Caller {
            who: caller(db, Some(&actors::grant(&g.id))).ok()?,
            name: shown(&g.label),
            kind: CallerKind::Connection,
            max,
            asks,
        })
    });
    let keys = keys.iter().filter(|p| p.revoked_at.is_none());
    let keys = keys.filter_map(|p| {
        let (max, asks) = match p.profile.as_str() {
            "agent" => (Access::Change, true),
            "notes" => (Access::Change, false),
            _ => (Access::Read, false),
        };
        Some(Caller {
            who: caller(db, Some(&actors::agent_key(&p.id))).ok()?,
            name: shown(&p.label),
            kind: CallerKind::Key,
            max,
            asks,
        })
    });
    Ok(connections
        .chain(keys)
        .chain([Caller {
            who: Who::Helpers,
            name: "Coding helpers".into(),
            kind: CallerKind::Helpers,
            max: Access::Change,
            asks: true,
        }])
        .collect())
}

/// A permission for one kind of helper on one computer, given on a card.
pub fn is_one_kind_of_helper(who: &Who) -> bool {
    // A computer's own name may end in a bracket, so only the marks HQ adds to other callers count.
    matches!(who, Who::Agent(n) if n.contains(" helpers on ")
        && !n.ends_with(" (its own key)")
        && !(n.ends_with(')') && n.contains(" (connection ")))
}

#[cfg(test)]
#[path = "levels_tests.rs"]
mod tests;
