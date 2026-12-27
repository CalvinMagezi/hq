//! What a provider's error answer means.
//!
//! Every wire (chat completions, Responses, Anthropic Messages) sends errors in nearly the same
//! shape, `{"error": {"code" or "type", "message"}}`, and what HQ does next depends only on what
//! the error means: wait and try again, make room, try another backend, or tell the owner. One
//! classifier decides that, so an answer means the same whichever wire it came over.

use std::time::Duration;

use reqwest::header::HeaderMap;
use serde_json::Value;

use crate::provider::LlmError;

/// Longest part of a provider's own words kept in an error.
const MAX_MESSAGE_BYTES: usize = 300;

/// Codes meaning "this credential or backend cannot serve this model": another backend may.
const MODEL_UNAVAILABLE_CODES: &[&str] = &[
    "unsupported_api_for_model",
    "model_not_supported",
    MODEL_FLAP_CODE,
];

/// Copilot's entitlement check answers this at random for models the seat does have, so callers
/// may ask again before they believe it.
pub(crate) const MODEL_FLAP_CODE: &str = "model_not_available_for_integrator";

/// Codes meaning the prompt is longer than the model reads.
const OVERFLOW_CODES: &[&str] = &[
    "context_length_exceeded",
    "model_max_prompt_tokens_exceeded",
    "request_too_large",
];

/// Phrases meaning the same, for providers that send no code. Lower case.
const OVERFLOW_PHRASES: &[&str] = &[
    "too many tokens",
    "maximum context",
    "context length",
    "context window",
    "context size",
    "token limit",
    "prompt is too long",
    "input is too long",
    "prompt token count",
    "input token count",
    "maximum number of tokens",
];

/// Codes meaning the account ran out of what it paid for: waiting does not help.
const OUT_OF_CREDIT_CODES: &[&str] = &[
    "insufficient_quota",
    "quota_exceeded",
    "billing_error",
    // The owner's ChatGPT plan, or the limit they set on HQ's share of it, is used up.
    "subscription_sharing_usage_limit_exceeded",
];

/// The error's code and message, wherever the provider put them.
struct Parsed {
    code: String,
    message: String,
}

fn parse(body: &str) -> Parsed {
    let text = body.trim();
    let json: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    let error = match json.get("error") {
        Some(e) if !e.is_null() => e,
        _ => &json,
    };
    let word = |v: &Value| match v {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    };
    // `type` on an SSE event is the event's own name ("error"), not a class.
    let code = error
        .get("code")
        .and_then(word)
        .or_else(|| error.get("type").and_then(word))
        .filter(|c| c != "error")
        .unwrap_or_default();
    let message = error
        .get("message")
        .and_then(Value::as_str)
        .or_else(|| error.as_str())
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .unwrap_or(text);
    Parsed {
        code,
        message: message[..message.floor_char_boundary(MAX_MESSAGE_BYTES)].to_string(),
    }
}

/// The status an error sent inside a 200 answer or a running stream stands for.
fn status_of(parsed: &Parsed) -> u16 {
    if let Ok(status) = parsed.code.parse::<u16>()
        && (400..600).contains(&status)
    {
        return status;
    }
    let code = parsed.code.as_str();
    let message = parsed.message.to_ascii_lowercase();
    if code.starts_with("rate_limit") || message.contains("rate limit") {
        429
    } else if code.starts_with("overloaded")
        || message.contains("overloaded")
        // A ChatGPT plan whose usage cannot be read right now.
        || matches!(
            code,
            "subscription_sharing_usage_unavailable" | "subscription_sharing_user_unavailable"
        )
    {
        529
    } else if code == "subscription_sharing_user_not_eligible" {
        403
    } else if matches!(
        code,
        "authentication_error" | "permission_error" | "invalid_api_key"
    ) {
        401
    } else if code.starts_with("invalid_") || is_overflow(parsed) {
        400
    } else {
        500
    }
}

fn is_overflow(parsed: &Parsed) -> bool {
    let message = parsed.message.to_ascii_lowercase();
    OVERFLOW_CODES.contains(&parsed.code.as_str())
        || OVERFLOW_PHRASES.iter().any(|p| message.contains(p))
}

/// Classify an error answer. `status` is `None` for an error that came inside a 200 answer or a
/// running stream, where the error itself is all there is to go by.
pub(crate) fn classify(status: Option<u16>, retry_after: Option<Duration>, body: &str) -> LlmError {
    let parsed = parse(body);
    let status = status.unwrap_or_else(|| status_of(&parsed));
    let code = parsed.code.as_str();
    if MODEL_UNAVAILABLE_CODES.contains(&code) {
        return LlmError::Auth {
            status,
            message: format!("{code}: {}", parsed.message),
        };
    }
    if OUT_OF_CREDIT_CODES.contains(&code) {
        return LlmError::Auth {
            status: 402,
            message: parsed.message,
        };
    }
    let message = if parsed.message.is_empty() {
        "no reason given".to_string()
    } else {
        parsed.message.clone()
    };
    match status {
        429 => LlmError::RateLimit { retry_after },
        529 => LlmError::Overloaded,
        401..=403 => LlmError::Auth { status, message },
        413 => LlmError::ContextOverflow { message },
        400..=499 if is_overflow(&parsed) => LlmError::ContextOverflow { message },
        500..=599 if code.starts_with("overloaded") => LlmError::Overloaded,
        500..=599 => LlmError::ServerError { status, message },
        _ => LlmError::Refused { status, message },
    }
}

/// How long the provider asked callers to wait, from `retry-after-ms` or `retry-after` (seconds).
/// A date is ignored: no provider HQ talks to sends one.
pub(crate) fn retry_after(headers: &HeaderMap) -> Option<Duration> {
    let number = |name: &str| -> Option<f64> {
        let n: f64 = headers.get(name)?.to_str().ok()?.trim().parse().ok()?;
        (n.is_finite() && (0.0..=1e9).contains(&n)).then_some(n)
    };
    number("retry-after-ms")
        .map(|ms| Duration::from_secs_f64(ms / 1000.0))
        .or_else(|| number("retry-after").map(Duration::from_secs_f64))
}

/// Read a failed response to its end and classify it.
pub(crate) async fn from_response(resp: reqwest::Response) -> LlmError {
    let status = resp.status().as_u16();
    let wait = retry_after(resp.headers());
    let body = resp.text().await.unwrap_or_default();
    classify(Some(status), wait, &body)
}

/// A reply the service's own filter stopped. It comes with a 200, inside the answer.
pub(crate) fn filtered() -> LlmError {
    LlmError::Refused {
        status: 200,
        message: "stopped by the service's content filter".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn label(e: &LlmError) -> &'static str {
        match e {
            LlmError::RateLimit { .. } => "RateLimit",
            LlmError::Overloaded => "Overloaded",
            LlmError::Auth { status: 402, .. } => "Credit",
            LlmError::Auth { .. } => "Auth",
            LlmError::ContextOverflow { .. } => "ContextOverflow",
            LlmError::ServerError { .. } => "ServerError",
            LlmError::Refused { .. } => "Refused",
            LlmError::Network(_) => "Network",
            LlmError::Other(_) => "Other",
        }
    }

    #[test]
    fn a_failed_answer_is_classified_by_status_code_and_words() {
        let cases: &[(u16, &str, &str)] = &[
            (429, "slow down", "RateLimit"),
            (
                429,
                r#"{"error":{"code":"insufficient_quota","message":"You exceeded your quota"}}"#,
                "Credit",
            ),
            (529, "busy", "Overloaded"),
            (401, "bad key", "Auth"),
            (402, "pay", "Credit"),
            (403, "forbidden", "Auth"),
            (400, "too many tokens", "ContextOverflow"),
            (400, "Maximum context length is 8192", "ContextOverflow"),
            (400, "token limit reached", "ContextOverflow"),
            (413, "", "ContextOverflow"),
            // Copilot's own words for a chat that grew past its cap.
            (
                400,
                r#"{"error":{"message":"prompt token count of 215034 exceeds the limit of 200000","code":"model_max_prompt_tokens_exceeded"}}"#,
                "ContextOverflow",
            ),
            // Gemini's.
            (
                400,
                r#"{"error":{"code":400,"message":"The input token count (1234567) exceeds the maximum number of tokens allowed (1048576)."}}"#,
                "ContextOverflow",
            ),
            // Anthropic's.
            (
                400,
                r#"{"type":"error","error":{"type":"invalid_request_error","message":"prompt is too long: 210000 tokens > 200000 maximum"}}"#,
                "ContextOverflow",
            ),
            (
                400,
                r#"{"error":{"code":"model_not_supported","message":"no"}}"#,
                "Auth",
            ),
            // Too large, but not too long: making room in the chat would not help.
            (400, "image exceeds the maximum size of 5 MB", "Refused"),
            // The word "context" alone says nothing about length.
            (400, "unknown field `context`", "Refused"),
            (400, "bad request", "Refused"),
            (418, "teapot", "Refused"),
            (500, "boom", "ServerError"),
            (503, "unavailable", "ServerError"),
        ];
        for &(status, body, want) in cases {
            assert_eq!(
                label(&classify(Some(status), None, body)),
                want,
                "{status} {body}"
            );
        }
    }

    #[test]
    fn an_error_inside_a_stream_is_classified_by_what_it_says() {
        let cases: &[(&str, &str)] = &[
            (
                r#"{"error":{"code":429,"message":"slow down"}}"#,
                "RateLimit",
            ),
            (
                r#"{"error":{"code":502,"message":"upstream"}}"#,
                "ServerError",
            ),
            (
                r#"{"type":"error","error":{"type":"overloaded_error","message":"x"}}"#,
                "Overloaded",
            ),
            (
                r#"{"type":"error","code":"rate_limit_exceeded","message":"x"}"#,
                "RateLimit",
            ),
            (
                r#"{"type":"error","code":"context_length_exceeded","message":"x"}"#,
                "ContextOverflow",
            ),
            (
                r#"{"type":"error","error":{"type":"api_error","message":"x"}}"#,
                "ServerError",
            ),
            (r#"{"error":"Rate limit reached"}"#, "RateLimit"),
            (r#"{"type":"error","message":"odd"}"#, "ServerError"),
        ];
        for &(body, want) in cases {
            assert_eq!(label(&classify(None, None, body)), want, "{body}");
        }
    }

    #[test]
    fn only_a_refusal_the_same_request_would_get_again_is_not_transient() {
        let refused = classify(Some(400), None, "bad request");
        assert!(!refused.is_transient() && refused.fails_over());
        let outage = classify(Some(503), None, "");
        assert!(outage.is_transient() && outage.fails_over());
        let overflow = classify(Some(413), None, "");
        assert!(!overflow.is_transient() && !overflow.fails_over());
    }

    #[test]
    fn the_providers_words_are_kept_and_cut_on_a_char_boundary() {
        let body = r#"{"error":{"message":" Enable it in Settings "}}"#;
        assert_eq!(
            classify(Some(403), None, body).to_string(),
            "auth error (403): Enable it in Settings"
        );
        let long = format!("x{}", "错".repeat(200));
        assert!(!long.is_char_boundary(MAX_MESSAGE_BYTES));
        let cut = classify(Some(400), None, &long).to_string();
        assert!(cut.contains("x错") && cut.len() < 400, "{cut}");
        assert!(
            classify(Some(500), None, "")
                .to_string()
                .contains("no reason")
        );
    }

    #[test]
    fn the_wait_a_provider_asks_for_is_read_in_seconds_or_milliseconds() {
        let headers = |pairs: &[(&'static str, &'static str)]| {
            let mut h = HeaderMap::new();
            for (k, v) in pairs {
                h.insert(*k, v.parse().unwrap());
            }
            h
        };
        let secs = |s| Some(Duration::from_secs(s));
        assert_eq!(retry_after(&headers(&[("retry-after", "7")])), secs(7));
        assert_eq!(
            retry_after(&headers(&[
                ("retry-after", "9"),
                ("retry-after-ms", "2000")
            ])),
            secs(2)
        );
        for odd in ["", "-1", "soon", "inf", "Wed, 21 Oct 2026 07:28:00 GMT"] {
            assert_eq!(retry_after(&headers(&[("retry-after", odd)])), None);
        }
    }
}
