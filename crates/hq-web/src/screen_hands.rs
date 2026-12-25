//! While HQ is clicking or typing on a screen, no yes is taken. HQ's own apps are windows like any
//! other, so without this a chat that controls a computer could press Approve on its own card, or
//! turn on Skip permissions, and both are the owner's alone. The server cannot tell whose finger it
//! was, so for those few seconds it asks everyone to press again.
//!
//! It covers the routes that grant something. It does not stop HQ typing into its own chat or
//! changing another setting on screen (`docs/SCREEN_CONTROL.md`).

use axum::{
    Json,
    extract::Request,
    http::{Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
};

/// Whether a request is the owner saying yes to something, or letting HQ ask less.
fn is_a_yes(method: &Method, path: &str) -> bool {
    if method != Method::POST {
        return false;
    }
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    matches!(
        parts[..],
        ["api", "notifications", "approve-low-risk"]
            | ["api", "notifications", _, "action" | "answer"]
            | ["api", "asks", _, "answer"]
            | ["api", "skip-permissions"]
            | ["api", "walk-away"]
            | ["api", "walk-away", "extend"]
            | ["api", "watches", _, "arm"]
            | ["api", "topics", "cards", _]
            | ["api", "lockbox", "items" | "shut"]
            | ["api", "lockbox", "items", _, "on"]
            | ["api", "lockbox", "google", "connect" | "finish"]
    )
}

pub(crate) async fn refuse_while_driving(request: Request, next: Next) -> Response {
    if is_a_yes(request.method(), request.uri().path()) && hq_tools::computer_screen::driving() {
        let error = "HQ is using a screen right now, so this was not counted. Press again in a few seconds.";
        return (
            StatusCode::CONFLICT,
            Json(serde_json::json!({ "error": error })),
        )
            .into_response();
    }
    next.run(request).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_yes_is_told_from_everything_else() {
        for path in [
            "/api/notifications/n1/action",
            "/api/notifications/n1/answer",
            "/api/notifications/approve-low-risk",
            "/api/asks/a1/answer",
            "/api/skip-permissions",
            "/api/walk-away",
            "/api/walk-away/extend",
            "/api/watches/w1/arm",
            "/api/topics/cards/m1",
            "/api/lockbox/items",
            "/api/lockbox/items/k1/on",
            "/api/lockbox/shut",
            "/api/lockbox/google/connect",
            "/api/lockbox/google/finish",
        ] {
            assert!(is_a_yes(&Method::POST, path), "{path}");
            assert!(!is_a_yes(&Method::GET, path), "{path}");
        }
        // Taking something back, and everything else, always goes through.
        for path in [
            "/api/skip-permissions/off",
            "/api/walk-away/stop",
            "/api/stop-everything",
            "/api/screen/desk/act",
            "/api/notifications/archive-all",
            "/api/watches/w1/stop",
            "/api/lockbox/permissions/remove",
        ] {
            assert!(!is_a_yes(&Method::POST, path), "{path}");
        }
    }
}
