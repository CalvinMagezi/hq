//! The owner's yes to moving one login or key from a file on a computer into the Lockbox
//! (`credential_move`).
//!
//! One card names who asks, the file and line, every item and account, and the site. The signed yes is
//! for exactly that: the file as it was, that value in it and those items. HQ reads the value only
//! after the yes, and one yes puts it away once. The value is in no card and no reply.

use hq_lockbox::SendAs;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use super::*;
use crate::secret_intake::LockboxTarget;

/// Where the caller got an account name from, as far as HQ could see for itself.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Known {
    /// The file lists it with this value.
    WithValue,
    /// The file names it somewhere else.
    InFile,
    /// The file does not name it.
    No,
}

/// One value on its way: all the owner sees on the card, and all the yes covers.
pub(crate) struct Move {
    pub computer: String,
    /// The file's real place, its SHA-256 and the value's id, from HQ's own look at it.
    pub path: String,
    pub sha256: String,
    pub id: String,
    pub line: u64,
    /// The value may hold a note or an escape too.
    pub doubtful: bool,
    pub target: LockboxTarget,
    /// For each of the target's items, in order.
    pub known: Vec<Known>,
}

impl Move {
    /// A digest of all of it, so no name can be written to look like another request.
    fn key(&self, who: &Who) -> Result<String> {
        let all = serde_json::to_vec(&(
            (&self.computer, &self.path, &self.sha256, &self.id),
            &self.target,
        ))?;
        let digest = hex::encode(Sha256::digest(all));
        Ok(format!("{}file{KEY_SEP}{digest}", prefix(who)))
    }

    fn thing(&self) -> &'static str {
        if self.target.send_as == SendAs::Nowhere {
            "login"
        } else {
            "key"
        }
    }

    fn title(&self, who: &Who) -> String {
        let site = self.target.sites.first().map_or("a site", String::as_str);
        let site = site.strip_prefix("https://").unwrap_or(site);
        let more = match self.target.sites.len() {
            0 | 1 => String::new(),
            n => format!(" and {} more", n - 1),
        };
        let things = match self.target.items().len() {
            1 => format!("a {}", self.thing()),
            n => format!("{n} {}s", self.thing()),
        };
        format!("Let {who} move {things} for {site}{more} from a file into the Lockbox?")
    }

    fn items(&self) -> String {
        let items = self.target.items();
        let said: Vec<String> = items
            .iter()
            .zip(&self.known)
            .map(|(item, known)| {
                let Some(account) = &item.account else {
                    return format!("{} (\"{}\")", item.name, item.label);
                };
                let from = match known {
                    Known::WithValue => "listed with it in the file",
                    Known::InFile => "named elsewhere in the file, so check that it belongs",
                    Known::No => "not found listed in the file, named by whoever asks, so check that it belongs",
                };
                format!(
                    "{} (\"{}\", account {account}, {from})",
                    item.name, item.label
                )
            })
            .collect();
        said.join("; ")
    }

    fn words(&self, who: &Who, reason: &str) -> String {
        let use_of = if self.target.send_as == SendAs::Nowhere {
            "HQ would only type it into a sign-in form on"
        } else {
            "HQ would only send it, over https, to"
        };
        let doubtful = if self.doubtful {
            " The value there may not be the password exactly: it holds a space, a quote or an \
             escape, or ends early, so part of it may be a note."
        } else {
            ""
        };
        format!(
            "{who} asks HQ to take the value on line {} of {} on {} and keep it in the Lockbox as: {}. \
             {use_of} {}.{doubtful} It never sees the value. The file stays as it is, with the value \
             still in it. Its reason: \"{reason}\". If you did not ask for this, dismiss it.",
            self.line,
            self.path,
            self.computer,
            self.items(),
            self.target.sites.join(", ")
        )
    }
}

/// Whether the owner said yes to `mv`, filing a card when nobody has asked yet.
pub(crate) fn ask(db: &Database, who: &Who, mv: &Move, reason: &str) -> Result<Answer> {
    let key = mv.key(who)?;
    match standing(db, &key)? {
        Some(answer) => Ok(answer),
        None => file(db, who, key, mv.title(who), mv.words(who, reason)),
    }
}

/// Reads the value and puts it away. The yes is read again here, right before `fetch` runs, and is
/// used up before anything is kept.
pub(crate) fn store(
    db: &Database,
    lockbox: &Lockbox,
    who: &Who,
    mv: &Move,
    fetch: impl FnOnce() -> Result<Zeroizing<String>>,
) -> Result<()> {
    let key = mv.key(who)?;
    if standing(db, &key)? != Some(Answer::Yes) {
        bail!("the owner's yes to this is over: ask again");
    }
    let value = fetch()?;
    // Used up before anything is kept: of two calls at once one goes on, and a stop in between counts.
    spend(db, &key)?;
    // Stop everything may have shut the Lockbox while the file was read.
    if let Some(why) = lockbox.trouble() {
        bail!(why);
    }
    let field = match mv.target.send_as {
        SendAs::Bearer | SendAs::Header(_) => hq_lockbox::field::KEY,
        SendAs::Basic | SendAs::Nowhere => hq_lockbox::field::PASSWORD,
    };
    mv.target.store(lockbox, &[(field, value.as_str())])?;
    Ok(())
}
