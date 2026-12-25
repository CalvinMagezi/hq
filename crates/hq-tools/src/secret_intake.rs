//! Zero-knowledge pending secret request store.
//!
//! Stores metadata only (never raw secret values), enforces single-use delivery and TTL expiry,
//! and notifies waiting `secret_request` tool calls with a metadata-only resolution.

use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path};
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::sync::watch;

/// Inbox / ValueItem source for pending secret requests.
pub const SECRET_REQUEST_SOURCE: &str = "secret-request";
/// Default env file relative to `cwd`.
pub const DEFAULT_ENV_FILE: &str = ".env.local";
/// Delivery targets a `secret_request` may name.
pub const TARGET_REPO_ENV: &str = "repo_env";
pub const TARGET_HOST_KEYCHAIN: &str = "host_keychain";
pub const TARGET_HELPER_ENV: &str = "helper_env";
pub const TARGET_CONVEX_ENV: &str = "convex_env";
pub const TARGET_VERCEL_ENV: &str = "vercel_env";
/// Into the Lockbox on the machine HQ runs on (`docs/security/LOCKBOX.md`).
pub const TARGET_LOCKBOX: &str = "lockbox";
/// Every accepted `target_kind`.
pub const TARGET_KINDS: &[&str] = &[
    TARGET_REPO_ENV,
    TARGET_HOST_KEYCHAIN,
    TARGET_HELPER_ENV,
    TARGET_CONVEX_ENV,
    TARGET_VERCEL_ENV,
    TARGET_LOCKBOX,
];
const ENVIRONMENTS: &[&str] = &["development", "preview", "production"];
const MAX_TARGET_TOKEN_LEN: usize = 64;
/// Default TTL for a pending secret request (15 minutes).
pub const DEFAULT_TTL_SECS: u64 = 900;
/// Minimum allowed TTL (30 seconds).
pub const MIN_TTL_SECS: u64 = 30;
/// Maximum allowed TTL (1 hour).
pub const MAX_TTL_SECS: u64 = 3600;
/// Maximum vars in one secret request.
pub const MAX_SECRET_VARS: usize = 32;
/// Maximum open pending requests kept at once.
pub const MAX_PENDING_REQUESTS: usize = 64;
/// How long resolved records are kept in memory so repeat calls get `410 Gone` instead of `404`.
const RESOLVED_KEEP_SECS: i64 = 3600;

mod outside;
pub use outside::{Keyed, Made};

/// Called when a request is filed, so the web server can tell the owner's open apps.
pub type CreatedCallback = Arc<dyn Fn(&PendingSecretView) + Send + Sync>;

/// The pending store of the process, and what to do when a card is filed in it. The web server owns
/// it; a tool that files a card for somebody outside gets the same one, or none in a process with no
/// web server, since a card nobody can answer is a lie.
#[derive(Clone)]
pub struct SecretIntake {
    pub store: Arc<SecretRequestStore>,
    pub on_created: Option<CreatedCallback>,
}

/// Clock seam so tests can advance time deterministically without sleeping.
pub trait Clock: Send + Sync {
    fn now(&self) -> DateTime<Utc>;
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }
}

/// One requested variable's metadata (never a value).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretVarSpec {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default)]
    pub optional: bool,
}

/// One more item of a request that asks for several. The first is the target's own name and label.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockboxExtra {
    pub name: String,
    pub label: String,
    /// The account name, shown on the card and stored, so the owner types only the password.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
}

/// What a `lockbox` request makes. The owner sees all of it on the card before typing anything.
///
/// `account` and `more` are for a request from outside (`lockbox_request`). Both default, so a build
/// that does not know them still reads the card, and its one line (`line`) names every item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockboxTarget {
    pub name: String,
    pub label: String,
    /// The only places the value may ever be sent.
    pub sites: Vec<String>,
    pub send_as: hq_lockbox::SendAs,
    /// Something of that name is there already.
    #[serde(default)]
    pub replaces: bool,
    /// The first item's account name, when the caller gave it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// Further items that get the same password.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub more: Vec<LockboxExtra>,
}

/// The most items one request names.
pub const MAX_LOCKBOX_ITEMS: usize = 5;

impl LockboxTarget {
    /// Every item the request makes, the first one included.
    pub fn items(&self) -> Vec<LockboxExtra> {
        let first = LockboxExtra {
            name: self.name.clone(),
            label: self.label.clone(),
            account: self.account.clone(),
        };
        std::iter::once(first)
            .chain(self.more.iter().cloned())
            .collect()
    }

    fn item_of(&self, extra: &LockboxExtra) -> hq_lockbox::NewItem {
        hq_lockbox::NewItem {
            name: extra.name.clone(),
            label: extra.label.clone(),
            kind: if self.send_as == hq_lockbox::SendAs::Nowhere {
                hq_lockbox::Kind::WebsiteLogin
            } else {
                hq_lockbox::Kind::ApiKey
            },
            origins: self.sites.clone(),
            send_as: self.send_as.clone(),
            on: true,
        }
    }

    /// Checked and in its normal form, as it will be stored.
    pub(crate) fn checked(&self) -> Result<Self, SecretStoreError> {
        let invalid = |e: hq_lockbox::LockboxError| SecretStoreError::Invalid(e.to_string());
        let mut out = Vec::new();
        for extra in self.items() {
            let meta = self.item_of(&extra).check(0).map_err(invalid)?;
            out.push((meta, extra.account));
        }
        let (first, account) = out.remove(0);
        Ok(Self {
            name: first.name,
            label: first.label,
            sites: first.origins,
            send_as: first.send_as,
            replaces: self.replaces,
            account,
            more: out
                .into_iter()
                .map(|(m, account)| LockboxExtra {
                    name: m.name,
                    label: m.label,
                    account,
                })
                .collect(),
        })
    }

    /// Whether the owner types an account name: not when every item came with its own.
    fn asks_account(&self) -> bool {
        self.items().iter().any(|i| i.account.is_none())
    }

    /// The one line every card shows, old app builds included: what it is and where it may go.
    fn line(&self) -> String {
        let typed = self.send_as == hq_lockbox::SendAs::Nowhere;
        let sites: Vec<&str> = self
            .sites
            .iter()
            .map(|s| s.strip_prefix("https://").unwrap_or(s))
            .collect();
        let items: Vec<String> = self
            .items()
            .iter()
            .map(|i| match &i.account {
                Some(account) => format!("{} (account {account})", i.name),
                None => i.name.clone(),
            })
            .collect();
        format!(
            "{LOCKBOX_LINE} {}{}, {} only {} {}",
            items.join(", "),
            if self.replaces {
                " (replaces the one there)"
            } else {
                ""
            },
            if typed { "typed" } else { "sent" },
            if typed { "on" } else { "to" },
            sites.join(" and ")
        )
    }

    /// Puts the values the owner typed into `lockbox`. Returns the names of what was kept.
    ///
    /// Several items get the same values. Every name is looked at before the first is stored, and an
    /// item stored here is taken out again if a later one fails, so a failure leaves none of them.
    pub fn store(
        &self,
        lockbox: &hq_lockbox::Lockbox,
        values: &[(&str, &str)],
    ) -> hq_lockbox::Result<Vec<String>> {
        let items = self.items();
        if !self.replaces {
            for item in &items {
                if lockbox.meta(&item.name).is_ok() {
                    return Err(hq_lockbox::LockboxError::Exists(item.name.clone()));
                }
            }
        }
        let mut kept: Vec<hq_lockbox::Meta> = Vec::new();
        for item in &items {
            match self.put_one(lockbox, item, values) {
                Ok(meta) => kept.push(meta),
                Err(e) => {
                    return Err(take_out(lockbox, &kept).unwrap_or(e));
                }
            }
        }
        Ok(values.iter().map(|(n, _)| n.to_string()).collect())
    }

    fn put_one(
        &self,
        lockbox: &hq_lockbox::Lockbox,
        item: &LockboxExtra,
        values: &[(&str, &str)],
    ) -> hq_lockbox::Result<hq_lockbox::Meta> {
        let mut secret = hq_lockbox::Secret::new();
        for (name, value) in values {
            secret.set(name, value.to_string())?;
        }
        if let Some(account) = &item.account {
            secret.set(hq_lockbox::field::USERNAME, account.clone())?;
        }
        // An item that turned up since the card was made is not overwritten: the card did not say so.
        lockbox.put(&self.item_of(item), &secret, self.replaces)
    }
}

/// Takes out what a store that failed part way had put in, and nothing somebody put there since. Says
/// what could not be taken out.
fn take_out(
    lockbox: &hq_lockbox::Lockbox,
    kept: &[hq_lockbox::Meta],
) -> Option<hq_lockbox::LockboxError> {
    let stayed: Vec<&str> = kept
        .iter()
        .filter(|meta| lockbox.meta(&meta.name).is_ok_and(|now| now == **meta))
        .filter(|meta| lockbox.remove(&meta.name).is_err())
        .map(|meta| meta.name.as_str())
        .collect();
    (!stayed.is_empty()).then(|| {
        hq_lockbox::LockboxError::Invalid(format!(
            "not all of it could be stored, and {} stayed in the Lockbox: remove it there",
            stayed.join(", ")
        ))
    })
}

/// How a `lockbox` request's line starts.
const LOCKBOX_LINE: &str = "Lockbox:";

/// Input to create a pending secret request.
#[derive(Debug, Clone, Default)]
pub struct SecretRequestCreate {
    pub thread_id: Option<String>,
    pub host: String,
    pub target_kind: String,
    pub cwd: String,
    pub env_file: String,
    pub vars: Vec<SecretVarSpec>,
    pub reason: String,
    pub ttl_secs: u64,
    pub environment: Option<String>,
    pub session_id: Option<String>,
    pub service_name: Option<String>,
    pub lockbox: Option<LockboxTarget>,
}

/// Public metadata view of a pending secret request (returned to Web UI / Inbox).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingSecretView {
    pub request_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    pub host: String,
    pub target_kind: String,
    pub cwd: String,
    pub env_file: String,
    pub vars: Vec<SecretVarSpec>,
    pub reason: String,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lockbox: Option<LockboxTarget>,
}

/// Terminal state of a secret request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretStatus {
    Delivered,
    Cancelled,
    Expired,
}

/// Metadata-only resolution returned to the waiting `secret_request` tool and HTTP caller.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretResolution {
    pub status: SecretStatus,
    pub request_id: String,
    pub vars_delivered: Vec<String>,
    pub target_summary: String,
}

/// Errors returned by [`SecretRequestStore`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretStoreError {
    NotFound,
    Gone(&'static str),
    Invalid(String),
}

impl std::fmt::Display for SecretStoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound => write!(f, "secret request not found"),
            Self::Gone(why) => write!(f, "secret request is no longer active ({why})"),
            Self::Invalid(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for SecretStoreError {}

enum Phase {
    Pending,
    Delivering,
    Resolved(SecretResolution, DateTime<Utc>),
}

struct Record {
    view: PendingSecretView,
    phase: Phase,
    tx: watch::Sender<Option<SecretResolution>>,
    /// Set for a request from outside, so the same call finds the same card (`outside`).
    key: Option<String>,
}

/// Validates a POSIX environment variable name: `[A-Za-z_][A-Za-z0-9_]*`.
pub fn is_valid_var_name(name: &str) -> bool {
    if name.is_empty() || name.len() > 128 {
        return false;
    }
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Validates a relative `env_file` path without traversal.
pub fn validate_env_file_path(env_file: &str) -> Result<String, String> {
    let trimmed = env_file.trim();
    if trimmed.is_empty() {
        return Err("env_file cannot be empty".into());
    }
    if trimmed.contains('\0')
        || trimmed.contains('\n')
        || trimmed.contains('\r')
        || trimmed.contains('\\')
    {
        return Err("env_file contains invalid characters".into());
    }
    let path = Path::new(trimmed);
    if path.is_absolute() {
        return Err("env_file must be relative to cwd".into());
    }
    let mut parts = Vec::new();
    for comp in path.components() {
        match comp {
            Component::Normal(p) => parts.push(p.to_string_lossy().into_owned()),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err("env_file cannot contain path traversal".into());
            }
        }
    }
    if parts.is_empty() {
        return Err("env_file must name a file".into());
    }
    Ok(parts.join("/"))
}

/// The checked, kind-specific part of a request. `label` fills the `env_file` slot: the file for
/// `repo_env`, a short name of the destination for every other kind.
struct Target {
    cwd: String,
    label: String,
    environment: Option<String>,
    session_id: Option<String>,
    service_name: Option<String>,
    lockbox: Option<LockboxTarget>,
}

fn clean_opt(value: &Option<String>) -> Option<String> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn target_token(what: &str, value: Option<String>) -> Result<Option<String>, SecretStoreError> {
    let Some(v) = value else { return Ok(None) };
    let ok = v.len() <= MAX_TARGET_TOKEN_LEN
        && v != "."
        && v != ".."
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if ok {
        Ok(Some(v))
    } else {
        Err(SecretStoreError::Invalid(format!(
            "{what} is up to {MAX_TARGET_TOKEN_LEN} letters, digits, '.', '_' or '-'"
        )))
    }
}

fn normalize_target(req: &SecretRequestCreate) -> Result<Target, SecretStoreError> {
    let invalid = |m: &str| SecretStoreError::Invalid(m.to_string());
    let kind = req.target_kind.as_str();
    let environment = clean_opt(&req.environment);
    if let Some(e) = &environment
        && !ENVIRONMENTS.contains(&e.as_str())
    {
        return Err(invalid("environment is development, preview or production"));
    }
    if kind == TARGET_CONVEX_ENV && environment.as_deref() == Some("preview") {
        return Err(invalid("convex_env supports development and production"));
    }
    let session_id = target_token("session_id", clean_opt(&req.session_id))?;
    let service_name = target_token("service_name", clean_opt(&req.service_name))?;
    let cwd = req.cwd.trim();
    if cwd.contains('\0') {
        return Err(invalid("cwd is required"));
    }
    let in_folder = matches!(
        kind,
        TARGET_REPO_ENV | TARGET_CONVEX_ENV | TARGET_VERCEL_ENV
    );
    if in_folder && cwd.is_empty() {
        return Err(invalid("cwd is required"));
    }
    let with_env = |base: &str| match &environment {
        Some(e) => format!("{base}:{e}"),
        None => base.to_string(),
    };
    let lockbox = match (kind, &req.lockbox) {
        (TARGET_LOCKBOX, Some(l)) => Some(l.checked()?),
        (TARGET_LOCKBOX, None) => return Err(invalid("name the item and the sites it is for")),
        _ => None,
    };
    let label = match kind {
        TARGET_LOCKBOX => lockbox
            .as_ref()
            .map(LockboxTarget::line)
            .unwrap_or_default(),
        TARGET_REPO_ENV => {
            validate_env_file_path(&req.env_file).map_err(SecretStoreError::Invalid)?
        }
        TARGET_HOST_KEYCHAIN => with_env(&format!(
            "keychain:{}",
            service_name.as_deref().unwrap_or("default")
        )),
        TARGET_HELPER_ENV => {
            let id = session_id
                .as_deref()
                .ok_or_else(|| invalid("session_id names the helper session"))?;
            format!("helper:{id}")
        }
        TARGET_VERCEL_ENV if environment.is_none() => {
            return Err(invalid("vercel_env needs an environment"));
        }
        _ => with_env(kind.trim_end_matches("_env")),
    };
    Ok(Target {
        cwd: if in_folder {
            cwd.to_string()
        } else {
            String::new()
        },
        label,
        environment,
        session_id,
        service_name,
        lockbox,
    })
}

/// Builds a concise metadata-only target summary (`host:repo/env_file`).
pub fn target_summary(host: &str, cwd: &str, env_file: &str) -> String {
    if cwd.is_empty() && env_file.starts_with(LOCKBOX_LINE) {
        return env_file.to_string();
    }
    if cwd.is_empty() {
        return format!("{host}:{env_file}");
    }
    let repo = Path::new(cwd)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(cwd);
    format!("{host}:{repo}/{env_file}")
}

/// Dedup key used for the Inbox `ValueItem` paired with a secret request.
pub fn dedup_key(thread_id: Option<&str>, request_id: &str) -> String {
    match thread_id {
        Some(tid) if !tid.is_empty() => format!("{SECRET_REQUEST_SOURCE}:web:{tid}:{request_id}"),
        _ => format!("{SECRET_REQUEST_SOURCE}:global:{request_id}"),
    }
}

/// In-memory zero-knowledge store for pending secret requests.
pub struct SecretRequestStore {
    clock: Arc<dyn Clock>,
    records: Mutex<HashMap<String, Record>>,
}

impl Default for SecretRequestStore {
    fn default() -> Self {
        Self::with_clock(Arc::new(SystemClock))
    }
}

impl SecretRequestStore {
    pub fn with_clock(clock: Arc<dyn Clock>) -> Self {
        Self {
            clock,
            records: Mutex::new(HashMap::new()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, Record>> {
        self.records.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn sweep_locked(map: &mut HashMap<String, Record>, now: DateTime<Utc>) {
        let mut drop_ids = Vec::new();
        for (id, rec) in map.iter_mut() {
            match &rec.phase {
                Phase::Pending if now >= rec.view.expires_at => {
                    let res = SecretResolution {
                        status: SecretStatus::Expired,
                        request_id: rec.view.request_id.clone(),
                        vars_delivered: Vec::new(),
                        target_summary: target_summary(
                            &rec.view.host,
                            &rec.view.cwd,
                            &rec.view.env_file,
                        ),
                    };
                    let _ = rec.tx.send(Some(res.clone()));
                    rec.phase = Phase::Resolved(res, now);
                }
                Phase::Resolved(res, resolved_at)
                    if (now - *resolved_at).num_seconds() > outside::keep_secs(res, &rec.key) =>
                {
                    drop_ids.push(id.clone());
                }
                _ => {}
            }
        }
        for id in drop_ids {
            map.remove(&id);
        }
    }

    /// Creates a new pending secret request (metadata only) and returns a watch receiver
    /// that resolves once the request is delivered, cancelled, or expired.
    pub fn create(
        &self,
        req: SecretRequestCreate,
    ) -> Result<(PendingSecretView, watch::Receiver<Option<SecretResolution>>), SecretStoreError>
    {
        let made = self.create_inner(req, None)?;
        Ok((made.view, made.rx))
    }

    fn create_inner(
        &self,
        req: SecretRequestCreate,
        keyed: Option<&outside::Keyed>,
    ) -> Result<outside::Made, SecretStoreError> {
        if !TARGET_KINDS.contains(&req.target_kind.as_str()) {
            return Err(SecretStoreError::Invalid(format!(
                "unsupported target_kind {:?}; use one of {}",
                req.target_kind,
                TARGET_KINDS.join(", ")
            )));
        }
        let host = req.host.trim().to_string();
        if host.is_empty() {
            return Err(SecretStoreError::Invalid("host is required".into()));
        }
        let target = normalize_target(&req)?;
        let reason = req.reason.trim().to_string();
        if reason.is_empty() {
            return Err(SecretStoreError::Invalid("reason is required".into()));
        }
        let mut req = req;
        if let Some(l) = &target.lockbox {
            // What is asked for follows from how it is sent, so a request cannot ask for more.
            let ask_account = l.asks_account();
            req.vars = l
                .send_as
                .fields()
                .iter()
                .filter(|(name, _)| ask_account || *name != hq_lockbox::field::USERNAME)
                .map(|(name, label)| SecretVarSpec {
                    name: name.to_string(),
                    label: Some(label.to_string()),
                    optional: false,
                })
                .collect();
        }
        if req.vars.is_empty() || req.vars.len() > MAX_SECRET_VARS {
            return Err(SecretStoreError::Invalid(format!(
                "vars must contain between 1 and {MAX_SECRET_VARS} items"
            )));
        }
        let mut seen = HashSet::new();
        let mut clean_vars = Vec::with_capacity(req.vars.len());
        for v in req.vars {
            let name = v.name.trim().to_string();
            if !is_valid_var_name(&name) {
                return Err(SecretStoreError::Invalid(format!(
                    "invalid variable name {:?}",
                    v.name
                )));
            }
            if !seen.insert(name.clone()) {
                return Err(SecretStoreError::Invalid(format!(
                    "duplicate variable name {name:?}"
                )));
            }
            clean_vars.push(SecretVarSpec {
                name,
                label: v
                    .label
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty()),
                optional: v.optional,
            });
        }

        let ttl = req.ttl_secs.clamp(MIN_TTL_SECS, MAX_TTL_SECS) as i64;
        let now = self.clock.now();
        let mut map = self.lock();
        Self::sweep_locked(&mut map, now);
        if let Some(keyed) = keyed
            && let Some(found) = outside::find(&map, keyed)?
        {
            return Ok(found);
        }

        let open_count = map
            .values()
            .filter(|r| matches!(r.phase, Phase::Pending | Phase::Delivering))
            .count();
        if open_count >= MAX_PENDING_REQUESTS {
            return Err(SecretStoreError::Invalid(
                "too many pending secret requests; resolve or cancel existing ones first".into(),
            ));
        }

        let request_id = uuid::Uuid::new_v4().simple().to_string();
        let view = PendingSecretView {
            request_id: request_id.clone(),
            thread_id: req.thread_id.filter(|s| !s.trim().is_empty()),
            host,
            target_kind: req.target_kind,
            cwd: target.cwd,
            env_file: target.label,
            vars: clean_vars,
            reason,
            created_at: now,
            expires_at: now + TimeDelta::seconds(ttl),
            environment: target.environment,
            session_id: target.session_id,
            service_name: target.service_name,
            lockbox: target.lockbox,
        };
        let (tx, rx) = watch::channel(None);
        map.insert(
            request_id,
            Record {
                view: view.clone(),
                phase: Phase::Pending,
                tx,
                key: keyed.map(|k| k.key.clone()),
            },
        );
        Ok(outside::Made {
            view,
            rx,
            fresh: true,
        })
    }

    /// Lists all active pending requests (oldest first), sweeping expired ones first.
    pub fn list_pending(&self) -> Vec<PendingSecretView> {
        let now = self.clock.now();
        let mut map = self.lock();
        Self::sweep_locked(&mut map, now);
        let mut pending: Vec<PendingSecretView> = map
            .values()
            .filter(|r| matches!(r.phase, Phase::Pending))
            .map(|r| r.view.clone())
            .collect();
        pending.sort_by_key(|v| v.created_at);
        pending
    }

    /// Atomically claims a pending request for delivery (single-use enforcement).
    /// Returns `Gone` if expired, already delivered, cancelled, or currently delivering.
    pub fn begin_fulfill(
        &self,
        request_id: &str,
        provided_var_names: &[String],
    ) -> Result<PendingSecretView, SecretStoreError> {
        let now = self.clock.now();
        let mut map = self.lock();
        Self::sweep_locked(&mut map, now);

        let rec = map.get_mut(request_id).ok_or(SecretStoreError::NotFound)?;
        match &rec.phase {
            Phase::Pending => {}
            Phase::Delivering => return Err(SecretStoreError::Gone("already_in_progress")),
            Phase::Resolved(res, _) => {
                let why = match res.status {
                    SecretStatus::Expired => "expired",
                    SecretStatus::Delivered => "already_delivered",
                    SecretStatus::Cancelled => "cancelled",
                };
                return Err(SecretStoreError::Gone(why));
            }
        }

        let allowed: HashSet<&str> = rec.view.vars.iter().map(|v| v.name.as_str()).collect();
        let provided: HashSet<&str> = provided_var_names.iter().map(String::as_str).collect();
        for name in &provided {
            if !allowed.contains(name) {
                return Err(SecretStoreError::Invalid(format!(
                    "unexpected variable {name:?} not requested by this card"
                )));
            }
        }
        for spec in &rec.view.vars {
            if !spec.optional && !provided.contains(spec.name.as_str()) {
                return Err(SecretStoreError::Invalid(format!(
                    "missing required variable {:?}",
                    spec.name
                )));
            }
        }
        if provided.is_empty() {
            return Err(SecretStoreError::Invalid(
                "at least one variable value must be provided".into(),
            ));
        }

        rec.phase = Phase::Delivering;
        Ok(rec.view.clone())
    }

    /// Completes a claimed delivery and notifies the waiting tool with metadata only.
    pub fn complete_fulfill(
        &self,
        request_id: &str,
        vars_delivered: Vec<String>,
        target_summary_str: String,
    ) -> SecretResolution {
        let now = self.clock.now();
        let mut map = self.lock();
        let resolution = SecretResolution {
            status: SecretStatus::Delivered,
            request_id: request_id.to_string(),
            vars_delivered,
            target_summary: target_summary_str,
        };
        if let Some(rec) = map.get_mut(request_id) {
            let _ = rec.tx.send(Some(resolution.clone()));
            rec.phase = Phase::Resolved(resolution.clone(), now);
        }
        resolution
    }

    /// Reverts a claimed delivery back to `Pending` (or `Expired` if TTL lapsed) when host RPC fails.
    pub fn abort_fulfill(&self, request_id: &str) {
        let now = self.clock.now();
        let mut map = self.lock();
        if let Some(rec) = map.get_mut(request_id)
            && matches!(rec.phase, Phase::Delivering)
        {
            if now >= rec.view.expires_at {
                let res = SecretResolution {
                    status: SecretStatus::Expired,
                    request_id: rec.view.request_id.clone(),
                    vars_delivered: Vec::new(),
                    target_summary: target_summary(
                        &rec.view.host,
                        &rec.view.cwd,
                        &rec.view.env_file,
                    ),
                };
                let _ = rec.tx.send(Some(res.clone()));
                rec.phase = Phase::Resolved(res, now);
            } else {
                rec.phase = Phase::Pending;
            }
        }
    }

    /// Cancels an active pending request. Returns `Gone` if already used or expired.
    pub fn cancel(&self, request_id: &str) -> Result<SecretResolution, SecretStoreError> {
        let now = self.clock.now();
        let mut map = self.lock();
        Self::sweep_locked(&mut map, now);

        let rec = map.get_mut(request_id).ok_or(SecretStoreError::NotFound)?;
        match &rec.phase {
            Phase::Pending => {}
            Phase::Delivering => return Err(SecretStoreError::Gone("already_in_progress")),
            Phase::Resolved(res, _) => {
                let why = match res.status {
                    SecretStatus::Expired => "expired",
                    SecretStatus::Delivered => "already_delivered",
                    SecretStatus::Cancelled => "cancelled",
                };
                return Err(SecretStoreError::Gone(why));
            }
        }

        let res = SecretResolution {
            status: SecretStatus::Cancelled,
            request_id: rec.view.request_id.clone(),
            vars_delivered: Vec::new(),
            target_summary: target_summary(&rec.view.host, &rec.view.cwd, &rec.view.env_file),
        };
        let _ = rec.tx.send(Some(res.clone()));
        rec.phase = Phase::Resolved(res.clone(), now);
        Ok(res)
    }

    /// Marks an open request as expired if it is still pending (called when the tool's wait times out).
    pub fn expire_if_pending(&self, request_id: &str) -> Option<SecretResolution> {
        let now = self.clock.now();
        let mut map = self.lock();
        let rec = map.get_mut(request_id)?;
        match &rec.phase {
            Phase::Pending => {
                let res = SecretResolution {
                    status: SecretStatus::Expired,
                    request_id: rec.view.request_id.clone(),
                    vars_delivered: Vec::new(),
                    target_summary: target_summary(
                        &rec.view.host,
                        &rec.view.cwd,
                        &rec.view.env_file,
                    ),
                };
                let _ = rec.tx.send(Some(res.clone()));
                rec.phase = Phase::Resolved(res.clone(), now);
                Some(res)
            }
            Phase::Resolved(res, _) => Some(res.clone()),
            Phase::Delivering => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicI64, Ordering};

    struct FakeClock(AtomicI64);

    impl FakeClock {
        fn new(ts: i64) -> Self {
            Self(AtomicI64::new(ts))
        }
        fn advance(&self, secs: i64) {
            self.0.fetch_add(secs, Ordering::SeqCst);
        }
    }

    impl Clock for FakeClock {
        fn now(&self) -> DateTime<Utc> {
            DateTime::from_timestamp(self.0.load(Ordering::SeqCst), 0).unwrap()
        }
    }

    fn sample_req() -> SecretRequestCreate {
        SecretRequestCreate {
            thread_id: Some("t1".into()),
            host: "laptop".into(),
            target_kind: "repo_env".into(),
            cwd: "/srv/work/app".into(),
            env_file: DEFAULT_ENV_FILE.into(),
            vars: vec![
                SecretVarSpec {
                    name: "STRIPE_KEY".into(),
                    label: Some("Stripe API Key".into()),
                    optional: false,
                },
                SecretVarSpec {
                    name: "WEBHOOK_SECRET".into(),
                    label: None,
                    optional: true,
                },
            ],
            reason: "Needed for local dev server".into(),
            ttl_secs: 60,
            ..Default::default()
        }
    }

    #[test]
    fn single_use_enforcement_and_resolution_notification() {
        let clock = Arc::new(FakeClock::new(1_700_000_000));
        let store = SecretRequestStore::with_clock(clock);
        let (view, rx) = store.create(sample_req()).unwrap();
        assert_eq!(store.list_pending().len(), 1);

        // Missing required var is rejected.
        assert!(matches!(
            store.begin_fulfill(&view.request_id, &["WEBHOOK_SECRET".into()]),
            Err(SecretStoreError::Invalid(_))
        ));

        // Claiming once succeeds; second claim gets Gone.
        store
            .begin_fulfill(&view.request_id, &["STRIPE_KEY".into()])
            .unwrap();
        assert!(matches!(
            store.begin_fulfill(&view.request_id, &["STRIPE_KEY".into()]),
            Err(SecretStoreError::Gone(_))
        ));

        let res = store.complete_fulfill(
            &view.request_id,
            vec!["STRIPE_KEY".into()],
            "laptop:app/.env.local".into(),
        );
        assert_eq!(res.status, SecretStatus::Delivered);
        assert_eq!(rx.borrow().as_ref(), Some(&res));

        // Subsequent fulfill or cancel returns Gone.
        assert!(matches!(
            store.begin_fulfill(&view.request_id, &["STRIPE_KEY".into()]),
            Err(SecretStoreError::Gone("already_delivered"))
        ));
        assert!(matches!(
            store.cancel(&view.request_id),
            Err(SecretStoreError::Gone("already_delivered"))
        ));
    }

    #[test]
    fn ttl_expiry_returns_gone() {
        let clock = Arc::new(FakeClock::new(1_700_000_000));
        let store = SecretRequestStore::with_clock(clock.clone());
        let (view, rx) = store.create(sample_req()).unwrap();

        clock.advance(61);
        assert!(store.list_pending().is_empty());
        assert_eq!(
            rx.borrow().as_ref().map(|r| r.status),
            Some(SecretStatus::Expired)
        );
        assert!(matches!(
            store.begin_fulfill(&view.request_id, &["STRIPE_KEY".into()]),
            Err(SecretStoreError::Gone("expired"))
        ));
        assert!(matches!(
            store.cancel(&view.request_id),
            Err(SecretStoreError::Gone("expired"))
        ));
    }

    fn req_of(kind: &str) -> SecretRequestCreate {
        SecretRequestCreate {
            target_kind: kind.into(),
            cwd: String::new(),
            ..sample_req()
        }
    }

    #[test]
    fn new_target_kinds_check_their_own_fields() {
        let store = SecretRequestStore::default();

        let mut keychain = req_of(TARGET_HOST_KEYCHAIN);
        keychain.service_name = Some("demo-app".into());
        keychain.environment = Some("production".into());
        let (view, _) = store.create(keychain).unwrap();
        assert_eq!(view.env_file, "keychain:demo-app:production");
        assert_eq!(
            target_summary(&view.host, &view.cwd, &view.env_file),
            "laptop:keychain:demo-app:production"
        );

        let mut helper = req_of(TARGET_HELPER_ENV);
        assert!(
            store.create(helper.clone()).is_err(),
            "helper_env needs session_id"
        );
        helper.session_id = Some("helper-1".into());
        assert_eq!(store.create(helper).unwrap().0.env_file, "helper:helper-1");

        let mut vercel = req_of(TARGET_VERCEL_ENV);
        vercel.cwd = "/srv/work/app".into();
        assert!(
            store.create(vercel.clone()).is_err(),
            "vercel_env needs an environment"
        );
        vercel.environment = Some("preview".into());
        assert_eq!(
            store.create(vercel.clone()).unwrap().0.env_file,
            "vercel:preview"
        );
        vercel.cwd.clear();
        assert!(store.create(vercel).is_err(), "vercel_env needs cwd");

        let mut convex = req_of(TARGET_CONVEX_ENV);
        convex.cwd = "/srv/work/app".into();
        convex.environment = Some("preview".into());
        assert!(
            store.create(convex.clone()).is_err(),
            "convex_env has no preview"
        );
        convex.environment = Some("production".into());
        assert_eq!(
            store.create(convex).unwrap().0.env_file,
            "convex:production"
        );

        let mut bad = req_of(TARGET_HOST_KEYCHAIN);
        bad.service_name = Some("../x".into());
        assert!(store.create(bad).is_err());
        assert!(store.create(req_of("ssh_key")).is_err());
    }
}
