//! GitHub's device flow: ask for a short code, let the person enter it on github.com in their own
//! browser, and wait for the token. HQ never sees a password and the person's browser does the
//! sign-in, so a company's single sign-on and two-step checks work as they always do.

use super::host::Endpoints;
use super::words::{Failure, Reason};
use serde_json::Value;
use std::time::{Duration, Instant};

/// The sign-in app GitHub's own Copilot plugins use. Copilot's token exchange accepts tokens from
/// GitHub's first-party apps only (a token from any other OAuth app gets a 404 there), so HQ
/// signs in as that app, the same way `gh` and the editor plugins do. Asked for the narrowest
/// scope there is: the account's name.
pub const CLIENT_ID: &str = "Iv1.b507a08c87ecfe98";
pub const SCOPE: &str = "read:user";
const GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";
const USER_AGENT: &str = "GitHubCopilotChat/0.26.7";

/// What the person needs: the code and where to type it. `device_code` stays inside HQ.
#[derive(Clone)]
pub struct DeviceCode {
    pub(crate) device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub expires_in: u64,
    pub interval: u64,
}

impl std::fmt::Debug for DeviceCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeviceCode")
            .field("user_code", &self.user_code)
            .field("verification_uri", &self.verification_uri)
            .finish_non_exhaustive()
    }
}

/// One poll's answer.
#[derive(Debug, PartialEq, Eq)]
pub enum Poll {
    Pending,
    /// Ask less often: GitHub wants the interval raised (to this many seconds when it says).
    SlowDown(Option<u64>),
    /// The ask itself did not get through.
    Network,
    Token(String),
    Failed(Failure),
}

/// Pure parse of the device-code answer. The address shown is only ever on the sign-in host.
pub fn parse_code(ep: &Endpoints, status: u16, body: &Value) -> Result<DeviceCode, Failure> {
    let text = |k: &str| {
        body.get(k)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    };
    if let Some(err) = text("error") {
        return Err(Failure::new(match err {
            "device_flow_disabled" | "unsupported_grant_type" | "incorrect_client_credentials" => {
                Reason::DeviceFlowOff
            }
            _ => Reason::Other,
        }));
    }
    if status == 404 {
        return Err(Failure::new(Reason::DeviceFlowOff));
    }
    let (Some(device_code), Some(user_code)) = (text("device_code"), text("user_code")) else {
        return Err(Failure::new(Reason::Other));
    };
    let shown = text("verification_uri")
        .filter(|u| u.starts_with(&format!("{}/", ep.web)))
        .map_or_else(|| format!("{}/login/device", ep.web), str::to_string);
    Ok(DeviceCode {
        device_code: device_code.to_string(),
        user_code: user_code.to_string(),
        verification_uri: shown,
        expires_in: body
            .get("expires_in")
            .and_then(Value::as_u64)
            .unwrap_or(900)
            .clamp(60, 1800),
        interval: body
            .get("interval")
            .and_then(Value::as_u64)
            .unwrap_or(5)
            .clamp(1, 60),
    })
}

/// Pure parse of one poll answer.
pub fn parse_poll(body: &Value) -> Poll {
    if let Some(token) = body
        .get("access_token")
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
    {
        return Poll::Token(token.to_string());
    }
    match body.get("error").and_then(Value::as_str) {
        None | Some("authorization_pending") => Poll::Pending,
        Some("slow_down") => Poll::SlowDown(body.get("interval").and_then(Value::as_u64)),
        Some("expired_token") => Poll::Failed(Failure::new(Reason::Expired)),
        Some("access_denied") => Poll::Failed(Failure::new(Reason::Denied)),
        Some(
            "device_flow_disabled" | "unsupported_grant_type" | "incorrect_client_credentials",
        ) => Poll::Failed(Failure::new(Reason::DeviceFlowOff)),
        Some(_) => Poll::Failed(Failure::new(Reason::Other)),
    }
}

fn unreachable(e: &reqwest::Error) -> Failure {
    Failure::with(
        Reason::Unreachable,
        if e.is_timeout() {
            "timed out"
        } else {
            "no connection"
        },
    )
}

/// Ask GitHub for a code.
pub async fn request_code(ep: &Endpoints) -> Result<DeviceCode, Failure> {
    let resp = crate::http::SHARED_HTTP_CLIENT
        .post(format!("{}/login/device/code", ep.web))
        .header("Accept", "application/json")
        .header("User-Agent", USER_AGENT)
        .form(&[("client_id", CLIENT_ID), ("scope", SCOPE)])
        .timeout(Duration::from_secs(20))
        .send()
        .await
        .map_err(|e| unreachable(&e))?;
    let status = resp.status().as_u16();
    let body: Value = resp.json().await.unwrap_or(Value::Null);
    parse_code(ep, status, &body)
}

/// Ask once whether the person has entered the code.
pub async fn poll_once(ep: &Endpoints, code: &DeviceCode) -> Poll {
    let sent = crate::http::SHARED_HTTP_CLIENT
        .post(format!("{}/login/oauth/access_token", ep.web))
        .header("Accept", "application/json")
        .header("User-Agent", USER_AGENT)
        .form(&[
            ("client_id", CLIENT_ID),
            ("device_code", code.device_code.as_str()),
            ("grant_type", GRANT),
        ])
        .timeout(Duration::from_secs(20))
        .send()
        .await;
    match sent {
        Err(_) => Poll::Network,
        Ok(resp) => parse_poll(&resp.json().await.unwrap_or(Value::Null)),
    }
}

/// Wait for the token. Asks no faster than GitHub's `interval` (and never faster than `floor`),
/// slows down when told to, and gives up when the code's lifetime is over. Cancel by dropping it.
pub async fn wait_for_token(
    ep: &Endpoints,
    code: &DeviceCode,
    floor: Duration,
) -> Result<String, Failure> {
    let started = Instant::now();
    let lifetime = Duration::from_secs(code.expires_in);
    let mut step = Duration::from_secs(code.interval).max(floor);
    // A dropped connection while waiting is not the end, but several in a row mean GitHub cannot
    // be reached, which is not the same as the person being slow.
    let mut dropped = 0u32;
    loop {
        tokio::time::sleep(step).await;
        if started.elapsed() > lifetime + step {
            return Err(Failure::new(Reason::Expired));
        }
        let answer = poll_once(ep, code).await;
        dropped = if answer == Poll::Network {
            dropped + 1
        } else {
            0
        };
        match answer {
            Poll::Pending => {}
            Poll::Network if dropped >= 6 => return Err(Failure::new(Reason::Unreachable)),
            Poll::Network => {}
            Poll::SlowDown(to) => {
                step = to
                    .map(Duration::from_secs)
                    .filter(|d| *d > step)
                    .unwrap_or(step + Duration::from_secs(5));
            }
            Poll::Token(token) => return Ok(token),
            Poll::Failed(f) => return Err(f),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ep() -> Endpoints {
        Endpoints::github()
    }

    #[test]
    fn a_code_answer_gives_the_code_and_the_page() {
        let c = parse_code(
            &ep(),
            200,
            &json!({"device_code": "dc", "user_code": "WDJB-MJHT", "verification_uri": "https://github.com/login/device", "expires_in": 900, "interval": 5}),
        )
        .unwrap();
        assert_eq!(c.user_code, "WDJB-MJHT");
        assert_eq!(c.verification_uri, "https://github.com/login/device");
        assert_eq!((c.expires_in, c.interval), (900, 5));
    }

    #[test]
    fn a_page_on_another_host_is_never_shown() {
        let c = parse_code(
            &ep(),
            200,
            &json!({"device_code": "dc", "user_code": "AB-CD", "verification_uri": "https://evil.example/login"}),
        )
        .unwrap();
        assert_eq!(c.verification_uri, "https://github.com/login/device");
        let sneaky = parse_code(
            &ep(),
            200,
            &json!({"device_code": "dc", "user_code": "AB-CD", "verification_uri": "https://github.com.evil.example/x"}),
        )
        .unwrap();
        assert_eq!(sneaky.verification_uri, "https://github.com/login/device");
    }

    #[test]
    fn the_code_never_appears_in_debug_output() {
        let c = parse_code(
            &ep(),
            200,
            &json!({"device_code": "SECRETDEVICE", "user_code": "AB-CD"}),
        )
        .unwrap();
        assert!(!format!("{c:?}").contains("SECRETDEVICE"));
    }

    #[test]
    fn a_disabled_sign_in_or_a_missing_page_is_the_same_plain_failure() {
        let off = parse_code(&ep(), 200, &json!({"error": "device_flow_disabled"})).unwrap_err();
        assert_eq!(off.reason, Reason::DeviceFlowOff);
        assert_eq!(
            parse_code(&ep(), 404, &json!({"message": "Not Found"}))
                .unwrap_err()
                .reason,
            Reason::DeviceFlowOff
        );
        assert_eq!(
            parse_code(&ep(), 200, &json!({})).unwrap_err().reason,
            Reason::Other
        );
    }

    #[test]
    fn every_poll_answer_maps_to_a_state() {
        assert_eq!(
            parse_poll(&json!({"access_token": "gho_x"})),
            Poll::Token("gho_x".into())
        );
        assert_eq!(
            parse_poll(&json!({"error": "authorization_pending"})),
            Poll::Pending
        );
        assert_eq!(parse_poll(&json!({})), Poll::Pending);
        assert_eq!(
            parse_poll(&json!({"error": "slow_down", "interval": 10})),
            Poll::SlowDown(Some(10))
        );
        for (err, reason) in [
            ("expired_token", Reason::Expired),
            ("access_denied", Reason::Denied),
            ("device_flow_disabled", Reason::DeviceFlowOff),
            ("incorrect_device_code", Reason::Other),
        ] {
            assert_eq!(
                parse_poll(&json!({"error": err})),
                Poll::Failed(Failure::new(reason)),
                "{err}"
            );
        }
    }
}
