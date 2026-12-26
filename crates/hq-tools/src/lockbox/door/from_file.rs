//! The owner's yes to moving one login or key from a file on a computer into the Lockbox
//! (`credential_move`).
//!
//! One card names who asks, the file and line, every item and account, and the site. The signed yes is
//! for exactly that: the file as it was, that value in it and those items. HQ reads the value only
//! after the yes, and one yes puts it away once. The value is in no card and no reply.
//!
//! Taking it out of the file afterwards ([`Clean`]) is a card of its own, never part of the first.

use hq_lockbox::SendAs;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use super::*;
use crate::secret_intake::LockboxTarget;

/// How a card begins: HQ's own chat does it itself, anybody else has HQ do it.
fn asks(who: &Who) -> String {
    match who {
        Who::Hq => "HQ asks to".into(),
        _ => format!("{who} asks HQ to"),
    }
}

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
    /// The value may hold a note, marks or an escape too, or miss its end.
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

    /// All the card decides, in one line. The asker's reason is its own words and stays on the card.
    fn line(&self, who: &Who) -> PlainLine {
        let items = self.target.items();
        let things = match items.len() {
            1 => format!("a {}", self.thing()),
            n => format!("{n} {}s", self.thing()),
        };
        let kept: Vec<String> = items
            .iter()
            .zip(&self.known)
            .map(|(item, known)| {
                let Some(account) = &item.account else {
                    return format!("\"{}\"", item.label);
                };
                let check = match known {
                    Known::WithValue => "",
                    Known::InFile => " (check it: named elsewhere in the file)",
                    Known::No => " (check it: not listed in the file)",
                };
                format!("\"{}\" for {account}{check}", item.label)
            })
            .collect();
        let use_of = if self.target.send_as == SendAs::Nowhere {
            "type it into sign-in forms on"
        } else {
            "send it to"
        };
        let replaces = if self.target.replaces {
            " It replaces what is in the Lockbox under that name."
        } else {
            ""
        };
        let doubtful = if self.doubtful {
            " It may not be the password exactly."
        } else {
            ""
        };
        PlainLine {
            text: opening(&format!(
                "{} keep {things} from {} line {} on {} in the Lockbox: {}. HQ would only {use_of} \
                 {}.{replaces}{doubtful} The file is not changed.",
                asks(who),
                from_home(&self.path),
                self.line,
                self.computer,
                kept.join(", "),
                hosts(&self.target.sites)
            )),
            may_allow: true,
        }
    }

    fn words(&self, who: &Who, reason: &str) -> String {
        let use_of = if self.target.send_as == SendAs::Nowhere {
            "HQ would only type it into a sign-in form on"
        } else {
            "HQ would only send it, over https, to"
        };
        let doubtful = if self.doubtful {
            " The value there may not be the password exactly: it holds a space, a quote or an \
             escape, has marks such as * around it, or ends early, so part of it may be a note or \
             missing. HQ will not take it out of the file later."
        } else {
            ""
        };
        format!(
            "{} take the value on line {} of {} on {} and keep it in the Lockbox as: {}. \
             {use_of} {}. It never sees the value. The file stays as it is, with the value \
             still in it.{doubtful} The reason given: \"{reason}\". If you did not ask for this, dismiss it.",
            asks(who),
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
        None => file(
            db,
            who,
            key,
            mv.title(who),
            mv.words(who, reason),
            mv.line(who),
        ),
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

/// One value that goes out of a file, now that the Lockbox has it.
pub(crate) struct Clean {
    pub computer: String,
    /// The file's real place, its SHA-256 and the value's id, from HQ's own look at it.
    pub path: String,
    pub sha256: String,
    pub id: String,
    pub line: u64,
    /// The item that is said to hold it.
    pub item: Meta,
}

impl Clean {
    fn key(&self, who: &Who) -> Result<String> {
        let all = serde_json::to_vec(&(
            (&self.computer, &self.path, &self.sha256, &self.id),
            (&self.item.name, self.item.created_at, self.item.updated_at),
        ))?;
        let digest = hex::encode(Sha256::digest(all));
        Ok(format!("{}clean{KEY_SEP}{digest}", prefix(who)))
    }

    fn title(&self) -> String {
        let name = self.path.rsplit('/').next().unwrap_or(&self.path);
        format!(
            "Take \"{}\" out of {name}, now that the Lockbox has it?",
            self.item.label
        )
    }

    /// It cannot be undone, so a yes is given with the card open.
    fn line(&self, who: &Who) -> PlainLine {
        PlainLine {
            text: opening(&format!(
                "{} take \"{}\" out of {} line {} on {}, leaving its name there. This cannot be \
                 undone, and the Lockbox may then hold the only copy.",
                asks(who),
                self.item.label,
                from_home(&self.path),
                self.line,
                self.computer
            )),
            may_allow: false,
        }
    }

    fn words(&self, who: &Who, reason: &str) -> String {
        format!(
            "{} take the value on line {} out of {} on {}, and wherever else in that file \
             the same value stands as a login or key. The name of the item, {}, would stand there instead. \
             HQ first compares the value with \"{}\" in the Lockbox, and changes nothing if they differ. \
             This cannot be undone: HQ keeps no copy of the file, and the Lockbox is not in the vault \
             backup, so it may then hold the only copy. Keep one in a password manager first. Older copies, \
             such as backups, git or chats, keep the value. The reason given: \"{reason}\". If you did \
             not ask for this, dismiss it.",
            asks(who),
            self.line,
            self.path,
            self.computer,
            self.item.name,
            self.item.label
        )
    }
}

/// Whether the owner said yes to `clean`, filing a card when nobody has asked yet.
pub(crate) fn ask_to_clean(
    db: &Database,
    who: &Who,
    clean: &Clean,
    reason: &str,
) -> Result<Answer> {
    let key = clean.key(who)?;
    match standing(db, &key)? {
        Some(answer) => Ok(answer),
        None => file(
            db,
            who,
            key,
            clean.title(),
            clean.words(who, reason),
            clean.line(who),
        ),
    }
}

/// Reads the value once more, compares it with the item, and only then has `remove` take it out. The
/// yes is used up by the comparing, so an item cannot be used to guess what another file holds.
pub(crate) fn clean<T>(
    db: &Database,
    lockbox: &Lockbox,
    who: &Who,
    clean: &Clean,
    fetch: impl FnOnce() -> Result<Zeroizing<String>>,
    remove: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let key = clean.key(who)?;
    if standing(db, &key)? != Some(Answer::Yes) {
        bail!("the owner's yes to this is over: ask again");
    }
    let value = fetch()?;
    spend(db, &key)?;
    if !lockbox.holds(&clean.item.name, who, &value)? {
        bail!(
            "{} in the Lockbox does not hold this value, so the file stays as it is. Tell the owner.",
            clean.item.name
        );
    }
    remove()
}
