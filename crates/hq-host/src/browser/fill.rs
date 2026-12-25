//! `fill_secret`: typing a saved login into the owner's Chrome (`docs/plans/browser-credentials.md`).
//!
//! A step carries a login's name and which field, never a value. The host opens the store only
//! after the owner's card for exactly this call was spent, checks every login in the call against
//! the site the card named before anything is read, then reads one value at a time, right before
//! the step that types it. The extension checks the frame and the form's target again and types
//! through the debugger.
//!
//! A login from HQ's Lockbox comes with the call itself ([`LENT_LOGINS`]), for that one call: it is checked
//! the same way, and nothing of it is kept here.

use super::{Fail, fail};
use crate::browser_logins::{Logins, PASSWORD, USERNAME, default_index_path, parse_origin};
use crate::browser_policy::LENT_LOGINS;
use crate::secret_targets::SecretVault;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use zeroize::{Zeroize, Zeroizing};

pub(super) const KIND: &str = "fill_secret";
const FIELDS: [&str; 2] = [USERNAME, PASSWORD];
/// This computer's saved logins, opened only when a call needs them.
pub(super) struct Store {
    pub vault: Box<dyn SecretVault>,
    pub index: PathBuf,
}

impl Store {
    pub fn system() -> Result<Self, Fail> {
        let vault = crate::secret_targets::system_vault().map_err(|e| {
            fail(
                "login_unreadable",
                format!("the saved logins cannot be opened on this computer: {e}"),
            )
        })?;
        Ok(Self {
            vault,
            index: default_index_path(&hq_core::config::HqConfig::hq_dir()),
        })
    }

    pub fn logins(&self) -> Logins<'_> {
        Logins::new(self.vault.as_ref(), self.index.clone())
    }
}

/// The logins one call may type: the ones that came with it, and this computer's own, opened only
/// when the call names one that did not.
pub(super) struct Source {
    lent: HashMap<String, Lent>,
    store: Option<Store>,
}

struct Lent {
    origins: Vec<String>,
    values: HashMap<String, Zeroizing<String>>,
}

impl Lent {
    fn read(value: &Value) -> Option<Self> {
        let origins = value["origins"].as_array()?;
        Some(Self {
            // A site this computer never types on (plain http on the network) is passed over.
            origins: Some(
                origins
                    .iter()
                    .filter_map(|o| parse_origin(o.as_str()?).ok())
                    .collect::<Vec<_>>(),
            )
            .filter(|o| !o.is_empty())?,
            values: FIELDS
                .iter()
                .map(|f| {
                    Some((
                        f.to_string(),
                        Zeroizing::new(value[f].as_str()?.to_string()),
                    ))
                })
                .collect::<Option<_>>()?,
        })
    }
}

impl Source {
    pub fn of(params: &Value, steps: &[Value], open: Open<'_>) -> Result<Self, Fail> {
        let lent: HashMap<String, Lent> = params[LENT_LOGINS]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(name, v)| Some((name.clone(), Lent::read(v)?)))
            .collect::<Option<_>>()
            .ok_or_else(|| fail("invalid_params", "a login came without its sites or values"))?;
        let own = steps
            .iter()
            .any(|s| is_secret(s) && !lent.contains_key(named(s).0));
        Ok(Self {
            store: own.then(open).transpose()?,
            lent,
        })
    }

    /// The sites `name` may be typed on, once `origin` is seen to be one of them.
    fn check_origin(&self, name: &str, origin: &str) -> Result<Vec<String>, Fail> {
        let Some(lent) = self.lent.get(name) else {
            return self
                .own()?
                .logins()
                .check_origin(name, origin)
                .map_err(store_fail);
        };
        if lent.origins.iter().any(|o| o == origin) {
            return Ok(lent.origins.clone());
        }
        Err(fail(
            "origin_not_listed",
            format!("login `{name}` is not saved for {origin}, so it is not typed there"),
        ))
    }

    fn reveal(&self, name: &str, field: &str, origin: &str) -> Result<Zeroizing<String>, Fail> {
        match self.lent.get(name) {
            Some(lent) => lent
                .values
                .get(field)
                .cloned()
                .ok_or_else(|| fail("invalid_params", "`field` is username or password")),
            None => self
                .own()?
                .logins()
                .reveal(name, field, origin)
                .map_err(store_fail),
        }
    }

    fn own(&self) -> Result<&Store, Fail> {
        self.store
            .as_ref()
            .ok_or_else(|| fail("not_found", "that login is not saved on this computer"))
    }
}

pub(super) type Open<'a> = &'a dyn Fn() -> Result<Store, Fail>;

fn store_fail(e: crate::secrets::SecretDeliverError) -> Fail {
    fail(e.code, e.message)
}

/// The step as it is kept until it is typed: `{kind, ref, secret}`, no value.
pub(super) fn clean(step: &Value, reference: Option<String>) -> Result<Value, Fail> {
    let (name, field) =
        crate::browser_policy::secret_step(step).map_err(|why| fail("invalid_params", why))?;
    let reference = reference.ok_or_else(|| fail("invalid_params", "fill_secret needs `ref`"))?;
    Ok(json!({ "kind": KIND, "ref": reference, "secret": { "name": name, "field": field } }))
}

pub(super) fn is_secret(step: &Value) -> bool {
    step["kind"] == KIND
}

fn named(step: &Value) -> (&str, &str) {
    (
        step["secret"]["name"].as_str().unwrap_or(""),
        step["secret"]["field"].as_str().unwrap_or(""),
    )
}

/// Refuses the whole call when any of its logins is not saved for `origin`, before any value is
/// read or any step sent.
pub(super) fn check_all(source: &Source, steps: &[Value], origin: &str) -> Result<(), Fail> {
    for step in steps.iter().filter(|s| is_secret(s)) {
        source.check_origin(named(step).0, origin)?;
    }
    Ok(())
}

/// The command for one `fill_secret` step, value included. The caller wipes it with [`wipe`] as
/// soon as it was sent.
pub(super) fn command(source: &Source, step: &Value, origin: &str) -> Result<Value, Fail> {
    let (name, field) = named(step);
    let allowed = source.check_origin(name, origin)?;
    let value = source.reveal(name, field, origin)?;
    super::scrub::remember(&value);
    Ok(json!({
        "kind": KIND,
        "ref": step["ref"],
        "field": field,
        "value": value.as_str(),
        "allow_origins": allowed,
    }))
}

/// Overwrites the value in a command that was sent. The copies the transport made are dropped,
/// not overwritten.
pub(super) fn wipe(sent: &mut Value) {
    if let Some(Value::String(value)) = sent.pointer_mut("/step/value") {
        value.zeroize();
    }
}

/// What the model is told about a `fill_secret` step: which login and field, and whether it
/// worked. Nothing the page wrote, and none of the page's changes that followed the typing.
pub(super) fn report(step: &Value, mut piece: Value) -> Value {
    let (name, field) = named(step);
    let ran = piece["steps"][0].clone();
    let mut entry = json!({
        "kind": KIND, "ref": step["ref"], "login": name, "field": field,
        "tier": ran["tier"], "ok": ran["ok"] == json!(true),
    });
    for key in ["code", "message"] {
        if !ran[key].is_null() {
            entry[key] = ran[key].clone();
        }
    }
    piece["steps"] = json!([entry]);
    let url = piece["diff"]["url"].clone();
    piece["diff"] =
        json!({ "url": url, "added": [], "removed": [], "dialogs": [], "popups": [], "more": 0 });
    piece
}

/// The saved logins the model may name: never a value, a length or a hint at the account.
pub(super) fn list(open: Open<'_>) -> Result<Value, Fail> {
    let store = open()?;
    let entries = store.logins().list().map_err(store_fail)?;
    let logins: Vec<Value> = entries
        .iter()
        .map(
            |e| json!({ "name": e.name, "label": e.label, "origins": e.origins, "fields": FIELDS }),
        )
        .collect();
    Ok(json!({ "logins": logins }))
}
