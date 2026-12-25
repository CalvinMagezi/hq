//! Website logins in the Lockbox, for the two tools that sign in: `browser` (the owner's Chrome) and
//! `e2e` (a test browser). Both hand a login to the computer that types it, for one call or one test.

use anyhow::Result;
use hq_lockbox::{Access, Kind, Meta, Opened, Who, field};
use serde_json::{Map, Value, json};
use url::Url;

pub(crate) fn find(name: &str) -> Option<Meta> {
    hq_lockbox::installed()
        .ok()?
        .meta(name)
        .ok()
        .filter(|m| m.kind == Kind::WebsiteLogin)
}

/// The logins a model may name, without a value or whose account it is. One that is switched off is
/// listed only for the site asked about, so that HQ can say it is there.
pub(crate) fn list(site: &str) -> Vec<Value> {
    let Ok(lockbox) = hq_lockbox::installed() else {
        return Vec::new();
    };
    let site = Url::parse(site).ok();
    lockbox
        .list()
        .into_iter()
        .filter(|m| m.kind == Kind::WebsiteLogin)
        .filter(|m| match &site {
            Some(url) => m.allows(url),
            None => m.on,
        })
        .map(|m| {
            json!({
                "name": m.name,
                "label": m.label,
                "origins": m.origins,
                "fields": [field::USERNAME, field::PASSWORD],
                "on": m.on,
            })
        })
        .collect()
}

/// Why a test that names these logins could not sign in at one of `origins`, said before the owner is
/// asked. `only_here`: a login that is not in the Lockbox will not do.
pub(crate) fn trouble(names: &[String], origins: &[String], only_here: bool) -> Option<String> {
    let lockbox = match hq_lockbox::installed() {
        Ok(lockbox) => lockbox,
        Err(e) => return (only_here && !names.is_empty()).then(|| e.to_string()),
    };
    let urls: Vec<Url> = origins.iter().filter_map(|o| Url::parse(o).ok()).collect();
    for name in names {
        let Some(meta) = find(name) else {
            if only_here {
                return Some(format!(
                    "there is no login named {name:?} in the Lockbox: `logins` with the target lists the ones for a site, and the owner adds one in Settings, Lockbox"
                ));
            }
            continue;
        };
        if let Some(why) = lockbox.trouble() {
            return Some(why);
        }
        if !meta.on {
            return Some(hq_lockbox::LockboxError::Off(meta.name).to_string());
        }
        if !urls.iter().any(|u| meta.allows(u)) {
            return Some(format!(
                "{name:?} is for {}, which is not among this test's addresses",
                meta.origins.join(", ")
            ));
        }
    }
    None
}

/// The logins of `names` that are in the Lockbox, for a computer's host to type at one of `origins`
/// (`hq_host::browser_policy::LENT_LOGINS`). The caller has the owner's yes. One that is not here is
/// left out: that computer may have it.
pub(crate) fn lend(
    names: impl IntoIterator<Item = String>,
    origins: &[String],
) -> Result<Map<String, Value>> {
    lend_with(names, origins, |meta, what| {
        Ok(hq_lockbox::installed()?.open(&meta.name, &Who::Hq, Access::Change, what)?)
    })
}

/// [`lend`] with the caller's own way of opening a login.
pub(crate) fn lend_with(
    names: impl IntoIterator<Item = String>,
    origins: &[String],
    open: impl Fn(&Meta, &str) -> Result<Opened>,
) -> Result<Map<String, Value>> {
    let mut out = Map::new();
    for name in names {
        let Some(meta) = find(&name) else {
            continue;
        };
        let urls: Vec<Url> = origins.iter().filter_map(|o| Url::parse(o).ok()).collect();
        let place = |m: &Meta| -> Result<Url> {
            if let Some(url) = urls.iter().find(|u| m.allows(u)) {
                return Ok(url.clone());
            }
            if let Some(url) = urls.first() {
                m.require(url)?;
            }
            anyhow::bail!("{:?} is for another site", m.name)
        };
        let what = format!("sign in to {}", place(&meta)?.host_str().unwrap_or("?"));
        let opened = open(&meta, &what)?;
        // Again on the opened item: only there are its sites proven.
        place(&opened.meta)?;
        let value = |f: &str| opened.secret.get(f).unwrap_or_default().to_string();
        out.insert(
            name,
            json!({
                "origins": opened.meta.origins,
                "username": value(field::USERNAME),
                "password": value(field::PASSWORD),
            }),
        );
    }
    Ok(out)
}
