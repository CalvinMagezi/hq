//! REST behind the Screen page: see a computer's screen and click and type on it, from wherever
//! the owner is. Everything goes to that computer's own host (`screen.*`, `hq_screen`), over the
//! same link HQ already uses for it. No picture is kept here or written down: it passes through.
//!
//! These are the owner's routes. They sit behind the web credential, need the client header on
//! anything that changes something (`origin`), and Lite does not serve them (`profile_gate`).

use std::sync::Arc;

use axum::{
    Extension, Json,
    extract::{Path as AxumPath, State},
    response::{IntoResponse, Response},
};
use hq_tools::agent_host::{self, AgentHostError, Host};
use hq_tools::phone_app;
use serde_json::{Map, Value, json};

use crate::WsState;
use crate::auth::WebCredential;
use crate::error::ApiError;

const UNKNOWN_HOST: &str = "no such computer";
const TOO_OLD: &str = "HQ on that computer is too old to show its screen. Update HQ there.";
/// The only things a page may pass on to a host.
const LOOK_PARAMS: &[&str] = &[
    "display",
    "max_width",
    "quality",
    "since",
    "patches",
    "wait_ms",
];
const ACT_PARAMS: &[&str] = &["display", "actions"];
const PHONE_PARAMS: &[&str] = &["address", "pair_port", "code"];

/// What goes to the host for one look or act: the computer's own screen, or a phone plugged into
/// it when the page names one. These routes are the owner's, which the host is told (a phone lets
/// them into every app, a computer does not count their steps as HQ's and shows them its password
/// apps), except while HQ is at a screen: it could be HQ looking through this page.
fn route(body: &Value, act: bool, hq_driving: bool) -> (&'static str, Value) {
    let keys = if act { ACT_PARAMS } else { LOOK_PARAMS };
    let mut params = only(body, keys);
    let phone = body
        .get("phone")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let method = match (phone.is_empty(), act) {
        (true, false) => "screen.look",
        (true, true) => "screen.act",
        (false, false) => "screen.phone_look",
        (false, true) => "screen.phone_act",
    };
    if !phone.is_empty() {
        params["phone"] = json!(phone);
    }
    params["owner"] = json!(!hq_driving);
    (method, params)
}

fn only(body: &Value, keys: &[&str]) -> Value {
    let mut out = Map::new();
    for key in keys {
        if let Some(value) = body.get(*key) {
            out.insert((*key).to_string(), value.clone());
        }
    }
    Value::Object(out)
}

fn host_error(e: AgentHostError) -> ApiError {
    match &e {
        AgentHostError::Api { code, message } => match code.as_str() {
            "invalid" => ApiError::BadRequest(message.clone()),
            "unknown_method" | "gate_denied" => ApiError::Conflict(TOO_OLD.into()),
            // The host's own words: what is missing there and how to allow it.
            "unsupported"
            | "display"
            | "locked_down"
            | "adb_missing"
            | "phone_gone"
            | "phone_unauthorized"
            | "screen_denied"
            | "taken_over"
            | "not_leader"
            | "screen_failed"
            | "owner_only"
            | "unlock_not_set"
            | "unlock_paused"
            | "unlock_failed"
            | "capture_failed"
            | "screen_recording_permission"
            | "accessibility_permission" => ApiError::Conflict(message.clone()),
            _ => internal(&e),
        },
        err if err.is_unreachable() => {
            ApiError::Unavailable("that computer is unreachable right now".into())
        }
        _ => internal(&e),
    }
}

fn internal(e: &AgentHostError) -> ApiError {
    tracing::warn!(error = %e, "screen api: host call failed");
    ApiError::Internal("the computer could not do that; the server log has the details".into())
}

fn row(host: &Host) -> Value {
    match host.screen("screen.status", &json!({})) {
        Ok(mut status) if status.is_object() => {
            status["host"] = json!(host.name());
            status["reachable"] = json!(true);
            status
        }
        Ok(_) => json!({ "host": host.name(), "reachable": true, "supported": false }),
        Err(e) => {
            let reachable = !e.is_unreachable();
            json!({
                "host": host.name(),
                "reachable": reachable,
                "supported": false,
                "note": host_error(e).to_string(),
            })
        }
    }
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, ApiError> + Send + 'static,
) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
}

/// `GET /api/screen`: every computer HQ knows, and whether its screen can be seen and used.
pub(crate) async fn list_handler() -> Response {
    let rows = blocking(|| {
        let hosts = agent_host::all_hosts().map_err(ApiError::internal)?;
        // One thread per computer, so offline ones do not add up their timeouts.
        let rows = std::thread::scope(|scope| {
            let rows: Vec<_> = hosts.iter().map(|h| scope.spawn(move || row(h))).collect();
            rows.into_iter()
                .filter_map(|r| r.join().ok())
                .collect::<Vec<_>>()
        });
        // The phone HQ runs on, when the HQ app there can show its screen.
        Ok(rows.into_iter().chain(phone_app::row()).collect::<Vec<_>>())
    })
    .await;
    match rows {
        Ok(rows) => Json(json!({ "computers": rows })).into_response(),
        Err(e) => e.into_response(),
    }
}

/// The app's refusals are for the owner to read; `app_off` says what to turn on.
fn this_phone(method: &str, params: &Value, owner: bool) -> Result<Value, ApiError> {
    phone_app::screen(method, params, owner).map_err(|(code, message)| match code {
        "invalid" => ApiError::BadRequest(message),
        _ => ApiError::Conflict(message),
    })
}

async fn forward(name: String, method: &'static str, params: Value, owner: bool) -> Response {
    let reply = blocking(move || {
        if name == phone_app::HOST {
            return this_phone(method, &params, owner);
        }
        let host = agent_host::all_hosts()
            .map_err(ApiError::internal)?
            .into_iter()
            .find(|h| h.name() == name)
            .ok_or_else(|| ApiError::NotFound(UNKNOWN_HOST.into()))?;
        host.screen(method, &params).map_err(host_error)
    })
    .await;
    match reply {
        // A picture of the owner's screen is never kept by anything between here and the page.
        Ok(value) => ([("cache-control", "no-store")], Json(value)).into_response(),
        Err(e) => e.into_response(),
    }
}

/// `POST /api/screen/{host}/clipboard`: what was last copied on that computer, for the owner.
pub(crate) async fn clipboard_handler(AxumPath(name): AxumPath<String>) -> Response {
    owners_alone(name, "screen.clipboard", json!({})).await
}

/// `POST /api/screen/{host}/unlock`: type the password stored on that computer into its lock screen,
/// or with `phone` named, the PIN stored for that phone into the phone's. The computer records who
/// asked, so its own unlocks can be told from someone at its keyboard.
pub(crate) async fn unlock_handler(
    State(state): State<Arc<WsState>>,
    credential: Option<Extension<WebCredential>>,
    AxumPath(name): AxumPath<String>,
    body: Option<Json<Value>>,
) -> Response {
    let from = asked_from(&state, credential.as_ref().map(|c| &c.0));
    let driving = hq_tools::computer_screen::driving();
    match unlocking(body.as_ref().map(|b| &b.0), &from, driving) {
        Ok((method, params)) => forward(name, method, params, !driving).await,
        Err(e) => e.into_response(),
    }
}

/// What the host is asked in order to unlock. It is refused while HQ is at a screen, since it could
/// be HQ pressing the button: a computer's host checks the mark itself, a phone's does not.
fn unlocking(
    body: Option<&Value>,
    from: &str,
    driving: bool,
) -> Result<(&'static str, Value), ApiError> {
    let phone = body
        .and_then(|b| b.get("phone"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let mut params = json!({ "from": from, "owner": !driving });
    if phone.is_empty() {
        return Ok(("screen.unlock", params));
    }
    if driving {
        return Err(ApiError::Conflict(
            "only the owner can do that, not while HQ is using a screen".into(),
        ));
    }
    params["phone"] = json!(phone);
    Ok(("screen.phone_unlock", params))
}

/// The signed-in device as the owner named it.
pub(crate) fn asked_from(state: &WsState, credential: Option<&WebCredential>) -> String {
    match credential {
        Some(WebCredential::Device(id)) => {
            hq_db::web_auth::list(&state.db, chrono::Utc::now().timestamp())
                .ok()
                .and_then(|all| all.into_iter().find(|d| &d.id == id))
                .map(|d| d.label)
                .filter(|label| !label.trim().is_empty())
                .unwrap_or_else(|| "a signed-in device".into())
        }
        // The HQ app on a phone signs in with the configured token.
        _ if hq_tools::machines::on_phone_hub() => "the HQ phone app".into(),
        Some(WebCredential::Configured) => "the first sign-in link".into(),
        None => "this computer".into(),
    }
}

/// A method the host does for the owner and nobody else, so not while HQ is at a screen.
async fn owners_alone(name: String, method: &'static str, mut params: Value) -> Response {
    let owner = !hq_tools::computer_screen::driving();
    params["owner"] = json!(owner);
    forward(name, method, params, owner).await
}

/// `POST /api/screen/{host}/phone`: join that computer to a phone over Wi-Fi, from what the
/// phone's Wireless debugging screen shows.
pub(crate) async fn add_phone_handler(
    AxumPath(name): AxumPath<String>,
    Json(body): Json<Value>,
) -> Response {
    owners_alone(name, "screen.phone_pair", only(&body, PHONE_PARAMS)).await
}

/// `POST /api/screen/{host}/phone/restore`: join a phone that runs its own host again after it
/// restarted, once Wireless debugging is on.
pub(crate) async fn restore_phone_handler(AxumPath(name): AxumPath<String>) -> Response {
    owners_alone(name, "screen.phone_restore", json!({})).await
}

/// `POST /api/screen/{host}/keep-out`: keep HQ out of the app now in front on that phone.
pub(crate) async fn keep_out_handler(
    AxumPath(name): AxumPath<String>,
    Json(body): Json<Value>,
) -> Response {
    owners_alone(name, "screen.phone_keep_out", only(&body, &["phone"])).await
}

/// `GET /api/screen/activity`: the screens HQ or an agent is using now, the latest first, for the
/// owner to watch. The pages are told to ask again with `screen:change`.
pub(crate) async fn activity_handler() -> Response {
    let screens = hq_tools::computer_screen::watching();
    (
        [("cache-control", "no-store")],
        Json(json!({ "screens": screens })),
    )
        .into_response()
}

/// `POST /api/screen/{host}/stop`: the owner's Stop for one computer. It is taken while HQ is at a
/// screen, since it only takes control away.
pub(crate) async fn stop_handler(AxumPath(name): AxumPath<String>) -> Response {
    hq_tools::computer_screen::stop_screen(&name);
    Json(json!({ "stopped": true })).into_response()
}

/// Tells open pages whenever what is being done on a screen changes. Nothing from the screen goes
/// with it: a page asks [`activity_handler`].
pub(crate) fn announce_activity(state: Arc<WsState>) {
    hq_tools::computer_screen::on_change(move || state.broadcast(r#"{"type":"screen:change"}"#));
}

/// `POST /api/screen/{host}/look`: one picture, or `unchanged` when the page already has it.
pub(crate) async fn look_handler(
    AxumPath(name): AxumPath<String>,
    Json(body): Json<Value>,
) -> Response {
    let driving = hq_tools::computer_screen::driving();
    let (method, params) = route(&body, false, driving);
    forward(name, method, params, !driving).await
}

/// `POST /api/screen/{host}/act`: clicks, drags, scrolls and typing.
pub(crate) async fn act_handler(
    AxumPath(name): AxumPath<String>,
    Json(body): Json<Value>,
) -> Response {
    let driving = hq_tools::computer_screen::driving();
    let (method, params) = route(&body, true, driving);
    forward(name, method, params, !driving).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_passes_on_only_what_the_screen_takes() {
        let body = json!({ "display": 1, "actions": [], "method": "host.exec", "term": 9 });
        assert_eq!(
            only(&body, ACT_PARAMS),
            json!({ "display": 1, "actions": [] })
        );
        assert_eq!(only(&body, LOOK_PARAMS), json!({ "display": 1 }));
    }

    #[test]
    fn a_named_phone_goes_to_the_phone_methods_as_the_owner() {
        let (method, params) = route(&json!({"display": 1, "owner": true, "x": 1}), true, false);
        // The page cannot set the mark itself: the server does.
        assert_eq!(
            (method, params),
            ("screen.act", json!({"display": 1, "owner": true}))
        );
        let (method, params) = route(&json!({"phone": "R58AB12", "max_width": 800}), false, false);
        assert_eq!(method, "screen.phone_look");
        assert_eq!(
            params,
            json!({"max_width": 800, "phone": "R58AB12", "owner": true})
        );
        let (_, while_hq_drives) = route(&json!({"phone": "R58AB12"}), false, true);
        assert_eq!(while_hq_drives["owner"], json!(false));
        // A computer's picture too: password apps are blacked out of any that is not the owner's.
        let (method, params) = route(&json!({"owner": true}), false, false);
        assert_eq!((method, params), ("screen.look", json!({"owner": true})));
        assert_eq!(route(&json!({}), false, true).1["owner"], json!(false));
    }

    #[test]
    fn unlock_opens_the_named_phone_and_not_while_hq_drives() {
        let (method, params) = unlocking(Some(&json!({})), "laptop", false).unwrap();
        assert_eq!(
            (method, params),
            ("screen.unlock", json!({"from": "laptop", "owner": true}))
        );
        // The page cannot say who it is: only the phone's serial is taken from it.
        let body = json!({"phone": "R58AB12", "from": "someone else", "owner": true});
        let (method, params) = unlocking(Some(&body), "laptop", false).unwrap();
        assert_eq!(method, "screen.phone_unlock");
        assert_eq!(
            params,
            json!({"from": "laptop", "owner": true, "phone": "R58AB12"})
        );
        assert!(unlocking(Some(&body), "laptop", true).is_err());
        assert_eq!(
            unlocking(None, "laptop", true).unwrap().1["owner"],
            json!(false)
        );
    }

    #[test]
    fn a_missing_permission_reaches_the_page_in_the_hosts_words() {
        let told = host_error(AgentHostError::Api {
            code: "screen_recording_permission".into(),
            message: "turn on Screen Recording".into(),
        });
        assert!(matches!(told, ApiError::Conflict(m) if m == "turn on Screen Recording"));
        let old = host_error(AgentHostError::Api {
            code: "unknown_method".into(),
            message: "no method".into(),
        });
        assert!(matches!(old, ApiError::Conflict(m) if m == TOO_OLD));
    }
}
