//! A failed turn, in words for the owner.
//!
//! The error behind a failed turn is written for a developer ("backend transient error: network
//! error: stalled: ..."). The owner reads the reply that was saved, so the saved reply and the
//! error shown beside it say what happened and what to do next, and nothing else. The error
//! itself stays in the log, where [`plain`]'s callers put it.
//!
//! The classes come from the words the error types print (`LlmError`, `BackendError`), the one
//! thing every layer between the provider and here keeps. A weak mobile link is the case this was
//! written for, so a dropped or stalled connection is told apart from a refusal.

/// What went wrong, as far as the error's own words say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cause {
    /// The link dropped, stalled or never answered: waiting for signal is the fix.
    Connection,
    /// The service is limiting requests or is overloaded: waiting a little is the fix.
    Busy,
    /// The key was turned down: it will not fix itself.
    Key,
    /// The account is out of credit: it will not fix itself.
    Credit,
    /// The request is longer than the model can read.
    TooLong,
    /// The service failed on its side.
    Service,
    /// Anything else.
    Unknown,
}

/// The HTTP status a streaming reader reports as "Invalid status code: 500 Internal Server Error".
/// An OpenAI-compatible stream wraps it as a "network error", but the service did answer: the status
/// says whose problem it is, and "your signal" is the wrong thing to tell the owner about a 500.
fn status_of(e: &str) -> Option<u16> {
    let rest = e.split("invalid status code:").nth(1)?;
    rest.trim_start().get(..3)?.parse().ok()
}

fn classify(error: &str) -> Cause {
    let e = error.to_ascii_lowercase();
    if let Some(status) = status_of(&e) {
        match status {
            401 | 403 => return Cause::Key,
            402 => return Cause::Credit,
            408 => return Cause::Connection,
            413 => return Cause::TooLong,
            429 => return Cause::Busy,
            500..=599 => return Cause::Service,
            // Any other refusal is the request's fault, not the link's.
            400..=499 => return Cause::Unknown,
            _ => {}
        }
    }
    let has = |words: &[&str]| words.iter().any(|w| e.contains(w));
    // Order matters: a stalled stream is wrapped as "transient error", and a context overflow
    // can mention a token limit that is not a payment problem.
    if has(&[
        "context overflow",
        "context window",
        "maximum context",
        "too many tokens",
    ]) {
        Cause::TooLong
    } else if has(&[
        "stalled",
        "timed out",
        "timeout",
        "connection",
        "network",
        "transport",
        "truncated",
        "ended before",
        "error sending request",
        "dns",
        "unreachable",
        "broken pipe",
        "reset by peer",
    ]) {
        Cause::Connection
    } else if has(&["rate limit", "overloaded"]) {
        Cause::Busy
    } else if has(&["payment", "credit", "quota", "insufficient"]) {
        Cause::Credit
    } else if has(&[
        "auth error",
        "unauthorized",
        "invalid api key",
        "backend auth",
    ]) {
        Cause::Key
    } else if has(&[
        "server error",
        "transient error",
        "bad gateway",
        "service unavailable",
    ]) {
        Cause::Service
    } else {
        Cause::Unknown
    }
}

/// The owner's words for a failed turn: what happened, then what to do. `kept` is true when part
/// of the reply was already written and stays in the chat.
pub fn plain(error: &str, kept: bool) -> String {
    let (what, next) = match classify(error) {
        Cause::Connection => (
            "The connection dropped before the reply finished.",
            "Send it again when your signal is back.",
        ),
        Cause::Busy => (
            "The AI service is busy right now.",
            "Try again in a minute.",
        ),
        Cause::Key => (
            "The AI service did not accept HQ's key.",
            "Check the model and key in Settings.",
        ),
        Cause::Credit => (
            "The AI service says the account is out of credit.",
            "Top it up, or pick another model in Settings.",
        ),
        Cause::TooLong => (
            "That is more than the model can read at once.",
            "Try a shorter message, or pick a model that reads more in Settings.",
        ),
        Cause::Service => (
            "The AI service had a problem on its side.",
            "Try again in a moment.",
        ),
        Cause::Unknown => (
            "The reply stopped before it finished.",
            "Try again. If it keeps happening, tell HQ what you were doing.",
        ),
    };
    if kept {
        format!("{what} What was written so far is kept. {next}")
    } else {
        format!("{what} {next}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stalled_stream_is_a_connection_problem_not_a_server_one() {
        let e = "backend transient error: network error: stalled: the AI service sent nothing for 120 s";
        assert_eq!(classify(e), Cause::Connection);
        assert!(plain(e, false).contains("signal"));
    }

    #[test]
    fn the_usual_provider_errors_each_get_their_own_next_step() {
        let cases = [
            (
                "network error: connection error: error sending request for url",
                Cause::Connection,
            ),
            (
                "network error: OpenAI stream ended before a finish_reason (truncated response)",
                Cause::Connection,
            ),
            (
                "backend truncated: backend stream ended without a completion marker",
                Cause::Connection,
            ),
            (
                "backend transient error: rate limited (retry after 3s)",
                Cause::Busy,
            ),
            ("provider overloaded", Cause::Busy),
            (
                "backend auth error: auth error (401): Unauthorized",
                Cause::Key,
            ),
            (
                "auth error (402): Model requires payment or insufficient credits",
                Cause::Credit,
            ),
            ("context overflow: maximum context length", Cause::TooLong),
            ("server error (503): upstream said no", Cause::Service),
            (
                "network error: Invalid status code: 500 Internal Server Error",
                Cause::Service,
            ),
            (
                "backend transient error: network error: Invalid status code: 429 Too Many Requests",
                Cause::Busy,
            ),
            (
                "network error: Invalid status code: 401 Unauthorized",
                Cause::Key,
            ),
            (
                "network error: Invalid status code: 402 Payment Required",
                Cause::Credit,
            ),
            (
                "network error: Invalid status code: 400 Bad Request",
                Cause::Unknown,
            ),
            ("something nobody planned for", Cause::Unknown),
        ];
        for (error, cause) in cases {
            assert_eq!(classify(error), cause, "{error}");
        }
    }

    #[test]
    fn the_words_never_carry_the_error_itself() {
        let raw = "backend transient error: network error: connection error: error sending request for url (https://openrouter.ai/api/v1/chat/completions)";
        for kept in [false, true] {
            let words = plain(raw, kept);
            for leak in ["openrouter", "backend", "error sending", "https://"] {
                assert!(!words.contains(leak), "{words}");
            }
        }
    }

    #[test]
    fn a_reply_that_was_partly_written_says_it_is_kept() {
        assert!(plain("network error: stalled", true).contains("kept"));
        assert!(!plain("network error: stalled", false).contains("kept"));
    }
}
