//! Does this sign-in carry a working Copilot seat, and whose is it. A personal plan and an
//! organization's seat sign in the same way but fail differently, so the answer is sorted into the
//! few cases a person can act on.

use super::host::Endpoints;
use super::words::{Failure, Reason};
use crate::copilot::{EDITOR_VERSION, parse_session_token};
use serde_json::Value;
use std::time::Duration;

const USER_AGENT: &str = "GitHubCopilotChat/0.26.7";

/// Where a seat comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plan {
    Free,
    /// A personal paid plan (Pro, Pro+).
    Personal,
    /// An organization's seat (Business).
    Business,
    /// An enterprise's seat.
    Enterprise,
    Unknown,
}

impl Plan {
    fn of(text: Option<&str>, orgs: &[String]) -> Self {
        let t = text.unwrap_or("").to_ascii_lowercase();
        if t.contains("enterprise") {
            Plan::Enterprise
        } else if t.contains("business") {
            Plan::Business
        } else if t.contains("free") || t.contains("limited") {
            Plan::Free
        } else if t.contains("individual") || t.contains("pro") {
            Plan::Personal
        } else if !orgs.is_empty() {
            Plan::Business
        } else {
            Plan::Unknown
        }
    }

    /// True when an organization or enterprise pays for it.
    pub fn is_org(self) -> bool {
        matches!(self, Plan::Business | Plan::Enterprise)
    }

    pub fn word(self) -> &'static str {
        match self {
            Plan::Free => "free",
            Plan::Personal => "personal",
            Plan::Business => "business",
            Plan::Enterprise => "enterprise",
            Plan::Unknown => "unknown",
        }
    }
}

/// A seat that answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seat {
    pub login: Option<String>,
    pub plan: Plan,
    /// The organizations that give the account Copilot, when GitHub says.
    pub orgs: Vec<String>,
    /// The account's own API address, when it differs from the default (business and enterprise).
    pub api_base: Option<String>,
}

impl Seat {
    /// One line for the person: whose seat this is and where it comes from.
    pub fn line(&self) -> String {
        let who = self
            .login
            .as_deref()
            .map(|l| format!(" as {l}"))
            .unwrap_or_default();
        let kind = match self.plan {
            Plan::Free => "a free Copilot plan".to_string(),
            Plan::Personal => "a personal Copilot plan".to_string(),
            Plan::Business | Plan::Enterprise => match self.orgs.as_slice() {
                [] => "a Copilot seat from your organization".to_string(),
                [one] => format!("the Copilot seat from {one}"),
                many => format!("the Copilot seat from {}", many.join(", ")),
            },
            Plan::Unknown => "a Copilot seat".to_string(),
        };
        format!("Signed in{who} with {kind}.")
    }
}

/// Pure: what the token exchange's answer means. `sso` is the `X-GitHub-SSO` header when present.
pub fn classify_exchange(status: u16, sso: Option<&str>, body: &Value) -> Result<(), Failure> {
    if (200..300).contains(&status) {
        return Ok(());
    }
    if let Some(h) = sso
        && h.to_ascii_lowercase().contains("required")
    {
        let url = h
            .split(';')
            .filter_map(|p| p.trim().strip_prefix("url="))
            .next()
            .unwrap_or("");
        return Err(Failure::with(Reason::SsoRequired, url));
    }
    match status {
        401 => return Err(Failure::new(Reason::TokenRejected)),
        404 => return Err(Failure::new(Reason::NoSeat)),
        500..=599 => {
            return Err(Failure::with(
                Reason::Unreachable,
                "GitHub is having trouble",
            ));
        }
        _ => {}
    }
    let mut text = String::new();
    for p in [
        "/error_details/message",
        "/error_details/title",
        "/error_details/notification_id",
        "/message",
        "/error",
    ] {
        if let Some(s) = body.pointer(p).and_then(Value::as_str) {
            text.push(' ');
            text.push_str(&s.to_ascii_lowercase());
        }
    }
    let has = |words: &[&str]| words.iter().any(|w| text.contains(w));
    if has(&["saml", "sso", "single sign"]) {
        return Err(Failure::new(Reason::SsoRequired));
    }
    if has(&[
        "not signed up",
        "no_copilot",
        "no copilot",
        "signup",
        "sign up",
        "not subscribed",
        "no seat",
        "access required",
    ]) {
        return Err(Failure::new(Reason::NoSeat));
    }
    if status == 403 {
        return Err(Failure::new(Reason::OrgBlocked));
    }
    Err(Failure::with(Reason::Other, format!("HTTP {status}")))
}

/// Pure: the account facts out of `GET /copilot_internal/user`.
pub fn read_user(body: &Value, api_base: Option<String>) -> Seat {
    let orgs: Vec<String> = body
        .get("organization_login_list")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let plan = Plan::of(body.get("copilot_plan").and_then(Value::as_str), &orgs);
    Seat {
        login: body
            .get("login")
            .and_then(Value::as_str)
            .map(str::to_string),
        plan,
        orgs,
        api_base,
    }
}

/// Ask GitHub whether `token` has a Copilot seat on this host.
pub async fn check_seat(ep: &Endpoints, token: &str) -> Result<Seat, Failure> {
    let http = &crate::http::SHARED_HTTP_CLIENT;
    let get = |path: &str| {
        http.get(format!("{}/copilot_internal/{path}", ep.api))
            .header("Authorization", format!("token {token}"))
            .header("Editor-Version", EDITOR_VERSION)
            .header("User-Agent", USER_AGENT)
            .header("Accept", "application/json")
            .timeout(Duration::from_secs(20))
    };
    let resp = get("v2/token").send().await.map_err(|e| {
        Failure::with(
            Reason::Unreachable,
            if e.is_timeout() {
                "timed out"
            } else {
                "no connection"
            },
        )
    })?;
    let status = resp.status().as_u16();
    let sso = resp
        .headers()
        .get("x-github-sso")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    if let Err(f) = classify_exchange(status, sso.as_deref(), &body) {
        return Err(enrich(ep, token, f).await);
    }
    let api_base = parse_session_token(&body).ok().and_then(|s| s.api_base);
    // The account's name and where the seat comes from are a courtesy: without them the
    // sign-in still works, it just says less.
    let user = match get("user").send().await {
        Ok(r) if r.status().is_success() => r.json().await.unwrap_or(Value::Null),
        _ => Value::Null,
    };
    Ok(read_user(&user, api_base))
}

/// Name the account or organization in a failure, so the next step says who to ask. A guess at
/// most: any answer that does not come back leaves the failure as it was.
async fn enrich(ep: &Endpoints, token: &str, f: Failure) -> Failure {
    if f.detail.is_some() {
        return f;
    }
    let fetch = |url: String| async move {
        let r = crate::http::SHARED_HTTP_CLIENT
            .get(url)
            .header("Authorization", format!("token {token}"))
            .header("User-Agent", USER_AGENT)
            .header("Accept", "application/json")
            .timeout(Duration::from_secs(10))
            .send()
            .await
            .ok()?;
        r.status()
            .is_success()
            .then_some(r)?
            .json::<Value>()
            .await
            .ok()
    };
    match f.reason {
        Reason::NoSeat => match fetch(format!("{}/user", ep.api)).await {
            Some(u) => u
                .get("login")
                .and_then(Value::as_str)
                .map_or(f.clone(), |l| Failure::with(Reason::NoSeat, l)),
            None => f,
        },
        Reason::OrgBlocked => match fetch(format!("{}/copilot_internal/user", ep.api)).await {
            Some(u) => read_user(&u, None)
                .orgs
                .first()
                .map_or(f.clone(), |o| Failure::with(Reason::OrgBlocked, o.clone())),
            None => f,
        },
        _ => f,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_working_exchange_is_ok() {
        assert!(classify_exchange(200, None, &json!({"token": "x"})).is_ok());
    }

    #[test]
    fn single_sign_on_carries_the_approval_link() {
        let h = "required; url=https://github.com/orgs/acme/sso?authorization_request=abc";
        let f = classify_exchange(403, Some(h), &Value::Null).unwrap_err();
        assert_eq!(f.reason, Reason::SsoRequired);
        assert_eq!(
            f.detail.as_deref(),
            Some("https://github.com/orgs/acme/sso?authorization_request=abc")
        );
    }

    #[test]
    fn the_statuses_a_person_can_act_on() {
        let reason = |s: u16, b: Value| classify_exchange(s, None, &b).unwrap_err().reason;
        assert_eq!(reason(401, Value::Null), Reason::TokenRejected);
        assert_eq!(reason(404, Value::Null), Reason::NoSeat);
        assert_eq!(reason(502, Value::Null), Reason::Unreachable);
        assert_eq!(reason(403, Value::Null), Reason::OrgBlocked);
        assert_eq!(
            reason(
                403,
                json!({"error_details": {"message": "You are not signed up for Copilot"}})
            ),
            Reason::NoSeat
        );
        assert_eq!(
            reason(
                403,
                json!({"message": "Resource protected by organization SAML enforcement"})
            ),
            Reason::SsoRequired
        );
        assert_eq!(reason(418, Value::Null), Reason::Other);
    }

    #[test]
    fn an_organization_seat_names_the_organization() {
        let seat = read_user(
            &json!({"login": "octo", "copilot_plan": "business", "organization_login_list": ["acme"]}),
            Some("https://api.business.githubcopilot.com".into()),
        );
        assert_eq!(seat.plan, Plan::Business);
        assert!(seat.plan.is_org());
        assert_eq!(
            seat.line(),
            "Signed in as octo with the Copilot seat from acme."
        );
    }

    #[test]
    fn a_personal_plan_is_not_an_organization_seat() {
        let seat = read_user(
            &json!({"login": "octo", "copilot_plan": "individual_pro"}),
            None,
        );
        assert_eq!(seat.plan, Plan::Personal);
        assert!(!seat.plan.is_org());
        assert!(seat.line().contains("personal"));
        let free = read_user(&json!({"copilot_plan": "free"}), None);
        assert_eq!(free.plan, Plan::Free);
    }

    #[test]
    fn a_seat_with_no_plan_but_an_organization_is_an_organization_seat() {
        let seat = read_user(&json!({"organization_login_list": ["acme", "beta"]}), None);
        assert_eq!(seat.plan, Plan::Business);
        assert!(seat.line().contains("acme, beta"));
        assert_eq!(read_user(&Value::Null, None).plan, Plan::Unknown);
    }
}
