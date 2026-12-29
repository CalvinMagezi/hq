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
    /// The model is not one this account can use there, or no longer exists: another one is the fix.
    Model,
    /// The account is out of credit: it will not fix itself.
    Credit,
    /// The request is longer than the model can read.
    TooLong,
    /// The service turned this request down: the same message there gets the same answer.
    Refused,
    /// The service failed on its side.
    Service,
    /// Anything else.
    Unknown,
}

fn classify(error: &str) -> Cause {
    let e = error.to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| e.contains(w));
    // Order matters. The classes the error types name outright come first, because the provider's
    // own words after them can mention anything. A stalled stream is wrapped as "transient error",
    // and a context overflow can mention a token limit that is not a payment problem.
    if has(&["auth error (402)"]) {
        Cause::Credit
    } else if has(&[
        "model_not_supported",
        "model_not_available",
        "unsupported_api_for_model",
        "request refused (404)",
    ]) {
        Cause::Model
    } else if has(&["request refused ("]) {
        Cause::Refused
    } else if has(&[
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

/// Whether the same request is likely to work in a little while: the link or the service failed,
/// not the key, the credit or the request.
pub(crate) fn passes(error: &str) -> bool {
    matches!(
        classify(error),
        Cause::Connection | Cause::Busy | Cause::Service
    )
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
        Cause::Model => (
            "The AI service does not offer the chosen model to this account.",
            "Pick another model in Settings.",
        ),
        Cause::Credit => (
            "The AI service says the account is out of credit.",
            "Top it up, or pick another model in Settings.",
        ),
        Cause::TooLong => (
            "That is more than the model can read at once.",
            "Try a shorter message, or pick a model that reads more in Settings.",
        ),
        Cause::Refused => (
            "The AI service turned this message down.",
            "Try saying it another way, or pick another model in Settings.",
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
                "backend auth error: auth error (402): You have used all your premium requests",
                Cause::Credit,
            ),
            (
                "backend unavailable: request refused (400): connection id is not valid",
                Cause::Refused,
            ),
            (
                "backend auth error: auth error (400): model_not_supported: The requested model is not supported",
                Cause::Model,
            ),
            (
                "backend unavailable: request refused (404): model 'x' not found",
                Cause::Model,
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
