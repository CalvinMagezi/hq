//! Keeping the access token alive, and ending the sign-in.

use std::path::Path;
use std::time::Duration;

use serde_json::Value;

use super::store::{self, Account, Tokens};
use super::{Endpoints, Failure, Plan};

/// Renewed this long before it ends, so a long reply does not start on a dying token.
const RENEW_WITHIN_SECS: i64 = 300;
const TOKEN_TIMEOUT: Duration = Duration::from_secs(30);

/// Refresh errors that waiting or retrying cannot fix.
const DEAD_GRANT: &[&str] = &[
    "invalid_grant",
    "invalid_refresh_token",
    "token_expired",
    "refresh_token_expired",
    "refresh_token_invalidated",
    "refresh_token_reused",
];

fn client() -> Result<reqwest::Client, Failure> {
    // A redirect would carry the grant somewhere else.
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(TOKEN_TIMEOUT)
        .build()
        .map_err(|e| Failure::Unreachable(e.to_string()))
}

/// Post a grant to the token endpoint. An OAuth refusal comes back as `Refused(code)`.
pub(super) async fn ask(endpoints: &Endpoints, form: &[(&str, &str)]) -> Result<Value, Failure> {
    let response = client()?
        .post(&endpoints.token)
        .header("Accept", "application/json")
        .form(form)
        .send()
        .await
        .map_err(|e| Failure::Unreachable(e.without_url().to_string()))?;
    let status = response.status();
    let body: Value = response.json().await.unwrap_or(Value::Null);
    if status.is_success() {
        return Ok(body);
    }
    if status.is_server_error() || status.as_u16() == 429 {
        return Err(Failure::Unreachable(format!("status {status}")));
    }
    let code = body["error"]["code"]
        .as_str()
        .or_else(|| body["error"].as_str())
        .unwrap_or("request_refused");
    Err(Failure::Refused(code.chars().take(80).collect()))
}

/// The tokens in a grant's answer. A renewal may leave out the refresh token it keeps.
pub(super) fn tokens(answer: &Value, old_refresh: Option<&str>) -> Option<Tokens> {
    let text = |key: &str| answer[key].as_str().filter(|s| !s.is_empty());
    let expires_in = answer["expires_in"].as_i64().filter(|n| *n > 0)?;
    Some(Tokens {
        access: text("access_token")?.to_string(),
        refresh: text("refresh_token").or(old_refresh)?.to_string(),
        expires_at: chrono::Utc::now().timestamp().saturating_add(expires_in),
    })
}

fn fresh(account: &Account, stale: Option<&str>) -> Option<String> {
    let tokens = account.tokens.as_ref()?;
    let soon = chrono::Utc::now().timestamp() + RENEW_WITHIN_SECS;
    (tokens.expires_at > soon && stale != Some(tokens.access.as_str()))
        .then(|| tokens.access.clone())
}

/// A token to call the API with. `stale` is one the API just turned down: it is not handed out
/// again, and if nothing else has replaced it, it is renewed.
pub async fn access_token(plan: &Plan, stale: Option<&str>) -> Result<String, Failure> {
    if let Some(token) = fresh(&store::read(&plan.path), stale) {
        return Ok(token);
    }
    // Renewal runs on its own task: a caller that gives up (Stop, a timeout) must not drop it
    // after OpenAI has replaced the refresh token and before the new one is saved.
    let (plan, stale) = (plan.clone(), stale.map(str::to_string));
    tokio::spawn(async move { renew(&plan, stale.as_deref()).await })
        .await
        .map_err(|e| Failure::NotSaved(e.to_string()))?
}

async fn renew(plan: &Plan, stale: Option<&str>) -> Result<String, Failure> {
    let held = lock(&plan.path).await?;
    // Another process may have renewed while this one waited.
    let mut account = store::read(&plan.path);
    if let Some(token) = fresh(&account, stale) {
        return Ok(token);
    }
    let (Some(client_id), Some(old)) = (account.client_id.clone(), account.tokens.clone()) else {
        return Err(Failure::NotConnected);
    };
    let answer = ask(
        &plan.endpoints,
        &[
            ("grant_type", "refresh_token"),
            ("client_id", &client_id),
            ("refresh_token", &old.refresh),
            ("resource", &plan.endpoints.api),
        ],
    )
    .await;
    let answer = match answer {
        Ok(answer) => answer,
        Err(Failure::Refused(code)) if DEAD_GRANT.contains(&code.as_str()) => {
            account.tokens = None;
            store::write(&plan.path, &account).map_err(|e| Failure::NotSaved(e.to_string()))?;
            return Err(Failure::SignInAgain);
        }
        Err(e) => return Err(e),
    };
    let new = tokens(&answer, Some(&old.refresh))
        .ok_or_else(|| Failure::Refused("incomplete_token_answer".into()))?;
    let access = new.access.clone();
    account.tokens = Some(new);
    store::write(&plan.path, &account).map_err(|e| Failure::NotSaved(e.to_string()))?;
    drop(held);
    Ok(access)
}

/// Where a sign-in is withdrawn: what the issuer's discovery document says, if it stays on the
/// issuer's own address.
async fn revocation_endpoint(client: &reqwest::Client, endpoints: &Endpoints) -> String {
    let url = format!("{}/.well-known/openid-configuration", endpoints.issuer);
    let found = match client.get(url).send().await {
        Ok(answer) => answer.json::<serde_json::Value>().await.ok(),
        Err(_) => None,
    };
    found
        .and_then(|d| d["revocation_endpoint"].as_str().map(str::to_string))
        .filter(|u| u.starts_with(&format!("{}/", endpoints.issuer)))
        .unwrap_or_else(|| endpoints.revoke.clone())
}

async fn lock(path: &Path) -> Result<store::Lock, Failure> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || store::Lock::take(&path))
        .await
        .map_err(|e| Failure::NotSaved(e.to_string()))?
        .map_err(|e| Failure::NotSaved(e.to_string()))
}

/// Forget the sign-in on this device and ask OpenAI to end it. True when OpenAI confirmed; when
/// it did not, the owner can still disconnect HQ in ChatGPT's settings. The host id stays.
pub async fn sign_out(plan: &Plan) -> Result<bool, Failure> {
    let held = lock(&plan.path).await?;
    let account = store::read(&plan.path);
    let forgotten = Account {
        host_id: account.host_id.clone(),
        ..Account::default()
    };
    store::write(&plan.path, &forgotten).map_err(|e| Failure::NotSaved(e.to_string()))?;
    drop(held);
    let (Some(client_id), Some(tokens)) = (account.client_id, account.tokens) else {
        return Ok(true);
    };
    let client = client()?;
    let endpoint = revocation_endpoint(&client, &plan.endpoints).await;
    let sent = client
        .post(endpoint)
        .form(&[
            ("token", tokens.refresh.as_str()),
            ("token_type_hint", "refresh_token"),
            ("client_id", client_id.as_str()),
        ])
        .send()
        .await;
    Ok(sent.is_ok_and(|r| r.status().is_success()))
}
