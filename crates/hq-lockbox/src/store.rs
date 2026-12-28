//! The Lockbox itself: a folder of sealed items, the permissions, the record and the freeze.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::error::{LockboxError, Result};
use crate::grants::{Access, Grant, Who, standing};
use crate::import::{Found, name_for};
use crate::item::{Kind, Meta, NewItem, Secret, SendAs, check_name, field};
use crate::keys::{Cached, KeySource, MasterKey, private_dir, write_private};
use crate::record::{self, Use};
use crate::seal::{SealedItem, open_file, seal_file};

const ITEMS_DIR: &str = "items";
const ITEM_EXT: &str = "json";
const GRANTS_FILE: &str = "permissions";
const USES_FILE: &str = "uses.jsonl";
/// Present while the Lockbox is shut. A plain file, so shutting it never needs the key.
const FROZEN_FILE: &str = "shut";
const LOCK_FILE: &str = "lock";
const RENEW_FILE: &str = "renew.lock";
/// How much of what one caller is refused is written down.
const REFUSAL_WINDOW_SECS: i64 = 10 * 60;
const REFUSALS_PER_WINDOW: usize = 20;
const REFUSAL_LOOK_BACK: usize = 200;
/// What a record line of a call that did not go through ends with.
pub const FAILED: &str = ": ended in an error";

static INSTALLED: OnceLock<Arc<Lockbox>> = OnceLock::new();

/// Sets the Lockbox this process uses. The first call wins.
pub fn install(lockbox: Lockbox) {
    let _ = INSTALLED.set(Arc::new(lockbox));
}

/// The Lockbox this process uses, if it was given one.
pub fn installed() -> Result<Arc<Lockbox>> {
    INSTALLED.get().cloned().ok_or(LockboxError::NotHere)
}

pub struct Lockbox {
    dir: PathBuf,
    key: Cached,
    clock: fn() -> i64,
}

/// An item opened for one use.
#[derive(Debug, Clone)]
pub struct Opened {
    pub meta: Meta,
    pub secret: Secret,
    /// Who it was opened for, so what became of the call can be written down under the same name.
    pub who: Who,
}

/// What [`Lockbox::import`] did, in numbers.
#[derive(Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct Imported {
    pub added: usize,
    pub changed: usize,
    pub same: usize,
    /// Values no item can hold.
    pub refused: usize,
}

fn system_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

impl Lockbox {
    pub fn new(dir: PathBuf, key: Arc<dyn KeySource>) -> Self {
        Self {
            dir,
            key: Cached::new(key),
            clock: system_now,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_clock(mut self, clock: fn() -> i64) -> Self {
        self.clock = clock;
        self
    }

    pub fn now(&self) -> i64 {
        (self.clock)()
    }

    fn item_path(&self, name: &str) -> Result<PathBuf> {
        check_name(name)?;
        Ok(self.dir.join(ITEMS_DIR).join(format!("{name}.{ITEM_EXT}")))
    }

    /// Held while something is read, changed and written back, across processes.
    pub(crate) fn lock(&self) -> Result<std::fs::File> {
        self.hold(LOCK_FILE)
    }

    /// Held while a sign-in is renewed at its service, across processes. Many services hand out a new
    /// long-lived token each time and end the whole sign-in when an old one comes back, so two
    /// programs must never renew at once. Waits for the other one: not for an async thread.
    pub fn hold_renewal(&self) -> Result<std::fs::File> {
        self.hold(RENEW_FILE)
    }

    fn hold(&self, name: &str) -> Result<std::fs::File> {
        private_dir(&self.dir)?;
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.dir.join(name))?;
        file.lock()?;
        Ok(file)
    }

    fn read_item(&self, name: &str) -> Result<SealedItem> {
        let path = self.item_path(name)?;
        let bytes = match std::fs::read(&path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(LockboxError::NotFound(name.into()));
            }
            Err(e) => return Err(e.into()),
        };
        let item: SealedItem =
            serde_json::from_slice(&bytes).map_err(|_| LockboxError::Broken(name.into()))?;
        // A file renamed over another item's would otherwise answer for it.
        match item.meta() {
            Some(m) if m.name == name => Ok(item),
            _ => Err(LockboxError::Broken(name.into())),
        }
    }

    fn write_item(&self, meta: &Meta, secret: &Secret, key: &MasterKey) -> Result<()> {
        let item = SealedItem::new(meta, secret, key);
        write_private(
            &self.item_path(&meta.name)?,
            &serde_json::to_vec_pretty(&item).expect("serialises"),
        )
    }

    /// Whether anything here was sealed with a key.
    fn holds_sealed(&self) -> bool {
        self.dir.join(GRANTS_FILE).exists() || !self.names().is_empty()
    }

    pub(crate) fn key(&self) -> Result<MasterKey> {
        self.key.load()?.ok_or_else(|| {
            LockboxError::NoKey(if self.holds_sealed() {
                "it is missing, so what is in the Lockbox cannot be opened on this machine".into()
            } else {
                "none has been made yet".into()
            })
        })
    }

    /// The key, made on first use. A key is never made while something sealed with another one is
    /// here: that would bury it.
    pub(crate) fn key_or_new(&self) -> Result<MasterKey> {
        match self.key.load()? {
            Some(k) => Ok(k),
            None if self.holds_sealed() => self.key(),
            None => self.key.create(),
        }
    }

    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(self.dir.join(ITEMS_DIR))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| {
                let path = e.path();
                (path.extension()? == ITEM_EXT)
                    .then(|| path.file_stem()?.to_str().map(String::from))?
            })
            .filter(|n| check_name(n).is_ok())
            .collect();
        names.sort();
        names
    }

    /// Everything in here by name, without opening anything.
    pub fn list(&self) -> Vec<Meta> {
        self.names()
            .iter()
            .filter_map(|n| self.read_item(n).ok()?.meta())
            .collect()
    }

    /// The readable part of one item.
    pub fn meta(&self, name: &str) -> Result<Meta> {
        self.read_item(name)?
            .meta()
            .ok_or_else(|| LockboxError::Broken(name.into()))
    }

    /// Puts an item in. `replace` swaps the value of one that is there and keeps its permissions;
    /// the sites it may go to are then the new ones, which the owner has just named. Nothing goes into
    /// a Lockbox that is shut.
    pub fn put(&self, new: &NewItem, secret: &Secret, replace: bool) -> Result<Meta> {
        let mut meta = new.check(self.now())?;
        if secret.is_empty() {
            return Err(LockboxError::Invalid("there is no value to keep".into()));
        }
        // An item that could never be sent is a mistake to catch now, not on first use. A sign-in
        // gets its first token when it is used.
        if meta.kind == Kind::ApiKey {
            secret.header(&meta)?;
        }
        let _lock = self.lock()?;
        match self.read_item(&meta.name) {
            Err(LockboxError::NotFound(_)) => {}
            _ if !replace => return Err(LockboxError::Exists(meta.name)),
            Ok(old) => {
                if let Some(old) = old.meta() {
                    meta.created_at = old.created_at;
                }
            }
            // A broken item may be replaced: that is how the owner repairs it.
            Err(LockboxError::Broken(_)) => {}
            Err(e) => return Err(e),
        }
        let key = self.key_or_new()?;
        // Last, so that a stop while this waited for the lock or the key counts.
        if self.is_frozen() {
            return Err(LockboxError::Frozen);
        }
        self.write_item(&meta, secret, &key)?;
        self.note(&Who::Owner, &meta.name, "put in", true)?;
        Ok(meta)
    }

    /// Puts away the website logins a password manager exported. A new one starts switched off. One that
    /// is here already gets the file's password and keeps its name and its switch.
    pub fn import(&self, found: &[Found]) -> Result<Imported> {
        let _lock = self.lock()?;
        let key = self.key_or_new()?;
        let mut taken: HashSet<String> = self.names().into_iter().collect();
        let mut here: HashMap<(String, String), (Meta, Secret)> = HashMap::new();
        for name in &taken {
            // A broken one is passed over: it stays as it is, and the file's comes in beside it.
            let Some((meta, secret)) = self.read_item(name).ok().and_then(|i| i.open(&key)) else {
                continue;
            };
            if meta.kind == Kind::WebsiteLogin
                && let Some(user) = secret.get(field::USERNAME).map(str::to_string)
            {
                for origin in &meta.origins {
                    here.insert(
                        (origin.clone(), user.clone()),
                        (meta.clone(), secret.clone()),
                    );
                }
            }
        }
        let mut done = Imported::default();
        for one in found {
            let old = here.get(&(one.origin.clone(), one.username.to_string()));
            if let Some((meta, secret)) = old {
                if secret.get(field::PASSWORD) == Some(one.password.as_str()) {
                    done.same += 1;
                    continue;
                }
                let (mut meta, mut secret) = (meta.clone(), secret.clone());
                if secret.set(field::PASSWORD, one.password.clone()).is_err() {
                    done.refused += 1;
                    continue;
                }
                meta.updated_at = self.now();
                self.write_item(&meta, &secret, &key)?;
                done.changed += 1;
                continue;
            }
            let name = name_for(&one.origin, |n| taken.contains(n));
            let new = NewItem {
                name: name.clone(),
                label: one.origin.trim_start_matches("https://").to_string(),
                kind: Kind::WebsiteLogin,
                origins: vec![one.origin.clone()],
                send_as: SendAs::Nowhere,
                on: false,
            };
            let secret = Secret::new()
                .with(field::USERNAME, one.username.clone())
                .and_then(|s| s.with(field::PASSWORD, one.password.clone()));
            // One odd row does not stop the rest.
            let (Ok(meta), Ok(secret)) = (new.check(self.now()), secret) else {
                done.refused += 1;
                continue;
            };
            self.write_item(&meta, &secret, &key)?;
            taken.insert(name);
            done.added += 1;
        }
        self.note(
            &Who::Owner,
            "website logins",
            &format!("{} brought in, {} changed", done.added, done.changed),
            true,
        )?;
        Ok(done)
    }

    /// The account name of each website login, for the owner's own screen: two logins for one site look
    /// alike without it. No tool may call this.
    pub fn accounts_for_owner(&self) -> Result<HashMap<String, String>> {
        let logins: Vec<Meta> = self
            .list()
            .into_iter()
            .filter(|m| m.kind == Kind::WebsiteLogin)
            .collect();
        if logins.is_empty() || self.is_frozen() {
            return Ok(HashMap::new());
        }
        let key = self.key()?;
        Ok(logins
            .into_iter()
            .filter_map(|m| {
                let (_, secret) = self.read_item(&m.name).ok()?.open(&key)?;
                Some((m.name, secret.get(field::USERNAME)?.to_string()))
            })
            .collect())
    }

    /// Writes new values into an item that is there, for a sign-in that renewed itself.
    pub fn renew(&self, name: &str, change: impl FnOnce(&mut Secret) -> Result<()>) -> Result<()> {
        let _lock = self.lock()?;
        let key = self.key()?;
        let (mut meta, mut secret) = self
            .read_item(name)?
            .open(&key)
            .ok_or_else(|| LockboxError::Broken(name.into()))?;
        change(&mut secret)?;
        meta.updated_at = self.now();
        self.write_item(&meta, &secret, &key)
    }

    /// The owner's switch for one item.
    pub fn set_on(&self, name: &str, on: bool) -> Result<Meta> {
        let _lock = self.lock()?;
        let key = self.key()?;
        let (mut meta, secret) = self
            .read_item(name)?
            .open(&key)
            .ok_or_else(|| LockboxError::Broken(name.into()))?;
        meta.on = on;
        meta.updated_at = self.now();
        self.write_item(&meta, &secret, &key)?;
        self.note(
            &Who::Owner,
            name,
            if on { "switched on" } else { "switched off" },
            true,
        )?;
        Ok(meta)
    }

    /// Takes an item out for good, with every permission to use it.
    pub fn remove(&self, name: &str) -> Result<()> {
        let _lock = self.lock()?;
        match std::fs::remove_file(self.item_path(name)?) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(LockboxError::NotFound(name.into()));
            }
            Err(e) => return Err(e.into()),
        }
        // The permissions need the key; an item can go without it, and a permission for nothing
        // gives nothing. A new item of that name starts clean once the key is back.
        if self.dir.join(GRANTS_FILE).exists() {
            let dropped = self
                .key()
                .and_then(|k| self.edit_grants(&k, |g| g.retain(|g| g.item != name)));
            if let Err(e) = dropped {
                tracing::warn!(error = %e, "lockbox: permissions of a removed item stay listed");
            }
        }
        self.note(&Who::Owner, name, "taken out", true)
    }

    /// The one way to a value. `what` goes in the record, such as `GET api.example.com`.
    pub fn open(&self, name: &str, who: &Who, access: Access, what: &str) -> Result<Opened> {
        self.recorded(name, who, what, self.try_open(name, who, Some(access)))
    }

    /// [`Self::open`] for one request the owner has just said yes to, exactly as it stands: `who` needs
    /// no permission of its own for it. Only code that has checked that yes may call this.
    pub fn open_approved(&self, name: &str, who: &Who, what: &str) -> Result<Opened> {
        self.recorded(name, who, what, self.try_open(name, who, None))
    }

    /// Whether an item opens and its key or password is exactly `value`, so that a copy elsewhere can
    /// go. Gives no value out, and the answer is about one the caller has already: only code that has
    /// checked the owner's yes may ask, or it could be used to guess.
    pub fn holds(&self, name: &str, who: &Who, value: &str) -> Result<bool> {
        let held = (|| {
            if self.is_frozen() {
                return Err(LockboxError::Frozen);
            }
            let (_, secret) = self
                .read_item(name)?
                .open(&self.key()?)
                .ok_or_else(|| LockboxError::Broken(name.into()))?;
            Ok([field::KEY, field::PASSWORD]
                .iter()
                .any(|f| secret.get(f) == Some(value)))
        })();
        self.note(who, name, "compared with a file", matches!(held, Ok(true)))?;
        held
    }

    /// Whether `who` may use an item now, for a caller that asks the owner if not.
    pub fn may(&self, who: &Who, name: &str, access: Access) -> Result<bool> {
        Ok(match who {
            Who::Hq | Who::Owner => true,
            _ => self
                .standing(who, name)?
                .is_some_and(|g| g.access != Access::Off && g.access >= access),
        })
    }

    /// What the owner said about `who` and this item, if anything.
    pub fn standing(&self, who: &Who, name: &str) -> Result<Option<Grant>> {
        Ok(standing(&self.grants()?, who, name, self.now()).cloned())
    }

    fn recorded(&self, name: &str, who: &Who, what: &str, found: Result<Opened>) -> Result<Opened> {
        match &found {
            // A name nobody has is not a use, and writing it down would let a caller fill the record.
            Err(LockboxError::NotFound(_) | LockboxError::Invalid(_)) => {}
            _ => self.note(who, name, what, found.is_ok())?,
        }
        found
    }

    /// `needs` is the permission a caller other than HQ and the owner must hold; `None` when the owner
    /// approved this very request.
    fn try_open(&self, name: &str, who: &Who, needs: Option<Access>) -> Result<Opened> {
        if self.is_frozen() {
            return Err(LockboxError::Frozen);
        }
        let item = self.read_item(name)?;
        let key = self.key()?;
        let (meta, secret) = item
            .open(&key)
            .ok_or_else(|| LockboxError::Broken(name.into()))?;
        // Read from the opened item: only then is it proven.
        if !meta.on {
            return Err(LockboxError::Off(name.into()));
        }
        let allowed = match (who, needs) {
            (Who::Hq | Who::Owner, _) | (_, None) => true,
            (_, Some(access)) => standing(&self.read_grants(&key)?, who, name, self.now())
                .is_some_and(|g| g.access != Access::Off && g.access >= access),
        };
        if !allowed {
            return Err(LockboxError::NotAllowed {
                who: who.to_string(),
                item: name.into(),
            });
        }
        Ok(Opened {
            meta,
            secret,
            who: who.clone(),
        })
    }

    fn read_grants(&self, key: &MasterKey) -> Result<Vec<Grant>> {
        let bytes = match std::fs::read(self.dir.join(GRANTS_FILE)) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e.into()),
        };
        open_file(GRANTS_FILE, &bytes, key)
            .and_then(|plain| serde_json::from_slice(&plain).ok())
            .ok_or_else(|| LockboxError::Broken("the list of permissions".into()))
    }

    fn edit_grants(&self, key: &MasterKey, change: impl FnOnce(&mut Vec<Grant>)) -> Result<()> {
        let now = self.now();
        let mut grants = self.read_grants(key)?;
        change(&mut grants);
        grants.retain(|g| g.until.is_none_or(|u| now < u));
        let plain = serde_json::to_vec(&grants).expect("serialises");
        write_private(
            &self.dir.join(GRANTS_FILE),
            &seal_file(GRANTS_FILE, &plain, key),
        )
    }

    /// Permissions in force.
    pub fn grants(&self) -> Result<Vec<Grant>> {
        if !self.dir.join(GRANTS_FILE).exists() {
            return Ok(Vec::new());
        }
        let now = self.now();
        let mut grants = self.read_grants(&self.key()?)?;
        grants.retain(|g| g.until.is_none_or(|u| now < u));
        Ok(grants)
    }

    /// The owner lets `who` use an item. A new permission takes the place of the old one. One that
    /// ends at `until` lies over a lasting one that goes less far, which holds again afterwards. A
    /// lasting one that goes as far or further is dropped, so nothing keeps the level past its end.
    pub fn allow(&self, who: Who, item: &str, access: Access, until: Option<i64>) -> Result<()> {
        let _lock = self.lock()?;
        self.meta(item)?;
        let who = who.kept();
        if access == Access::Off && until.is_some() {
            return Err(LockboxError::Invalid("shutting out has no end time".into()));
        }
        let grant = Grant {
            who: who.clone(),
            item: item.into(),
            access,
            at: self.now(),
            until,
        };
        let now = grant.at;
        self.edit_grants(&self.key()?, |g| {
            let same = |o: &Grant| o.who == grant.who && o.item == grant.item;
            match grant.until {
                // First in the list, since the first line that still holds is the one that counts.
                Some(_) => {
                    g.retain(|o| !same(o) || (o.until.is_none() && o.access < grant.access));
                    g.insert(0, grant);
                }
                None => {
                    g.retain(|o| !same(o));
                    g.push(grant);
                }
            }
        })?;
        let said = match access {
            Access::Off => "shut out by the owner",
            _ => "allowed by the owner",
        };
        let how_long = until.map_or(String::new(), |u| format!(" for {}", span(u - now)));
        self.note(&who, item, &format!("{said}{how_long}"), true)
    }

    /// The owner takes it back. Returns whether there was one.
    pub fn disallow(&self, who: &Who, item: &str) -> Result<bool> {
        let _lock = self.lock()?;
        let who = &who.clone().kept();
        let mut found = false;
        self.edit_grants(&self.key()?, |g| {
            let before = g.len();
            g.retain(|g| !(g.who == *who && g.item == item));
            found = g.len() != before;
        })?;
        if found {
            self.note(who, item, "permission taken back", true)?;
        }
        Ok(found)
    }

    /// Brings every permission `who` has down to `max` at most, or takes them away when `max` is
    /// `None`. Lines that shut them out stay. It can only narrow what they have, never give.
    /// Returns how many lines changed.
    pub fn narrow_grants(&self, who: &Who, max: Option<Access>) -> Result<usize> {
        let _lock = self.lock()?;
        let who = who.clone().kept();
        let above =
            |g: &Grant| g.who == who && g.access != Access::Off && max.is_none_or(|m| g.access > m);
        let items: Vec<String> = self
            .grants()?
            .into_iter()
            .filter(|g| above(g))
            .map(|g| g.item)
            .collect();
        if items.is_empty() {
            return Ok(0);
        }
        self.edit_grants(&self.key()?, |grants| match max {
            Some(max) => grants
                .iter_mut()
                .filter(|g| above(g))
                .for_each(|g| g.access = max),
            None => grants.retain(|g| !above(g)),
        })?;
        for item in &items {
            self.note(&who, item, "permission narrowed by the owner", true)?;
        }
        Ok(items.len())
    }

    /// Shuts the Lockbox: nothing in it can be used until the owner opens it. Needs no key, so it
    /// works when the key does not. Returns how many items were shut in.
    pub fn freeze(&self) -> Result<usize> {
        private_dir(&self.dir)?;
        write_private(
            &self.dir.join(FROZEN_FILE),
            self.now().to_string().as_bytes(),
        )?;
        self.clear_sent()?;
        Ok(self.names().len())
    }

    /// The owner opens it again.
    pub fn unfreeze(&self) -> Result<()> {
        match std::fs::remove_file(self.dir.join(FROZEN_FILE)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }

    /// Whether it is shut. A folder that cannot be looked at counts as shut.
    pub fn is_frozen(&self) -> bool {
        self.dir.join(FROZEN_FILE).try_exists().unwrap_or(true)
    }

    /// Why nothing here could be used right now, for a status line. `None` when all is well.
    pub fn trouble(&self) -> Option<String> {
        if self.is_frozen() {
            return Some(LockboxError::Frozen.to_string());
        }
        if !self.holds_sealed() {
            return match self.key.load() {
                Err(e) => Some(e.to_string()),
                Ok(_) => None,
            };
        }
        self.key().err().map(|e| e.to_string())
    }

    /// Writes down that something was not done for `who`, or did not go through. A caller that keeps
    /// trying is written down once per thing and only so often, so it cannot push the older lines out
    /// of the record. A name nobody has is not written.
    pub fn refused(&self, name: &str, who: &Who, what: &str) -> Result<()> {
        self.meta(name)?;
        let since = self.now() - REFUSAL_WINDOW_SECS;
        let who_word = who.to_string();
        let recent: Vec<Use> = self
            .uses(REFUSAL_LOOK_BACK)
            .into_iter()
            .filter(|u| !u.ok && u.at > since && u.who == who_word)
            .collect();
        if recent.len() >= REFUSALS_PER_WINDOW
            || recent.iter().any(|u| u.item == name && u.what == what)
        {
            return Ok(());
        }
        self.note(who, name, what, false)
    }

    /// Writes down that a call HQ made with an item came back with an error, or not at all.
    pub fn failed(&self, opened: &Opened, what: &str) -> Result<()> {
        let what = format!("{what}{FAILED}");
        self.note(&opened.who, &opened.meta.name, &what, true)
    }

    /// The newest uses, newest first.
    pub fn uses(&self, limit: usize) -> Vec<Use> {
        record::latest(&self.dir.join(USES_FILE), limit)
    }

    pub(crate) fn note(&self, who: &Who, item: &str, what: &str, ok: bool) -> Result<()> {
        private_dir(&self.dir)?;
        record::add(
            &self.dir.join(USES_FILE),
            &Use {
                at: self.now(),
                who: who.to_string(),
                item: item.into(),
                what: what.into(),
                ok,
            },
        )
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }
}

/// A length of time as the record says it, rounded up.
fn span(secs: i64) -> String {
    let minutes = (secs.max(0) + 59) / 60;
    match minutes {
        ..60 => format!("{minutes} minutes"),
        60 => "1 hour".into(),
        61..2_880 => format!("{} hours", (minutes + 59) / 60),
        _ => format!("{} days", (minutes + 1_439) / 1_440),
    }
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
