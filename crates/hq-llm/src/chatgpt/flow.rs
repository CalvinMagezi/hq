//! The sign-in itself: an authorization code with PKCE, returned to `127.0.0.1`.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rand::RngCore;
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::store::{self, Account, Tokens};
use super::{Failure, Plan};

const SCOPES: &str =
    "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";
/// The permission that lets an app spend the plan. A sign-in without it is only an identity.
const PLAN_SCOPE: &str = "chatgpt.tokens.use.direct";
/// What a device asks to be registered as the first time.
const NEW_CLIENT: &str = "dynamic_agent_client";
/// The name the owner sees in ChatGPT's list of connected apps.
const APP_NAME: &str = "Agent HQ";
pub(super) const CALLBACK_PATH: &str = "/auth/callback";

/// One sign-in waiting for the browser to come back.
#[derive(Clone)]
pub struct Pending {
    pub authorize_url: String,
    pub redirect_uri: String,
    pub(super) state: String,
    nonce: String,
    verifier: String,
    client_id: Option<String>,
}

/// What the browser came back with.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Callback {
    pub state: String,
    pub code: Option<String>,
    pub client_id: Option<String>,
    pub error: Option<String>,
}

fn random() -> String {
    let mut bytes = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

impl Plan {
    /// Start a sign-in that returns to `port` on whatever device shows the browser.
    pub fn begin(&self, port: u16) -> Result<Pending, Failure> {
        let account =
            store::with_host_id(&self.path).map_err(|e| Failure::NotSaved(e.to_string()))?;
        let (state, nonce, verifier) = (random(), random(), random());
        let redirect_uri = format!("http://127.0.0.1:{port}{CALLBACK_PATH}");
        let client = account.client_id.clone();
        let mut url = url::Url::parse(&self.endpoints.authorize)
            .map_err(|e| Failure::Unreachable(e.to_string()))?;
        {
            let mut q = url.query_pairs_mut();
            q.append_pair("client_id", client.as_deref().unwrap_or(NEW_CLIENT))
                .append_pair("response_type", "code")
                .append_pair("redirect_uri", &redirect_uri)
                .append_pair("scope", SCOPES)
                .append_pair("resource", &self.endpoints.api)
                .append_pair("state", &state)
                .append_pair("nonce", &nonce)
                .append_pair("code_challenge_method", "S256")
                .append_pair("code_challenge", &challenge(&verifier))
                .append_pair("ext_agent_host_id", &account.host_id);
            match (&client, &account.email) {
                (None, _) => {
                    q.append_pair("agent_name_hint", APP_NAME);
                }
                (Some(_), Some(email)) => {
                    q.append_pair("login_hint", email);
                }
                (Some(_), None) => {}
            }
        }
        Ok(Pending {
            authorize_url: url.into(),
            redirect_uri,
            state,
            nonce,
            verifier,
            client_id: client,
        })
    }

    /// Trade what the browser brought back for tokens, and keep them.
    pub async fn finish(&self, pending: &Pending, callback: &Callback) -> Result<Account, Failure> {
        if callback.state != pending.state {
            return Err(Failure::NotOurs);
        }
        if let Some(error) = &callback.error {
            return Err(match error.as_str() {
                "access_denied" => Failure::Declined,
                other => Failure::Refused(other.chars().take(80).collect()),
            });
        }
        let code = callback.code.as_deref().ok_or(Failure::NotOurs)?;
        let client_id = match (&pending.client_id, &callback.client_id) {
            (Some(saved), Some(got)) if saved != got => return Err(Failure::NotOurs),
            (saved, got) => got
                .clone()
                .or_else(|| saved.clone())
                .filter(|c| c != NEW_CLIENT)
                .ok_or(Failure::NotOurs)?,
        };
        let answer = super::token::ask(
            &self.endpoints,
            &[
                ("grant_type", "authorization_code"),
                ("client_id", &client_id),
                ("code", code),
                ("code_verifier", &pending.verifier),
                ("redirect_uri", &pending.redirect_uri),
                ("resource", &self.endpoints.api),
            ],
        )
        .await?;
        let scopes = answer["scope"].as_str().unwrap_or_default();
        if !scopes.split_whitespace().any(|s| s == PLAN_SCOPE) {
            return Err(Failure::NoPlan);
        }
        let claims = self.claims(
            answer["id_token"].as_str().unwrap_or_default(),
            &client_id,
            &pending.nonce,
        )?;
        let tokens = super::token::tokens(&answer, None).ok_or(Failure::Identity)?;
        self.keep(client_id, claims, tokens).await
    }

    /// Who signed in, from the id token. It came straight from the token endpoint over TLS, which
    /// is what OpenID Connect (core, 3.1.3.7) accepts in place of checking its signature.
    fn claims(&self, id_token: &str, client_id: &str, nonce: &str) -> Result<Value, Failure> {
        let claims: Value = id_token
            .split('.')
            .nth(1)
            .and_then(|part| URL_SAFE_NO_PAD.decode(part.trim_end_matches('=')).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .ok_or(Failure::Identity)?;
        let audience = match &claims["aud"] {
            Value::String(a) => a == client_id,
            Value::Array(all) => all.iter().any(|a| a == client_id),
            _ => false,
        };
        let now = chrono::Utc::now().timestamp();
        let good = claims["iss"] == self.endpoints.issuer.as_str()
            && audience
            && claims["exp"].as_i64().is_some_and(|exp| exp + 60 > now)
            && claims["nonce"] == nonce
            && claims["sub"].as_str().is_some_and(|s| !s.is_empty());
        good.then_some(claims).ok_or(Failure::Identity)
    }

    async fn keep(
        &self,
        client_id: String,
        claims: Value,
        tokens: Tokens,
    ) -> Result<Account, Failure> {
        let path = self.path.clone();
        tokio::task::spawn_blocking(move || {
            let _held = store::Lock::take(&path)?;
            let mut account = store::read(&path);
            account.client_id = Some(client_id);
            account.subject = claims["sub"].as_str().map(str::to_string);
            account.email = claims["email"].as_str().map(str::to_string);
            account.tokens = Some(tokens);
            store::write(&path, &account)?;
            Ok::<_, std::io::Error>(account)
        })
        .await
        .map_err(|e| Failure::NotSaved(e.to_string()))?
        .map_err(|e| Failure::NotSaved(e.to_string()))
    }
}

/// Read what the browser brought back: the whole address, its query alone, or the request target
/// a listener saw.
pub fn parse_callback(input: &str) -> Result<Callback, Failure> {
    let input = input.trim();
    let query = match input.split_once('?') {
        Some((before, query)) if before.is_empty() || before.ends_with(CALLBACK_PATH) => query,
        Some(_) => return Err(Failure::NotOurs),
        None => input,
    };
    let query = query.split('#').next().unwrap_or_default();
    let mut callback = Callback::default();
    for (key, value) in url::form_urlencoded::parse(query.as_bytes()) {
        let value = value.into_owned();
        match key.as_ref() {
            "state" => callback.state = value,
            "code" => callback.code = Some(value),
            "client_id" => callback.client_id = Some(value),
            "error" => callback.error = Some(value),
            _ => {}
        }
    }
    let answered = callback.code.is_some() || callback.error.is_some();
    (!callback.state.is_empty() && answered)
        .then_some(callback)
        .ok_or(Failure::NotOurs)
}
