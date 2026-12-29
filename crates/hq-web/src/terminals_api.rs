//! REST behind the Terminals page: a live terminal on any of the owner's computers, from a tablet
//! or a phone. A view asks again and again for what is new (`agent.follow`), which each computer
//! holds until there is something, so it works over the same request and reply link HQ already
//! has to it. Nothing printed or typed is kept or written down here: it passes through.
//!
//! These are the owner's routes, and they are a shell: behind the web credential, needing the
//! client header (`origin`), not served by Lite (`profile_gate`), and refused while HQ is working a
//! screen (`screen_hands`). No tool names them (`no_agent_reaches_the_terminals`).

use axum::{
    Json,
    extract::Path as AxumPath,
    response::{IntoResponse, Response},
};
use hq_tools::agent_host::AgentHostError;
use hq_tools::desk_terminal::owner;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::error::ApiError;

const UNKNOWN_HOST: &str = "no such computer";
/// Characters of one `input`. A paste longer than this is sent in pieces by the page.
const MAX_INPUT: usize = 64 * 1024;
const MAX_PANE: usize = 80;
/// The widest and tallest a page may make a terminal.
const MAX_SIDE: u16 = 500;

/// Which terminal of a computer a request is about.
#[derive(Deserialize)]
pub(crate) struct Which {
    pane: String,
    #[serde(default)]
    desk: bool,
}

#[derive(Deserialize)]
pub(crate) struct View {
    #[serde(flatten)]
    which: Which,
    stream: Option<u64>,
    from: Option<u64>,
    rows: Option<u16>,
    cols: Option<u16>,
    wait_ms: Option<u64>,
}

#[derive(Deserialize)]
pub(crate) struct Input {
    #[serde(flatten)]
    which: Which,
    text: String,
}

#[derive(Deserialize)]
pub(crate) struct Size {
    #[serde(flatten)]
    which: Which,
    rows: u16,
    cols: u16,
}

#[derive(Deserialize)]
pub(crate) struct Open {
    folder: Option<String>,
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, ApiError> + Send + 'static,
) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| ApiError::Internal(e.to_string()))?
}

/// The computer of that name, so a request cannot make HQ dial anything else.
fn known(name: &str) -> Result<(), ApiError> {
    let all = owner::computers().map_err(ApiError::internal)?;
    if all.iter().any(|c| c == name) {
        Ok(())
    } else {
        Err(ApiError::NotFound(UNKNOWN_HOST.into()))
    }
}

fn host_error(e: AgentHostError) -> ApiError {
    match &e {
        AgentHostError::Api { code, message } => match code.as_str() {
            "agent_not_found" => ApiError::NotFound("that terminal has closed".into()),
            "agent_exited" => ApiError::Gone("that terminal has ended".into()),
            "unknown_method" | "gate_denied" => ApiError::Conflict(
                "HQ on that computer is too old to show its terminals. Update HQ there.".into(),
            ),
            "invalid_params" | "invalid_size" | "bad_params" => {
                ApiError::BadRequest(message.clone())
            }
            // The computer's own words: what is missing there and what to do.
            "host_too_old" | "locked_down" | "desk_unreachable" | "desk_refused"
            | "too_many_agents" | "unsupported" | "spawn_failed" | "timeout" => {
                ApiError::Conflict(message.clone())
            }
            _ => internal(&e),
        },
        err if err.is_unreachable() => {
            ApiError::Unavailable("that computer is unreachable right now".into())
        }
        _ => internal(&e),
    }
}

fn internal(e: &AgentHostError) -> ApiError {
    tracing::warn!(error = %e, "terminals api: host call failed");
    ApiError::Internal("the computer could not do that; the server log has the details".into())
}

fn no_store(value: Value) -> Response {
    ([("cache-control", "no-store")], Json(value)).into_response()
}

fn answer(reply: Result<Value, ApiError>) -> Response {
    match reply {
        Ok(value) => no_store(value),
        Err(e) => e.into_response(),
    }
}

async fn call(computer: String, which: Which, method: &'static str, mut params: Value) -> Response {
    let reply = blocking(move || {
        known(&computer)?;
        if which.pane.is_empty() || which.pane.len() > MAX_PANE {
            return Err(ApiError::bad_request("name a terminal"));
        }
        params["name"] = json!(which.pane);
        let host = owner::on(&computer, which.desk).map_err(ApiError::internal)?;
        host.owner_terminal(method, params).map_err(host_error)
    })
    .await;
    answer(reply)
}

/// `GET /api/terminals`: every computer HQ knows and the terminals on it.
pub(crate) async fn list_handler() -> Response {
    let reply = blocking(|| {
        let computers = owner::computers().map_err(ApiError::internal)?;
        // One thread per computer, so offline ones do not add up their timeouts.
        let rows = std::thread::scope(|scope| {
            let rows: Vec<_> = computers
                .iter()
                .map(|c| scope.spawn(move || owner::list(c)))
                .collect();
            rows.into_iter()
                .filter_map(|r| r.join().ok())
                .collect::<Vec<_>>()
        });
        Ok(json!({ "computers": rows }))
    })
    .await;
    answer(reply)
}

/// `POST /api/terminals/{host}/view`: what a terminal printed since the page last asked.
pub(crate) async fn view_handler(
    AxumPath(computer): AxumPath<String>,
    Json(body): Json<View>,
) -> Response {
    let mut params = json!({
        "stream": body.stream,
        "from": body.from,
        "rows": body.rows,
        "cols": body.cols,
        "wait_ms": body.wait_ms,
    });
    if let Some(fields) = params.as_object_mut() {
        fields.retain(|_, v| !v.is_null());
    }
    call(computer, body.which, "agent.follow", params).await
}

/// `POST /api/terminals/{host}/input`: the owner's typing.
pub(crate) async fn input_handler(
    AxumPath(computer): AxumPath<String>,
    Json(body): Json<Input>,
) -> Response {
    if body.text.is_empty() || body.text.len() > MAX_INPUT {
        return ApiError::bad_request("nothing to type, or too much at once").into_response();
    }
    call(
        computer,
        body.which,
        "agent.send_text",
        json!({ "text": body.text }),
    )
    .await
}

/// `POST /api/terminals/{host}/resize`: give a terminal the size of the screen it is read on.
pub(crate) async fn resize_handler(
    AxumPath(computer): AxumPath<String>,
    Json(body): Json<Size>,
) -> Response {
    let fits = |n: u16| (2..=MAX_SIDE).contains(&n);
    if !fits(body.rows) || !fits(body.cols) {
        return ApiError::bad_request("that is not a terminal size").into_response();
    }
    let size = json!({ "rows": body.rows, "cols": body.cols });
    call(computer, body.which, "agent.resize", size).await
}

/// `POST /api/terminals/{host}/open`: a new terminal of the owner's on that computer.
pub(crate) async fn open_handler(
    AxumPath(computer): AxumPath<String>,
    Json(body): Json<Open>,
) -> Response {
    let reply = blocking(move || {
        known(&computer)?;
        let folder = body
            .folder
            .as_deref()
            .map(str::trim)
            .filter(|f| !f.is_empty());
        let made =
            owner::open(&computer, folder).map_err(|e| match e.downcast::<AgentHostError>() {
                Ok(e) => host_error(e),
                Err(e) => ApiError::internal(e),
            })?;
        tracing::info!(computer, "terminals api: the owner opened a terminal");
        Ok(made)
    })
    .await;
    answer(reply)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::StatusCode;

    #[test]
    fn a_computers_refusal_keeps_its_words_and_a_status_a_page_can_act_on() {
        let api = |code: &str| AgentHostError::Api {
            code: code.into(),
            message: "in the computer's words".into(),
        };
        for (code, status) in [
            ("agent_not_found", StatusCode::NOT_FOUND),
            ("agent_exited", StatusCode::GONE),
            ("locked_down", StatusCode::CONFLICT),
            ("desk_unreachable", StatusCode::CONFLICT),
            ("gate_denied", StatusCode::CONFLICT),
            ("io", StatusCode::INTERNAL_SERVER_ERROR),
        ] {
            assert_eq!(host_error(api(code)).status(), status, "{code}");
        }
    }

    /// The routes are a shell in the owner's name. Nothing an agent runs may know their address.
    #[test]
    fn no_agent_reaches_the_terminals() {
        fn read(dir: &std::path::Path) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    read(&path);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    let text = std::fs::read_to_string(&path).unwrap();
                    assert!(!text.contains("/api/terminals"), "{}", path.display());
                }
            }
        }
        for krate in ["hq-tools", "hq-mcp", "hq-agent"] {
            let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("..")
                .join(krate)
                .join("src");
            read(&src);
        }
    }
}
