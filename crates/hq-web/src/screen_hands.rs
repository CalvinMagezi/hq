//! While HQ is clicking or typing on a screen, no yes is taken. HQ's own apps are windows like any
//! other, so without this a chat that controls a computer could press Approve on its own card, or
//! turn on Skip permissions, and both are the owner's alone. The server cannot tell whose finger it
//! was, so for those few seconds it asks everyone to press again.
//!
//! It covers what only the owner may do ([`is_a_yes`]). It does not stop HQ typing into its own
//! chat or writing a note on screen (`docs/SCREEN_CONTROL.md`).

use axum::{
    Json,
    extract::Request,
    http::{Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
};

/// Whether a request is one only the owner may make: it answers for them, lets something or someone
/// new in, lets HQ ask or do more, spends more, or destroys something for good. Every route that
/// changes anything is either one of these or named as safe in the test below, which fails when a
/// new route is in neither.
fn is_a_yes(method: &Method, path: &str) -> bool {
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    if method == Method::DELETE {
        // A key removed and the words of a talk forgotten are gone for good.
        return matches!(
            parts[..],
            ["api", "lockbox", "items", _] | ["api", "talk", _]
        );
    }
    if method == Method::PUT {
        return matches!(
            parts[..],
            ["api", "budgets"]
                // Turns the app on this device over to another HQ.
                | ["api", "follow-upstream"]
                // How often helpers ask is one of the preferences.
                | ["api", "prefs"]
                // Sends the words of a talk to a provider from then on.
                | ["api", "talk", "settings"]
                | ["api", "harness-sessions", _, "cap"]
        );
    }
    if method != Method::POST {
        return false;
    }
    matches!(
        parts[..],
        // Takes a task from the agent holding it.
        ["api", "tasks", _, "free"]
            // Cards and questions.
            | ["api", "notifications", "approve-low-risk"]
            | ["api", "notifications", _, "action" | "answer"]
            | ["api", "asks", _, "answer"]
            | ["api", "talk", _, "answer" | "pick" | "decline"]
            | ["api", "topics", "cards", _]
            | ["api", "offers", "answer"]
            | ["api", "suggestions", "now", "answer"]
            | ["api", "secrets", "fulfill", _]
            // Lets another app read the owner's notes.
            | ["api", "app-keys"]
            // Shows, or forgets for good, the words that open the owner's circle.
            | ["api", "kibiina", "words", "show" | "done"]
            // Signs the owner in with a saved login.
            | ["api", "lockbox", "items", _, "sign-in"]
            | ["api", "verification", "audits", _]
            | ["api", "verification", "sweeps", _, "apply"]
            | ["api", "note", "review"]
            | ["api", "briefs", _, "row-act" | "kickoff" | "suggestion"]
            // Asking less, or doing more on its own.
            | ["api", "skip-permissions"]
            | ["api", "walk-away"]
            | ["api", "walk-away", "extend"]
            | ["api", "goals", _, "resume" | "steer"]
            | ["api", "watches", _, "arm"]
            | ["api", "memory", _, "standing"]
            | ["api", "memory", "changes", _, _]
            | ["api", "fetch-sites"]
            | ["api", "sandbox-grants", "profile"]
            // Opens all of HQ to a paired computer's own key.
            | ["api", "machines", _, "access"]
            | ["api", "settings", "cards", _]
            | ["api", "settings", "provider-key"]
            | ["api", "model"]
            | ["api", "model", "background"]
            | ["api", "setup", "test" | "provider"]
            | ["api", "helper-setup", _, _]
            // A shell on one of the owner's computers, and what is on it.
            | ["api", "terminals", _, "view" | "input" | "resize" | "open"]
            | ["api", "harness-sessions"]
            | ["api", "harness-sessions", _, "send" | "answer" | "adopt" | "goal" | "resume"]
            | ["api", "agents", _, "resume"]
            // Letting something or someone in.
            | ["api", "oauth", "connector", "arm"]
            | ["api", "oauth", "clients"]
            | ["api", "oauth", "requests", _, "approve"]
            | ["api", "oauth", "grants", _, "scope" | "resume"]
            | ["api", "auth", "device-code"]
            | ["api", "auth", "devices", _, "keep"]
            | ["api", "chat-apps", _]
            | ["api", "chat-apps", _, "verify" | "pair"]
            | ["api", "github", "connect"]
            | ["api", "github", "repos", "confirm"]
            | ["api", "copilot", "signin"]
            | ["api", "chatgpt", "signin" | "settings"]
            | ["api", "chatgpt", "signin", "callback"]
            | ["api", "edge", "network"]
            | ["api", "suite", "sinks", "peer"]
            // Keys and the app lock.
            | ["api", "lockbox", "items" | "shut" | "permissions"]
            | ["api", "lockbox", "logins", "import"]
            | ["api", "lockbox", "items", _, "on"]
            | ["api", "lockbox", "google", "connect" | "finish"]
            | ["api", "lockbox", "github", "connect"]
            | ["api", "lockbox", "tools", "connect" | "finish"]
            | ["api", "lock", "unlock" | "pin" | "remove" | "reset"]
            | ["api", "lock", "reset", "challenge"]
            // Gone for good.
            | ["api", "note", "trash", "purge" | "empty"]
            | ["api", "suite", "confirm" | "offload"]
            // A click here is a click on another screen, without HQ's own card for that one.
            | ["api", "screen", _, "act"]
            // What was copied there, opening a locked computer, adding or restoring a phone and
            // the apps HQ stays out of are the owner's alone.
            | ["api", "screen", _, "clipboard" | "unlock" | "phone" | "keep-out"]
            | ["api", "screen", _, "phone", "restore"]
    )
}

/// The computer whose screen a request clicks on.
fn clicked_screen(path: &str) -> Option<&str> {
    match path.trim_matches('/').split('/').collect::<Vec<_>>()[..] {
        ["api", "screen", host, "act"] => Some(host),
        _ => None,
    }
}

pub(crate) async fn refuse_while_driving(request: Request, next: Next) -> Response {
    if is_a_yes(request.method(), request.uri().path()) && hq_tools::computer_screen::driving() {
        // A click on the screen HQ is using is the owner taking over, and stops it. HQ clicking
        // its own page can only stop itself this way.
        if let Some(host) = clicked_screen(request.uri().path()) {
            hq_tools::computer_screen::take_over(host);
        }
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
mod tests;
