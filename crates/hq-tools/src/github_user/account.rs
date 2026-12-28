//! The owner's GitHub connection, kept in the Lockbox as one item: the pass GitHub gave HQ to act
//! as the owner (renewed here) and the App's own key. Switching the item off, shutting the Lockbox
//! or removing it cuts HQ off from GitHub.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use hq_lockbox::{Access, Kind, Lockbox, Meta, NewItem, Opened, Secret, SendAs, Who, field};
use serde_json::Value;
use url::Url;
use zeroize::Zeroizing;

/// The item's name. There is one GitHub account in HQ.
pub const ITEM: &str = "github";
/// The label is this and the owner's login, which is how a caller learns whose it is without
/// opening it.
const LABEL_PREFIX: &str = "GitHub, ";
/// The App's private key, base64: a value in the Lockbox is one line.
const APP_KEY: &str = "app_key";
/// Sites a real sign-in may be sent to besides the API and web addresses it was made with.
const UPLOADS: &str = "https://uploads.github.com";
/// A pass is renewed this long before GitHub ends it.
const RENEW_BEFORE_SECS: i64 = 5 * 60;
const TIMEOUT: Duration = Duration::from_secs(30);

/// Whether an item is the GitHub connection, told from its readable part alone.
pub fn is_github(meta: &Meta) -> bool {
    meta.name == ITEM && meta.kind == Kind::SignIn && meta.label.starts_with(LABEL_PREFIX)
}

/// The connection, when there is one.
pub fn item(lockbox: &Lockbox) -> Option<Meta> {
    lockbox.meta(ITEM).ok().filter(is_github)
}

/// Whose account it is.
pub fn login(meta: &Meta) -> &str {
    meta.label.strip_prefix(LABEL_PREFIX).unwrap_or_default()
}

/// What GitHub returns for a sign-in or a renewal. No `Debug`: it is all secret.
pub(crate) struct Tokens {
    access: Zeroizing<String>,
    refresh: Option<Zeroizing<String>>,
    /// Seconds the access pass lasts; none when the App's passes do not end.
    expires_in: Option<i64>,
}

impl Tokens {
    pub(crate) fn access(&self) -> &str {
        &self.access
    }

    fn put(&self, secret: &mut Secret, now: i64) -> hq_lockbox::Result<()> {
        secret.set(field::ACCESS_TOKEN, self.access.clone())?;
        if let Some(refresh) = &self.refresh {
            secret.set(field::REFRESH_TOKEN, refresh.clone())?;
        }
        let until = self.expires_in.map_or(0, |s| now.saturating_add(s));
        secret.set(field::EXPIRES_AT, until.to_string())
    }
}

/// GitHub answers a refused sign-in with 200 and an `error` word. The word is safe to show; the
/// rest of the answer is not.
fn parse_tokens(text: &str) -> Result<Tokens> {
    let answer: Value = serde_json::from_str(text)
        .map_err(|_| anyhow::anyhow!("GitHub's answer was not understood"))?;
    if let Some(code) = answer.get("error").and_then(Value::as_str) {
        let code: String = code
            .chars()
            .filter(|c| c.is_ascii_lowercase() || *c == '_')
            .take(60)
            .collect();
        return Err(Refused(code).into());
    }
    let text = |k: &str| {
        answer
            .get(k)
            .and_then(Value::as_str)
            .filter(|v| !v.is_empty())
            .map(|v| Zeroizing::new(v.to_string()))
    };
    Ok(Tokens {
        access: text(field::ACCESS_TOKEN).context("GitHub gave no pass")?,
        refresh: text(field::REFRESH_TOKEN),
        expires_in: answer.get("expires_in").and_then(Value::as_i64),
    })
}

/// GitHub said no, by its own short code.
#[derive(Debug, thiserror::Error)]
#[error("GitHub refused the sign-in ({0}). Sign in again in Settings, Lockbox.")]
pub struct Refused(pub String);

/// One form to GitHub's sign-in address.
pub(crate) async fn ask(url: &Url, form: &[(&str, &str)]) -> Result<Tokens> {
    let http = super::http::pinned_client(TIMEOUT)?;
    let resp = http
        .post(url.clone())
        .header("Accept", "application/json")
        .form(form)
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("GitHub could not be reached: {}", e.without_url()))?;
    let status = resp.status();
    let text = Zeroizing::new(resp.text().await.unwrap_or_default());
    if !status.is_success() {
        bail!("GitHub refused the sign-in ({})", status.as_u16());
    }
    parse_tokens(&text)
}

/// A finished sign-in, ready to be kept.
pub(crate) struct SignedIn<'a> {
    pub login: &'a str,
    pub client_id: &'a str,
    pub client_secret: &'a str,
    pub app_key: &'a str,
    pub tokens: &'a Tokens,
    /// The API and sign-in addresses it was made with, the only places it is sent.
    pub api_base: &'a str,
    pub web_base: &'a str,
    pub token_url: &'a Url,
}

/// Puts the connection in the Lockbox, over an earlier one of the owner's.
pub(crate) fn keep(lockbox: &Lockbox, made: &SignedIn<'_>) -> Result<()> {
    let replace = match lockbox.meta(ITEM) {
        Ok(meta) if !is_github(&meta) => bail!(
            "the Lockbox has something else called {ITEM:?}. Remove it or rename it, then connect \
             GitHub again."
        ),
        there => there.is_ok(),
    };
    let mut secret = Secret::new()
        .with(field::USERNAME, made.login.to_string())?
        .with(field::CLIENT_ID, made.client_id.to_string())?
        .with(field::CLIENT_SECRET, made.client_secret.to_string())?
        .with(field::TOKEN_URL, made.token_url.to_string())?
        .with(APP_KEY, STANDARD.encode(made.app_key))?;
    made.tokens.put(&mut secret, lockbox.now())?;
    let origin = |base: &str| base.trim_end_matches('/').to_string();
    let mut origins = vec![origin(made.api_base), origin(made.web_base)];
    if origins[0] == "https://api.github.com" {
        origins.push(UPLOADS.to_string());
    }
    let item = NewItem {
        name: ITEM.to_string(),
        label: format!("{LABEL_PREFIX}{}", made.login),
        kind: Kind::SignIn,
        origins,
        send_as: SendAs::Bearer,
        on: true,
    };
    lockbox.put(&item, &secret, replace)?;
    Ok(())
}

/// Takes the connection out. True when there was one.
pub fn forget(lockbox: &Lockbox) -> Result<bool> {
    if item(lockbox).is_none() {
        return Ok(false);
    }
    lockbox.remove(ITEM)?;
    Ok(true)
}

fn value<'a>(opened: &'a Opened, name: &str) -> Result<&'a str> {
    opened
        .secret
        .get(name)
        .context("the GitHub connection is incomplete; sign in again in Settings, Lockbox")
}

/// The App's private key, for HQ's own short-lived repository passes.
pub(crate) fn app_key(lockbox: &Lockbox) -> Result<String> {
    let opened = lockbox.open(ITEM, &Who::Hq, Access::Read, "sign as your GitHub App")?;
    let bytes = STANDARD
        .decode(value(&opened, APP_KEY)?)
        .ok()
        .context("the GitHub App key is damaged; sign in again in Settings, Lockbox")?;
    String::from_utf8(bytes).context("the GitHub App key is damaged")
}

/// The client secret of the connected App, to sign in again with it.
pub(crate) fn client_secret(lockbox: &Lockbox) -> Result<Zeroizing<String>> {
    let opened = lockbox.open(ITEM, &Who::Owner, Access::Change, "sign in again")?;
    Ok(Zeroizing::new(
        value(&opened, field::CLIENT_SECRET)?.to_string(),
    ))
}

fn is_ending(opened: &Opened, now: i64) -> bool {
    let until: i64 = opened
        .secret
        .get(field::EXPIRES_AT)
        .and_then(|t| t.parse().ok())
        .unwrap_or(0);
    until != 0 && until - RENEW_BEFORE_SECS <= now
}

/// The pass of an opened connection, renewed first when it is about to end. GitHub ends the whole
/// sign-in if an old renewal word comes back, so two programs never renew at once.
pub async fn pass(lockbox: &Arc<Lockbox>, opened: Opened) -> Result<Zeroizing<String>> {
    let access = |o: &Opened| value(o, field::ACCESS_TOKEN).map(|t| Zeroizing::new(t.to_string()));
    if !is_ending(&opened, lockbox.now()) {
        return access(&opened);
    }
    let waiting = lockbox.clone();
    let _held = tokio::task::spawn_blocking(move || waiting.hold_renewal()).await??;
    // Another program may have renewed it while this one waited.
    let now = lockbox.open(ITEM, &Who::Hq, Access::Change, "renew the sign-in")?;
    if !is_ending(&now, lockbox.now()) {
        return access(&now);
    }
    let url = Url::parse(value(&now, field::TOKEN_URL)?)?;
    now.meta.require(&url)?;
    let form = [
        ("grant_type", "refresh_token"),
        ("refresh_token", value(&now, field::REFRESH_TOKEN)?),
        ("client_id", value(&now, field::CLIENT_ID)?),
        ("client_secret", value(&now, field::CLIENT_SECRET)?),
    ];
    let tokens = ask(&url, &form).await?;
    let at = lockbox.now();
    lockbox.renew(ITEM, |secret| tokens.put(secret, at))?;
    Ok(tokens.access.clone())
}

/// HQ's own use of the connection, for reads it makes itself. `None` when there is none.
pub async fn own_pass(lockbox: &Arc<Lockbox>, what: &str) -> Result<Option<Zeroizing<String>>> {
    if item(lockbox).is_none() {
        return Ok(None);
    }
    let opened = lockbox.open(ITEM, &Who::Hq, Access::Read, what)?;
    Ok(Some(pass(lockbox, opened).await?))
}

#[cfg(test)]
#[path = "account_tests.rs"]
mod tests;
