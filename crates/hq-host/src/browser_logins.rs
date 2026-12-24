//! Saved logins for the `browser` tool: the store, the list of sites each may be typed on, and the
//! one door a value comes out of (`Logins::reveal`). Design: `docs/plans/browser-credentials.md`.
//!
//! A login is three entries in the host's secret vault under [`SERVICE`]: `<name>__username`,
//! `<name>__password` and `<name>__meta` (label and allowed origins, no secrets). A names-only
//! index file lets a listing avoid enumerating the Keychain. The origins in the vault entry are the
//! ones that count: at use the index must agree with them, so editing the index file alone cannot
//! add a site.
//!
//! The values are encrypted before the vault gets them ([`seal`]), since on a Mac other programs
//! of the owner's can read the vault. An entry saved before that is encrypted the first time the
//! store is opened.
//!
//! Nothing here sends a value anywhere. The owner creates logins; no model-facing code path calls
//! `add` or `remove`.

use crate::secret_targets::SecretVault;
use crate::secrets::SecretDeliverError;
use serde::{Deserialize, Serialize};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

mod seal;
use seal::{Sealer, is_sealed};

type Fail = SecretDeliverError;

/// The vault service every saved login lives under.
pub const SERVICE: &str = "hq.secrets.browser";
pub const USERNAME: &str = "username";
pub const PASSWORD: &str = "password";
const META: &str = "meta";
/// Most sites one login may be typed on.
pub const MAX_ORIGINS: usize = 8;
pub const MAX_LABEL_CHARS: usize = 60;
pub const MAX_NAME_CHARS: usize = 32;
/// A shorter password is refused: the output scrub matches exact runs of at least this length.
pub const MIN_PASSWORD_CHARS: usize = 4;
pub const MAX_VALUE_BYTES: usize = 1024;

fn fail(code: &'static str, message: impl Into<String>) -> Fail {
    Fail::new(code, message)
}

/// A login's name: `[a-z][a-z0-9_]{0,31}`, no `__` (it separates the name from the field), not
/// ending in `_`. It becomes part of a vault entry name, so it is never a path part or a flag.
pub fn check_name(name: &str) -> Result<(), Fail> {
    let ok = !name.is_empty()
        && name.len() <= MAX_NAME_CHARS
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        && !name.contains("__")
        && !name.ends_with('_');
    if ok {
        Ok(())
    } else {
        Err(fail(
            "invalid_name",
            "a login name is lowercase letters, digits and single underscores, starts with a \
             letter, and is at most 32 characters",
        ))
    }
}

fn is_loopback(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1" | "[::1]")
}

/// The exact origin (scheme, host, port) of a site, in the form two addresses are compared by, or a
/// refusal. No wildcards, no path, query, fragment or user info. `https` only, except the owner's
/// own loopback dev apps. An internationalised host comes out in its ASCII (punycode) form, so a
/// look-alike never equals the real one.
pub fn parse_origin(text: &str) -> Result<String, Fail> {
    let bad = |why: &str| fail("invalid_origin", format!("{why}: `{}`", clip(text)));
    let url = url::Url::parse(text.trim())
        .map_err(|_| bad("not an address; write it whole, like https://app.example.com"))?;
    if text.contains('*') {
        return Err(bad("no wildcards: list each site on its own"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(bad("no user name or password in the address"));
    }
    if url.query().is_some() || url.fragment().is_some() || url.path() != "/" {
        return Err(bad("an origin has no path, query or fragment"));
    }
    let host = url.host_str().ok_or_else(|| bad("no host"))?;
    match url.scheme() {
        "https" => {}
        "http" if is_loopback(host) => {}
        "http" => return Err(bad("http is only for localhost; use https")),
        _ => return Err(bad("only https addresses")),
    }
    Ok(url.origin().ascii_serialization())
}

fn clip(s: &str) -> String {
    s.chars().take(80).collect()
}

/// What a listing shows: no value, no length, no hint at the account name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub name: String,
    pub label: String,
    pub origins: Vec<String>,
    /// Seconds since the epoch.
    pub created: u64,
}

#[derive(Serialize, Deserialize)]
struct Meta {
    label: String,
    origins: Vec<String>,
    created: u64,
}

#[derive(Default, Serialize, Deserialize)]
struct Index {
    #[serde(default)]
    logins: Vec<Entry>,
    /// Every entry in the vault is encrypted: an entry that is not was put there by something else.
    #[serde(default)]
    sealed: bool,
}

/// What the owner typed for a new login.
pub struct NewLogin<'a> {
    pub name: &'a str,
    pub label: &'a str,
    pub origins: &'a [String],
    pub username: &'a str,
    pub password: &'a str,
}

/// The saved logins of this computer.
pub struct Logins<'a> {
    vault: &'a dyn SecretVault,
    index: PathBuf,
}

/// `<hq dir>/browser/logins.json`.
pub fn default_index_path(hq_dir: &Path) -> PathBuf {
    hq_dir.join("browser").join("logins.json")
}

/// Encrypts this computer's logins if an older HQ saved them plain. Called as the host starts, so
/// a login nobody uses does not stay as it was.
pub fn seal_this_computers() {
    let index = default_index_path(&hq_core::config::HqConfig::hq_dir());
    if !index.exists() {
        return;
    }
    let done = crate::secret_targets::system_vault()
        .and_then(|vault| Logins::new(vault.as_ref(), index).seal_saved());
    if let Err(e) = done {
        eprintln!("hq host: the saved logins could not be encrypted yet: {e}");
    }
}

fn entry_name(name: &str, field: &str) -> String {
    format!("{name}__{field}")
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn plain_value(what: &str, value: &str) -> Result<(), Fail> {
    if value.is_empty() || value.len() > MAX_VALUE_BYTES || value.chars().any(char::is_control) {
        return Err(fail(
            "invalid_value",
            format!("the {what} must be 1 to {MAX_VALUE_BYTES} bytes with no control characters"),
        ));
    }
    Ok(())
}

impl<'a> Logins<'a> {
    pub fn new(vault: &'a dyn SecretVault, index: PathBuf) -> Self {
        Self { vault, index }
    }

    fn read_index(&self) -> Result<Index, Fail> {
        match fs::read_to_string(&self.index) {
            Ok(text) => serde_json::from_str(&text)
                .map_err(|_| fail("index_unreadable", "the saved-logins index is not valid")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Index::default()),
            Err(e) => Err(fail(
                "index_unreadable",
                format!("could not read the saved-logins index: {e}"),
            )),
        }
    }

    /// The index's folder, made private.
    fn folder(&self) -> Result<&Path, Fail> {
        let dir = self
            .index
            .parent()
            .ok_or_else(|| fail("write_failed", "the index has no folder"))?;
        fs::create_dir_all(dir)
            .and_then(|()| fs::set_permissions(dir, fs::Permissions::from_mode(0o700)))
            .map_err(|e| fail("write_failed", format!("saved-logins folder: {e}")))?;
        Ok(dir)
    }

    /// Encrypts what was saved before entries were encrypted. Once, for all of them: the index
    /// then says so, and a plain entry is refused from there on.
    pub fn seal_saved(&self) -> Result<(), Fail> {
        let mut index = self.read_index()?;
        if index.sealed || index.logins.is_empty() {
            return Ok(());
        }
        let sealer = Sealer::open(self.folder()?)?;
        for login in &index.logins {
            for field in [USERNAME, PASSWORD, META] {
                let entry = entry_name(&login.name, field);
                let stored = self.vault.get(SERVICE, &entry)?.map(Zeroizing::new);
                if let Some(plain) = stored.filter(|v| !is_sealed(v)) {
                    self.vault
                        .put(SERVICE, &entry, &sealer.seal(&entry, &plain)?)?;
                }
            }
        }
        index.sealed = true;
        self.write_index(&index)
    }

    /// One entry of the vault, decrypted.
    fn read_entry(&self, entry: &str) -> Result<Option<Zeroizing<String>>, Fail> {
        let Some(stored) = self.vault.get(SERVICE, entry)? else {
            return Ok(None);
        };
        Sealer::open(self.folder()?)?
            .unseal(entry, &stored)
            .map(Some)
    }

    fn write_index(&self, index: &Index) -> Result<(), Fail> {
        self.folder()?;
        let text = serde_json::to_string_pretty(index)
            .map_err(|_| fail("write_failed", "could not write the index"))?;
        crate::secrets::atomic_write_0600(&self.index, &text)
    }

    /// The saved logins, by name. Never a value.
    pub fn list(&self) -> Result<Vec<Entry>, Fail> {
        Ok(self.read_index()?.logins)
    }

    /// Saves a new login. An existing name is refused: remove it first, so a typo cannot silently
    /// replace a login. The index is written last, so a failure leaves nothing listed, and the
    /// entries already written are taken back.
    pub fn add(&self, new: &NewLogin<'_>) -> Result<Entry, Fail> {
        check_name(new.name)?;
        if new.label.trim().is_empty() || new.label.chars().count() > MAX_LABEL_CHARS {
            return Err(fail(
                "invalid_label",
                format!("the label is 1 to {MAX_LABEL_CHARS} characters"),
            ));
        }
        if new.label.chars().any(char::is_control) {
            return Err(fail("invalid_label", "the label has a control character"));
        }
        plain_value("username", new.username)?;
        plain_value("password", new.password)?;
        if new.password.chars().count() < MIN_PASSWORD_CHARS {
            return Err(fail(
                "invalid_value",
                format!("a password under {MIN_PASSWORD_CHARS} characters is not stored"),
            ));
        }
        let mut origins = Vec::new();
        for o in new.origins {
            let o = parse_origin(o)?;
            if !origins.contains(&o) {
                origins.push(o);
            }
        }
        if origins.is_empty() || origins.len() > MAX_ORIGINS {
            return Err(fail(
                "invalid_origin",
                format!("a login lists 1 to {MAX_ORIGINS} sites"),
            ));
        }
        origins.sort();

        self.seal_saved()?;
        let sealer = Sealer::open(self.folder()?)?;
        let put =
            |entry: &str, value: &str| self.vault.put(SERVICE, entry, &sealer.seal(entry, value)?);
        let mut index = self.read_index()?;
        index.sealed = true;
        let meta_entry = entry_name(new.name, META);
        if index.logins.iter().any(|e| e.name == new.name)
            || self.vault.get(SERVICE, &meta_entry)?.is_some()
        {
            return Err(fail(
                "exists",
                format!("a login named {} exists; remove it first", new.name),
            ));
        }
        let entry = Entry {
            name: new.name.into(),
            label: new.label.trim().into(),
            origins,
            created: now_secs(),
        };
        let meta = serde_json::to_string(&Meta {
            label: entry.label.clone(),
            origins: entry.origins.clone(),
            created: entry.created,
        })
        .map_err(|_| fail("write_failed", "could not encode the login"))?;

        let written = put(&entry_name(new.name, USERNAME), new.username)
            .and_then(|()| put(&entry_name(new.name, PASSWORD), new.password))
            .and_then(|()| put(&meta_entry, &meta))
            .and_then(|()| {
                index.logins.push(entry.clone());
                index.logins.sort_by(|a, b| a.name.cmp(&b.name));
                self.write_index(&index)
            });
        if let Err(e) = written {
            self.take_back(new.name);
            return Err(e);
        }
        Ok(entry)
    }

    fn take_back(&self, name: &str) {
        for field in [USERNAME, PASSWORD, META] {
            let _ = self.vault.delete(SERVICE, &entry_name(name, field));
        }
    }

    /// Removes a login from the vault and the index. `false` when there was none.
    pub fn remove(&self, name: &str) -> Result<bool, Fail> {
        check_name(name)?;
        let mut index = self.read_index()?;
        let listed = index.logins.iter().any(|e| e.name == name);
        let stored = self.vault.get(SERVICE, &entry_name(name, META))?.is_some();
        for field in [USERNAME, PASSWORD, META] {
            self.vault.delete(SERVICE, &entry_name(name, field))?;
        }
        index.logins.retain(|e| e.name != name);
        self.write_index(&index)?;
        Ok(listed || stored)
    }

    /// Whether `origin` may have login `name` typed into it. The origin list is read from the
    /// vault entry and must equal the index's. Refusals never say more than the login's name and
    /// the origin that was asked for.
    /// Returns the login's sites when `origin` is one of them.
    pub fn check_origin(&self, name: &str, origin: &str) -> Result<Vec<String>, Fail> {
        check_name(name)?;
        let origin = parse_origin(origin)?;
        self.seal_saved()?;
        let raw = self
            .read_entry(&entry_name(name, META))?
            .ok_or_else(|| fail("unknown_login", format!("no saved login named {name}")))?;
        let meta: Meta = serde_json::from_str(&raw)
            .map_err(|_| fail("login_unreadable", format!("login {name} is not readable")))?;
        let index = self.read_index()?;
        let listed = index.logins.iter().find(|e| e.name == name);
        if listed.is_none_or(|e| e.origins != meta.origins) {
            return Err(fail(
                "index_mismatch",
                format!("login {name} does not match the saved-logins index; nothing was typed"),
            ));
        }
        if meta.origins.contains(&origin) {
            Ok(meta.origins)
        } else {
            Err(fail(
                "origin_not_listed",
                format!("login {name} is not saved for {origin}; add the site on the computer"),
            ))
        }
    }

    /// The value of one field, for the host to type. The only way a value leaves the store, and it
    /// checks the origin first: a refused origin never touches the secret entries.
    pub fn reveal(&self, name: &str, field: &str, origin: &str) -> Result<Zeroizing<String>, Fail> {
        if field != USERNAME && field != PASSWORD {
            return Err(fail(
                "invalid_field",
                "a login has a username and a password",
            ));
        }
        self.check_origin(name, origin)?;
        self.read_entry(&entry_name(name, field))?
            .ok_or_else(|| fail("missing_field", format!("login {name} has no {field}")))
    }
}

#[cfg(test)]
mod tests;
