//! Signing in to Google with the owner's own Google Cloud client, and the short passes made from it.
//!
//! The browser comes back to HQ's loopback address (`/google/return`). A browser on another device
//! cannot reach that, so the owner may paste the address it stopped at instead: the code in it is
//! worth nothing without the verifier that never left this process. What Google gives is one item in
//! the Lockbox. A pass lasts an hour and is kept in memory only.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hq_lockbox::{Access, Kind, Lockbox, NewItem, Secret, SendAs, Who};
use ring::rand::{SecureRandom, SystemRandom};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use url::Url;
use zeroize::Zeroizing;

/// What the item is called when the owner has one Google account in HQ.
pub const DEFAULT_ITEM: &str = "google";
pub const RETURN_PATH: &str = "/google/return";

const AUTH_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
/// Every place a Google sign-in goes: Google's token service and the services HQ speaks to.
const SITES: &[&str] = &[
    "oauth2.googleapis.com",
    "www.googleapis.com",
    "gmail.googleapis.com",
    "docs.googleapis.com",
    "sheets.googleapis.com",
    "slides.googleapis.com",
    "tasks.googleapis.com",
    "people.googleapis.com",
];

const FLOW_TTL: Duration = Duration::from_secs(20 * 60);
const MAX_FLOWS: usize = 8;
const RANDOM_BYTES: usize = 32;
const TIMEOUT: Duration = Duration::from_secs(30);
/// A pass is renewed this long before Google ends it.
const RENEW_BEFORE: Duration = Duration::from_secs(120);
const MAX_PASTE: usize = 4_000;

mod part {
    pub const CLIENT_ID: &str = "client_id";
    pub const CLIENT_SECRET: &str = "client_secret";
    pub const REFRESH: &str = "refresh_token";
    pub const SCOPES: &str = "scopes";
}

/// How much of the account the owner lets HQ reach.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reach {
    /// Read Drive, mail, calendar, contacts and tasks.
    Read,
    /// The same, and save: files HQ makes itself, events, tasks and mail drafts.
    ReadAndSave,
}

impl Reach {
    fn scopes(self) -> String {
        const READ: &[&str] = &[
            "drive.readonly",
            "gmail.readonly",
            "calendar.readonly",
            "contacts.readonly",
            "tasks.readonly",
        ];
        // `drive.file` reaches only the files HQ made, so an edit can never touch another one.
        const SAVE: &[&str] = &["drive.file", "gmail.compose", "calendar.events", "tasks"];
        let more = if self == Self::Read { &[][..] } else { SAVE };
        let mut out = vec!["openid".to_string(), "email".to_string()];
        out.extend(
            READ.iter()
                .chain(more)
                .map(|s| format!("https://www.googleapis.com/auth/{s}")),
        );
        out.join(" ")
    }
}

/// The owner's own client, as Google Cloud shows it once ("Desktop app").
pub struct Client {
    pub id: String,
    pub secret: Zeroizing<String>,
}

impl Client {
    /// From the two values, or from the file Google offers to download, pasted whole as the id.
    pub fn from_typed(id: &str, secret: &str) -> Result<Self> {
        let (id, secret) = (id.trim(), secret.trim());
        if id.starts_with('{') {
            // The parser's own error could quote the secret.
            let file: Value = serde_json::from_str(id)
                .map_err(|_| anyhow::anyhow!("that is not the file Google offers to download"))?;
            let inner = file.get("installed").context(
                "that file is for another kind of client: in Google Cloud choose \"Desktop app\"",
            )?;
            let text = |k: &str| inner.get(k).and_then(Value::as_str).unwrap_or_default();
            return Self::from_typed(text(part::CLIENT_ID), text(part::CLIENT_SECRET));
        }
        if !id.ends_with(".apps.googleusercontent.com") || id.contains(char::is_whitespace) {
            bail!("a Google client ID ends with .apps.googleusercontent.com");
        }
        if secret.is_empty() {
            bail!("the client secret is empty");
        }
        Ok(Self {
            id: id.to_string(),
            secret: Zeroizing::new(secret.to_string()),
        })
    }

    /// The client of a sign-in that is already in the Lockbox, to sign in again.
    pub fn of_item(lockbox: &Lockbox, item: &str) -> Result<Self> {
        let opened = lockbox.open(item, &Who::Owner, Access::Change, "sign in again")?;
        let get = |k| opened.secret.get(k).context("that is not a Google sign-in");
        Ok(Self {
            id: get(part::CLIENT_ID)?.to_string(),
            secret: Zeroizing::new(get(part::CLIENT_SECRET)?.to_string()),
        })
    }
}

struct Pending {
    client: Client,
    item: String,
    verifier: Zeroizing<String>,
    redirect: String,
    born: Instant,
}

/// Sign-ins the owner began and Google has not answered. Each works once.
#[derive(Default)]
pub struct Flows(Mutex<HashMap<String, Pending>>);

fn random() -> String {
    let mut bytes = Zeroizing::new([0u8; RANDOM_BYTES]);
    SystemRandom::new()
        .fill(&mut *bytes)
        .expect("the system random source failed");
    URL_SAFE_NO_PAD.encode(*bytes)
}

impl Flows {
    /// The address to open. Owner paths only. `base` is this HQ's loopback address.
    pub fn begin(&self, client: Client, item: &str, reach: Reach, base: &str) -> Result<String> {
        hq_lockbox::check_name(item)?;
        let (state, verifier) = (random(), Zeroizing::new(random()));
        let redirect = format!("{base}{RETURN_PATH}");
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let url = Url::parse_with_params(
            AUTH_URL,
            &[
                ("client_id", client.id.as_str()),
                ("redirect_uri", &redirect),
                ("response_type", "code"),
                ("scope", &reach.scopes()),
                ("state", &state),
                ("code_challenge", &challenge),
                ("code_challenge_method", "S256"),
                ("access_type", "offline"),
                // Without it Google gives no lasting sign-in to a client that had one before.
                ("prompt", "consent"),
            ],
        )?;
        let mut flows = self.0.lock().unwrap_or_else(|e| e.into_inner());
        flows.retain(|_, p| p.born.elapsed() < FLOW_TTL);
        if flows.len() >= MAX_FLOWS {
            flows.clear();
        }
        flows.insert(
            state,
            Pending {
                client,
                item: item.to_string(),
                verifier,
                redirect,
                born: Instant::now(),
            },
        );
        Ok(url.into())
    }

    fn take(&self, state: &str) -> Option<Pending> {
        let mut flows = self.0.lock().unwrap_or_else(|e| e.into_inner());
        flows.remove(state).filter(|p| p.born.elapsed() < FLOW_TTL)
    }

    /// Google's answer, from the browser. Returns the account that is now signed in.
    pub async fn finish(&self, lockbox: &Lockbox, state: &str, code: &str) -> Result<String> {
        let pending = self
            .take(state)
            .context("This sign-in was not started here, or has expired. Start it again.")?;
        if code.is_empty() {
            bail!("Google did not let HQ in. Start again when you want to.");
        }
        let form = [
            ("grant_type", "authorization_code"),
            ("code", code),
            ("client_id", &pending.client.id),
            ("client_secret", &pending.client.secret),
            ("code_verifier", &pending.verifier),
            ("redirect_uri", &pending.redirect),
        ];
        let answer = ask_google(TOKEN_URL, &form).await?;
        keep(lockbox, &pending, &answer)
    }

    /// The same from the address the owner copied out of a browser on another device.
    pub async fn finish_pasted(&self, lockbox: &Lockbox, address: &str) -> Result<String> {
        let (state, code) = read_address(address)?;
        self.finish(lockbox, &state, &code).await
    }
}

fn read_address(address: &str) -> Result<(String, String)> {
    let bad = "Copy the whole address the browser stopped at. It starts with http://127.0.0.1";
    if address.len() > MAX_PASTE {
        bail!(bad);
    }
    let url = Url::parse(address.trim()).map_err(|_| anyhow::anyhow!(bad))?;
    let get = |k: &str| {
        url.query_pairs()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.into_owned())
    };
    let state = get("state").context(bad)?;
    Ok((state, get("code").unwrap_or_default()))
}

/// Google's answer to one form. Its error code is safe to show; the rest of the answer is not.
async fn ask_google(url: &str, form: &[(&str, &str)]) -> Result<Zeroizing<String>> {
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(TIMEOUT)
        .build()?;
    let resp = http
        .post(url)
        .form(form)
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("Google could not be reached: {}", e.without_url()))?;
    let ok = resp.status().is_success();
    let text = Zeroizing::new(resp.text().await.unwrap_or_default());
    if ok {
        return Ok(text);
    }
    let code = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|v| v.get("error")?.as_str().map(str::to_string))
        .filter(|c| c.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'))
        .unwrap_or_else(|| "no reason given".into());
    Err(Refused(code).into())
}

/// Google said no, by its own short code.
#[derive(Debug, thiserror::Error)]
#[error("{}", refused_words(.0))]
pub struct Refused(pub String);

fn refused_words(code: &str) -> String {
    match code {
        "invalid_grant" => "Google ended this sign-in. The owner signs in again in Settings, \
            Lockbox. When it happens every week, the Google Cloud project is still in \"Testing\": \
            set it to \"In production\"."
            .into(),
        "invalid_client" | "unauthorized_client" => {
            "Google does not know this client ID and secret.".into()
        }
        other => format!("Google refused the sign-in ({other})."),
    }
}

/// Who signed in, read from the ID token. It came straight from Google over TLS, so its signature
/// adds nothing here.
fn account(id_token: &str) -> Option<String> {
    let body = id_token.split('.').nth(1)?;
    let claims: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(body).ok()?).ok()?;
    claims.get("email")?.as_str().map(str::to_string)
}

fn keep(lockbox: &Lockbox, pending: &Pending, answer: &str) -> Result<String> {
    let answer: Value = serde_json::from_str(answer)
        .map_err(|_| anyhow::anyhow!("Google's answer was not understood"))?;
    let text = |k: &str| answer.get(k).and_then(Value::as_str);
    let refresh = text("refresh_token").context(
        "Google gave no lasting sign-in. Start again, and allow everything HQ asks for.",
    )?;
    let who = text("id_token")
        .and_then(account)
        .unwrap_or_else(|| "Google".into());
    let secret = Secret::new()
        .with(part::CLIENT_ID, pending.client.id.clone())?
        .with(part::CLIENT_SECRET, pending.client.secret.clone())?
        .with(part::REFRESH, refresh.to_string())?
        .with(part::SCOPES, text("scope").unwrap_or_default().to_string())?;
    let item = NewItem {
        name: pending.item.clone(),
        label: format!("Google, {who}"),
        kind: Kind::SignIn,
        origins: SITES.iter().map(|s| s.to_string()).collect(),
        send_as: SendAs::Bearer,
        on: true,
    };
    // Signing in again replaces the sign-in; a key of the same name is the owner's to remove first.
    let replace = match lockbox.meta(&item.name) {
        Ok(m) if m.kind != Kind::SignIn => bail!(
            "the Lockbox has something else called {:?}; choose another name",
            m.name
        ),
        there => there.is_ok(),
    };
    lockbox.put(&item, &secret, replace)?;
    passes().remove(&item.name);
    Ok(who)
}

struct Pass {
    /// The item as it was when the pass was made: a new sign-in never uses an old pass.
    of: i64,
    token: Zeroizing<String>,
    until: Instant,
}

static PASSES: Mutex<Option<HashMap<String, Pass>>> = Mutex::new(None);

struct Passes(std::sync::MutexGuard<'static, Option<HashMap<String, Pass>>>);

fn passes() -> Passes {
    Passes(PASSES.lock().unwrap_or_else(|e| e.into_inner()))
}

impl Passes {
    fn get(&mut self, item: &str, of: i64) -> Option<Zeroizing<String>> {
        let pass = self.0.as_ref()?.get(item)?;
        (pass.of == of && pass.until > Instant::now()).then(|| pass.token.clone())
    }
    fn set(&mut self, item: &str, pass: Pass) {
        self.0
            .get_or_insert_default()
            .insert(item.to_string(), pass);
    }
    fn remove(&mut self, item: &str) {
        if let Some(all) = self.0.as_mut() {
            all.remove(item);
        }
    }
}

/// A pass for one call: what may be done with it and where it may go.
pub struct Signed {
    pub meta: hq_lockbox::Meta,
    pub token: Zeroizing<String>,
    scopes: String,
}

impl Signed {
    /// Whether edits reach only the files HQ made. False for a sign-in with a wider hold on Drive.
    pub fn edits_only_its_own_files(&self) -> bool {
        !self.scopes.split(' ').any(|s| {
            matches!(
                s.rsplit('/').next(),
                Some("drive" | "documents" | "spreadsheets" | "presentations")
            )
        })
    }
}

/// A pass for one use of an opened sign-in: the one in memory while it is good, else a new one.
pub async fn pass(opened: &hq_lockbox::Opened) -> Result<Signed> {
    let item = opened.meta.name.as_str();
    let signed = |token| Signed {
        meta: opened.meta.clone(),
        token,
        scopes: opened.secret.get(part::SCOPES).unwrap_or("").to_string(),
    };
    if let Some(token) = passes().get(item, opened.meta.updated_at) {
        return Ok(signed(token));
    }
    let NewPass { token, secs, .. } = new_pass(opened, None).await?;
    let lasts = Duration::from_secs(secs).saturating_sub(RENEW_BEFORE);
    passes().set(
        item,
        Pass {
            of: opened.meta.updated_at,
            token: token.clone(),
            until: Instant::now() + lasts,
        },
    );
    Ok(signed(token))
}

struct NewPass {
    token: Zeroizing<String>,
    secs: u64,
    /// What Google says it may do.
    scopes: String,
}

/// Asks Google for a pass. `only`: the few permissions it may carry, all of which the sign-in has.
async fn new_pass(opened: &hq_lockbox::Opened, only: Option<&str>) -> Result<NewPass> {
    let get = |k| opened.secret.get(k).context("that is not a Google sign-in");
    let refresh = get(part::REFRESH)?;
    opened.meta.require(&Url::parse(TOKEN_URL)?)?;
    let mut form = vec![
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh),
        ("client_id", get(part::CLIENT_ID)?),
        ("client_secret", get(part::CLIENT_SECRET)?),
    ];
    form.extend(only.map(|s| ("scope", s)));
    let answer = ask_google(TOKEN_URL, &form).await?;
    let answer: Value = serde_json::from_str(&answer)
        .map_err(|_| anyhow::anyhow!("Google's answer was not understood"))?;
    let token = answer
        .get("access_token")
        .and_then(Value::as_str)
        .map(|t| Zeroizing::new(t.to_string()))
        .context("Google gave no pass")?;
    let secs = answer
        .get("expires_in")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let scopes = answer.get("scope").and_then(Value::as_str).unwrap_or("");
    Ok(NewPass {
        token,
        secs,
        scopes: scopes.to_string(),
    })
}

/// A pass that leaves HQ, for one program on one of the owner's devices (`hq lockbox run`): it can
/// only look, whatever the sign-in can do, and Google ends it within the hour. Never kept.
pub async fn looking_pass(opened: &hq_lockbox::Opened) -> Result<(Zeroizing<String>, u64)> {
    let only = looking_scopes(opened.secret.get(part::SCOPES).unwrap_or(""))?;
    let new = new_pass(opened, Some(&only)).await?;
    if !only_looks(&new.scopes) {
        bail!("Google gave a pass that can do more than look, so it was not used");
    }
    Ok((new.token, new.secs))
}

fn looking_scopes(granted: &str) -> Result<String> {
    let only: Vec<&str> = granted
        .split_whitespace()
        .filter(|s| s.ends_with(".readonly"))
        .collect();
    if only.is_empty() {
        bail!("this sign-in has no permission that only looks: sign in again in Settings, Lockbox");
    }
    Ok(only.join(" "))
}

fn only_looks(scopes: &str) -> bool {
    !scopes.trim().is_empty() && scopes.split_whitespace().all(|s| s.ends_with(".readonly"))
}

/// Drops a pass Google no longer takes.
pub fn forget_pass(item: &str) {
    passes().remove(item);
}

/// The Google sign-ins in the Lockbox, by item name.
pub fn accounts(lockbox: &Lockbox) -> Vec<Value> {
    lockbox
        .list()
        .iter()
        .filter(|m| is_google(m))
        .map(|m| json!({"account": m.name, "label": m.label, "on": m.on}))
        .collect()
}

pub fn is_google(meta: &hq_lockbox::Meta) -> bool {
    meta.kind == Kind::SignIn && Url::parse(TOKEN_URL).is_ok_and(|u| meta.allows(&u))
}

#[cfg(test)]
pub(super) fn seed_pass(item: &str, of: i64, token: &str) {
    passes().set(
        item,
        Pass {
            of,
            token: Zeroizing::new(token.into()),
            until: Instant::now() + Duration::from_secs(600),
        },
    );
}

#[cfg(test)]
#[path = "sign_in_tests.rs"]
mod tests;
