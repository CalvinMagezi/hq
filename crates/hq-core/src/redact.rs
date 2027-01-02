//! Backstop redaction for secrets before text leaves the process or lands in a store.

use regex::Regex;
use std::ops::Range;
use std::sync::LazyLock;

/// Key shapes recognised by a fixed prefix. One list for this redaction and for the paste guard on
/// web and phone, which get it generated (`tests/secret_shapes_generated.rs`). Keep to syntax that
/// Rust, JavaScript and Java read the same way: no inline flags, no `/`.
///
/// In order: `sk-` keys (OpenRouter `sk-or-v1-` and Anthropic `sk-ant-api03-` carry dashes), GitHub
/// classic and fine-grained tokens, AWS access keys, HQ's own secrets (a prefix and 64 hex: web
/// device tokens `hqw_`, paired devices' MCP keys `hqd_`, launched agents' session tokens `hqs_`,
/// the connector's `hqo_`, `hqr_`, `hqc_` and task lease tokens `hql_`; app notes keys `hqx_` with their
/// 12 hex id), Stripe live secret keys,
/// Google API keys, Slack tokens, and Telegram bot tokens (`<bot id>:<35 characters>`, also inside
/// `api.telegram.org/bot<token>/`, so no word boundary in front). Then GitLab, Hugging Face and npm
/// tokens, Google sign-in tokens and client secrets, Groq, xAI and Perplexity keys, Tailscale keys,
/// Supabase tokens and secret keys, and Stripe webhook secrets.
pub const KEY_SHAPES: [&str; 22] = [
    r"\bsk-[A-Za-z0-9][A-Za-z0-9_-]{15,}",
    r"ghp_[A-Za-z0-9]{20,}",
    r"gh[oprsu]_[A-Za-z0-9]{20,}",
    r"A[KS]IA[0-9A-Z]{16}",
    r"github_pat_[A-Za-z0-9_]{22,}",
    r"\bhq(?:[cdlorsw]_|x_[0-9a-f]{12}_)[0-9a-f]{64}",
    r"\b[sr]k_live_[A-Za-z0-9]{16,}",
    r"\bAIza[0-9A-Za-z_-]{35}",
    r"\bxox[abprs]-[A-Za-z0-9-]{10,}",
    r"[0-9]{8,10}:[A-Za-z0-9_-]{35}",
    r"\bglpat-[A-Za-z0-9_-]{20,}",
    r"\bhf_[A-Za-z0-9]{30,}",
    r"\bnpm_[A-Za-z0-9]{36}",
    r"\bya29\.[A-Za-z0-9_-]{20,}",
    r"\bGOCSPX-[A-Za-z0-9_-]{20,}",
    r"\bgsk_[A-Za-z0-9]{40,}",
    r"\bxai-[A-Za-z0-9]{40,}",
    r"\bpplx-[A-Za-z0-9]{40,}",
    r"\btskey-[a-z]+-[A-Za-z0-9]{8,}(?:-[A-Za-z0-9]+)?",
    r"\bsbp_[0-9a-f]{40}",
    r"\bsb_secret_[A-Za-z0-9_-]{20,}",
    r"\bwhsec_[A-Za-z0-9+=]{24,}",
];

/// Shapes only the paste guard stops: a signed web token, and Stripe test and publishable keys.
/// Server redaction leaves them alone.
pub const PASTE_SHAPES: [&str; 2] = [
    r"\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}",
    r"\b[spr]k_(?:live|test)_[A-Za-z0-9]{16,}",
];

/// Discord-bot-token shape: base64.base64.base64 with a short middle segment
/// (this is the pattern that leaked in FR-008). Captures the outer two
/// segments so `redact_secrets` can additionally require each to contain a
/// digit — without that, this matches any three dot-separated runs of
/// word-ish characters with a 6-char middle run, which is common in dotted
/// module paths and hyphenated identifiers (`render`, `signal`, `common`,
/// `parser`, `config` are all 6 letters). Requiring a digit in each outer
/// run is expressible without lookahead (unsupported by this crate's
/// non-backtracking engine) by checking the captured groups in Rust instead
/// of in the pattern.
pub const BOT_TOKEN_SHAPE: &str = r"([A-Za-z0-9_-]{20,})\.([A-Za-z0-9_-]{6})\.([A-Za-z0-9_-]{20,})";

static BOT_TOKEN_PATTERN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(BOT_TOKEN_SHAPE).expect("static secret pattern must compile"));

/// [`KEY_SHAPES`] plus the Bearer header and PEM key blocks, which the paste guards handle their own
/// way. The Bearer pattern sits at [`BEARER_AT`].
static SECRET_PATTERNS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    let mut shapes: Vec<&str> = KEY_SHAPES.to_vec();
    shapes.insert(
        BEARER_AT,
        r"(?i)(?:bearer|authorization:\s*bearer)\s+([A-Za-z0-9._~+/-]{16,}=*)",
    );
    shapes.insert(
        BEARER_AT + 1,
        r"(?s)-----BEGIN [A-Z ]*PRIVATE KEY-----.*?-----END [A-Z ]*PRIVATE KEY-----",
    );
    // A private key header whose block was cut short (the full-block pattern needs both ends).
    shapes.push(r"-----BEGIN [A-Z ]*PRIVATE KEY-----");
    shapes
        .into_iter()
        .map(|p| Regex::new(p).expect("static secret pattern must compile"))
        .collect()
});

/// After `sk-`, the two GitHub classic shapes and AWS, so those leave the word `Bearer` in place.
const BEARER_AT: usize = 4;

/// `NAME_API_KEY=value` or `name_token: value`: the name stays so the line is
/// still readable, the value goes. The separator must follow the name directly,
/// so counters such as `max_tokens: 4096` are left alone.
static SECRET_ASSIGNMENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)\b([A-Z0-9_]*(?:API_?KEY|TOKEN|SECRET|PASSWORD|PASSWD|PASSPHRASE|(?:PRIVATE|SECRET|ACCESS)_KEY))(["']?\s*[:=]\s*)(["']?)([^\s"']{8,})"#,
    )
    .expect("static assignment pattern must compile")
});

/// The password in `scheme://user:password@host`, as database addresses carry it. The name and the
/// host stay, so the line still says what was connected to.
static URL_PASSWORD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\b([a-z][a-z0-9+.-]*://[^\s/:@"'<>]*:)([^\s/@"'<>]+)@"#)
        .expect("static pattern must compile")
});

/// Replace anything matching a known secret shape with a placeholder, applied to anything pulled
/// from a transcript before it is written to `_pending/`. FR-008: this module stores raw transcript
/// slices, and a live Discord bot token was captured verbatim (mode 0644) via this exact path. Not a
/// substitute for not copying transcripts at all: a pattern-based backstop, not a guarantee.
/// ponytail: known shapes only ([`KEY_SHAPES`], [`BOT_TOKEN_SHAPE`], Bearer headers, PEM blocks,
/// passwords in addresses and secret assignments); a novel secret shape slips through. Upgrade to entropy-based detection if
/// that proves insufficient in practice.
pub fn redact_secrets(text: &str) -> String {
    let mut out = BOT_TOKEN_PATTERN
        .replace_all(text, |caps: &regex::Captures| {
            if bot_token_part(&caps[1]) && bot_token_part(&caps[3]) {
                "[REDACTED]".to_string()
            } else {
                caps[0].to_string()
            }
        })
        .into_owned();
    for pattern in SECRET_PATTERNS.iter() {
        out = pattern.replace_all(&out, "[REDACTED]").into_owned();
    }
    let out = URL_PASSWORD.replace_all(&out, "${1}[REDACTED]@");
    SECRET_ASSIGNMENT
        .replace_all(&out, "$1$2$3[REDACTED]")
        .into_owned()
}

/// Whether `text` contains something shaped like a real credential: a key with a
/// known prefix, a private key block, a bot token, or an assignment whose value
/// is long and mixes letters with digits. Narrower than [`redact_secrets`], which
/// also rewrites `token: expired`-style prose; this one is for deciding whether
/// to refuse sending text out, where a false positive blocks legitimate work.
pub fn looks_like_credential(text: &str) -> bool {
    !credential_spans(text).is_empty()
}

/// Every credential-shaped piece of `text` that [`looks_like_credential`] reacts to, so a caller
/// can tell a credential that was already there (a test fixture) from one that was added.
pub fn credential_spans(text: &str) -> Vec<String> {
    const CREDENTIAL_MIN_LEN: usize = 16;
    let credential_like = |value: &str| {
        value.len() >= CREDENTIAL_MIN_LEN
            && value.bytes().any(|b| b.is_ascii_digit())
            && value.bytes().any(|b| b.is_ascii_alphabetic())
    };
    let mut spans: Vec<String> = SECRET_PATTERNS
        .iter()
        .enumerate()
        // The Bearer pattern also matches ordinary words after "bearer".
        .filter(|(i, _)| *i != BEARER_AT)
        .flat_map(|(_, p)| p.find_iter(text).map(|m| m.as_str().to_string()))
        .collect();
    let bot_tokens = BOT_TOKEN_PATTERN
        .captures_iter(text)
        .filter(|c| bot_token_part(&c[1]) && bot_token_part(&c[3]));
    spans.extend(bot_tokens.map(|c| c[0].to_string()));
    let assigned = SECRET_ASSIGNMENT
        .captures_iter(text)
        .filter(|c| credential_like(&c[4]));
    spans.extend(assigned.map(|c| c[4].to_string()));
    let in_addresses = URL_PASSWORD
        .captures_iter(text)
        .filter(|c| credential_like(&c[2]));
    spans.extend(in_addresses.map(|c| c[2].to_string()));
    let bearers = BEARER_VALUE
        .captures_iter(text)
        .filter(|c| credential_like(&c[1]));
    spans.extend(bearers.map(|c| c[1].to_string()));
    spans
}

fn bot_token_part(value: &str) -> bool {
    value.bytes().any(|b| b.is_ascii_digit()) && value.bytes().any(|b| b.is_ascii_uppercase())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SecretShape<'a> {
    ApiKey,
    Token,
    PrivateKey,
    UrlPassword,
    Assignment(&'a str),
}

/// All shapes redaction covers, with byte ranges for the values alone.
pub(crate) fn secret_value_spans(text: &str) -> Vec<(SecretShape<'_>, Range<usize>)> {
    let mut spans = Vec::new();
    for (index, pattern) in SECRET_PATTERNS.iter().enumerate() {
        if index == BEARER_AT {
            spans.extend(
                pattern
                    .captures_iter(text)
                    .map(|c| (SecretShape::Token, c.get(1).unwrap().range())),
            );
        } else {
            spans.extend(
                pattern
                    .find_iter(text)
                    .map(|m| (key_shape(index), m.range())),
            );
        }
    }
    spans.extend(
        BOT_TOKEN_PATTERN
            .captures_iter(text)
            .filter(|c| bot_token_part(&c[1]) && bot_token_part(&c[3]))
            .map(|c| (SecretShape::Token, c.get(0).unwrap().range())),
    );
    spans.extend(
        URL_PASSWORD
            .captures_iter(text)
            .map(|c| (SecretShape::UrlPassword, c.get(2).unwrap().range())),
    );
    spans.extend(SECRET_ASSIGNMENT.captures_iter(text).map(|c| {
        (
            SecretShape::Assignment(c.get(1).unwrap().as_str()),
            c.get(4).unwrap().range(),
        )
    }));
    spans
}

fn key_shape(index: usize) -> SecretShape<'static> {
    if index == BEARER_AT + 1 || index == KEY_SHAPES.len() + 2 {
        return SecretShape::PrivateKey;
    }
    let key_index = if index < BEARER_AT { index } else { index - 2 };
    // These positions in KEY_SHAPES identify provider tokens.
    const TOKEN_SHAPES: [usize; 11] = [1, 2, 4, 5, 8, 9, 10, 11, 12, 13, 19];
    if TOKEN_SHAPES.contains(&key_index) {
        SecretShape::Token
    } else {
        SecretShape::ApiKey
    }
}

/// The value after `Bearer`, for [`looks_like_credential`].
static BEARER_VALUE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bbearer\s+([A-Za-z0-9][A-Za-z0-9._~+/-]{19,}=*)")
        .expect("static pattern must compile")
});

const PLACEHOLDER: &str = "[REDACTED]";
const SECRET_KEY_SUFFIXES: [&str; 8] = [
    "api_key",
    "token",
    "secret",
    "password",
    "passwd",
    "passphrase",
    "private_key",
    "secret_key",
];

/// What is safe to log about a shell command: the program, the number of
/// arguments, the length and the number of leading `NAME=value` assignments.
/// No argument text is logged at all, because credentials appear in every
/// shape (`curl -u user:pw`, `mysql -pSECRET`, `-H 'X-Api-Key: ..'`, URL userinfo).
pub fn loggable_command(command: &str) -> String {
    let mut rest = command.trim_start();
    let mut assignments = 0;
    while let Some((word, tail)) = rest.split_once(char::is_whitespace).or(Some((rest, ""))) {
        if !is_env_assignment(word) {
            break;
        }
        assignments += 1;
        rest = tail.trim_start();
    }
    let mut words = rest.split_whitespace();
    let program = redact_secrets(words.next().unwrap_or(""));
    let args = words.count();
    format!(
        "{program} (len {}, {args} arg(s), {assignments} env assignment(s))",
        command.len()
    )
}

fn is_env_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty()
            && !name.starts_with(|c: char| c.is_ascii_digit())
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

/// Whether a config key names a secret value. `*_env` and `*_ref` keys hold the
/// name of a variable or secret, not the secret itself.
fn is_secret_key(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    !(key.ends_with("_env") || key.ends_with("_ref"))
        && SECRET_KEY_SUFFIXES.iter().any(|s| key.ends_with(s))
}

fn redact_value(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, v) in map.iter_mut() {
                if is_secret_key(key) && v.is_string() {
                    *v = serde_json::Value::String(PLACEHOLDER.into());
                } else {
                    redact_value(v);
                }
            }
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(redact_value),
        _ => {}
    }
}

/// `Debug` body for a config type that holds credentials: its serialized form
/// with every secret-named string replaced. Use as `fmt_redacted(self, "Name", f)`
/// so a stray `{:?}` or `?config` in a log call cannot leak a key.
pub fn fmt_redacted<T: serde::Serialize>(
    value: &T,
    name: &str,
    f: &mut std::fmt::Formatter<'_>,
) -> std::fmt::Result {
    match serde_json::to_value(value) {
        Ok(mut v) => {
            redact_value(&mut v);
            write!(f, "{name} {v}")
        }
        Err(_) => write!(f, "{name} {{ <unprintable> }}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_common_key_shapes_are_credentials() {
        let google = format!(
            "AIza{}",
            "A1b2C3d4E5".repeat(4).chars().take(35).collect::<String>()
        );
        for text in [
            format!("sk_live_{}", "a1B2".repeat(6)),
            google,
            format!("xoxb-{}", "1234-abcd-".repeat(2)),
            "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXk".to_string(),
        ] {
            assert!(looks_like_credential(&text), "{text}");
        }
        assert!(!looks_like_credential(
            "let api_key = std::env::var(\"API_KEY\")?;"
        ));
        assert!(
            looks_like_credential(&format!(r#"{{"api_key": "{}"}}"#, "a1b2c3d4e5".repeat(2))),
            "the JSON form"
        );
    }

    #[test]
    fn keys_of_other_services_are_credentials() {
        let body = "a1B2c3D4".repeat(8);
        for (prefix, len) in [
            ("glpat-", 20),
            ("hf_", 34),
            ("npm_", 36),
            ("ya29.", 60),
            ("GOCSPX-", 28),
            ("gsk_", 52),
            ("xai-", 60),
            ("pplx-", 48),
            ("tskey-auth-", 12),
            ("sb_secret_", 30),
            ("whsec_", 32),
        ] {
            let key = format!("{prefix}{}", &body[..len]);
            assert_eq!(
                redact_secrets(&format!("use {key} now")),
                "use [REDACTED] now",
                "{prefix}"
            );
            assert!(looks_like_credential(&key), "{prefix}");
        }
        for word in [
            "npm_config_registry",
            "hf_transfer",
            "the glpat- prefix",
            "xai-grok",
        ] {
            assert_eq!(redact_secrets(word), word);
        }
    }

    #[test]
    fn a_password_inside_an_address_goes_and_the_address_stays() {
        let url = |password: &str| format!("postgres://app:{password}@db.example.com:5432/main");
        assert_eq!(redact_secrets(&url("hunter2")), url("[REDACTED]"));
        assert!(looks_like_credential(&url(&"a1b2".repeat(5))));
        assert!(
            !looks_like_credential(&url("postgres")),
            "a local default does not block sending text out"
        );
        for plain in [
            "https://example.com:8443/a@b",
            "http://127.0.0.1:5678/x and me@example.com",
            "ssh://git@example.com:22/x.git",
        ] {
            assert_eq!(redact_secrets(plain), plain);
        }
    }

    #[test]
    fn a_fine_grained_github_token_is_a_credential() {
        let token = format!("github_pat_{}", "11ABCDEFG0123456789_abcdefghijklmnop");
        assert!(looks_like_credential(&format!("token = {token}")));
        assert!(!redact_secrets(&token).contains("github_pat_11"));
    }

    #[test]
    fn redacts_known_secret_shapes() {
        assert_eq!(
            redact_secrets(
                "token: MTIzNDU2Nzg5MDEyMzQ1Njc4.AAAAAA.FakeToken0ForRedaction1Test2FakeToken3X done"
            ),
            "token: [REDACTED] done"
        );
        assert_eq!(
            redact_secrets("key sk-abcdefghijklmnopqrstuvwx here"),
            "key [REDACTED] here"
        );
        assert_eq!(
            redact_secrets("plain sentence, nothing secret here"),
            "plain sentence, nothing secret here"
        );
    }

    #[test]
    fn redacts_hq_web_device_tokens() {
        let token = format!("hqw_{}", "0123456789abcdef".repeat(4));
        assert_eq!(
            redact_secrets(&format!(
                "link https://hq.example.ts.net/vault#token={token} ok"
            )),
            "link https://hq.example.ts.net/vault#token=[REDACTED] ok"
        );
        assert!(looks_like_credential(&format!("sent {token}")));
        assert_eq!(redact_secrets("hqw_short"), "hqw_short");
    }

    #[test]
    fn redacts_every_hq_secret_prefix() {
        let hex = "0123456789abcdef".repeat(4);
        for prefix in ["hqd_", "hqo_", "hqr_", "hqs_", "hqc_", "hql_", "hqw_"] {
            let secret = format!("{prefix}{hex}");
            assert_eq!(
                redact_secrets(&format!("key={secret};")),
                "key=[REDACTED];",
                "{prefix}"
            );
            assert!(looks_like_credential(&format!("sent {secret}")), "{prefix}");
        }
        let app_key = format!("hqx_0123456789ab_{hex}");
        assert_eq!(
            redact_secrets(&format!("key={app_key};")),
            "key=[REDACTED];"
        );
        // A different prefix, or one with a short body, is just a word.
        let other = format!("hqx_{hex}");
        assert_eq!(redact_secrets(&other), other);
        assert!(!looks_like_credential("the hqd_ prefix marks device keys"));
    }

    #[test]
    fn redacts_telegram_bot_tokens_bare_and_in_the_api_url() {
        let token = "123456789:AAExampleExampleExampleExample12345";
        let url = format!("https://api.telegram.org/bot{token}/getFile?file_id=x");
        assert_eq!(
            redact_secrets(&url),
            "https://api.telegram.org/bot[REDACTED]/getFile?file_id=x"
        );
        assert_eq!(
            redact_secrets(&format!("token {token}")),
            "token [REDACTED]"
        );
        assert!(looks_like_credential(token));
        // A clock time or a port is not one.
        assert_eq!(
            redact_secrets("at 12:30:45 on :8443"),
            "at 12:30:45 on :8443"
        );
    }

    #[test]
    fn redacts_dashed_provider_keys() {
        let openrouter = format!(
            "key {} end",
            ["sk", "or", "v1", &"a1b2".repeat(16)].join("-")
        );
        assert_eq!(redact_secrets(&openrouter), "key [REDACTED] end");
        let anthropic = format!(
            "key {} end",
            ["sk", "ant", "api03", &"Zx9_".repeat(20)].join("-")
        );
        assert_eq!(redact_secrets(&anthropic), "key [REDACTED] end");
        assert_eq!(
            redact_secrets("a desk-organizer-for-small-offices"),
            "a desk-organizer-for-small-offices"
        );
    }

    #[test]
    fn redacts_values_of_secret_assignments() {
        assert_eq!(
            redact_secrets("OPENROUTER_API_KEY=abcd1234efgh5678"), // gitleaks:allow
            "OPENROUTER_API_KEY=[REDACTED]"
        );
        assert_eq!(
            redact_secrets("  telegram_token: \"123456:ABCdefGHIjkl\""),
            "  telegram_token: \"[REDACTED]\""
        );
        let spaced = "GITHUB_TOKEN = ghx0123456789"; // gitleaks:allow
        assert_eq!(redact_secrets(spaced), "GITHUB_TOKEN = [REDACTED]");
        let config = "openrouter_api_key: sk-or-v1-0123456789abcdef0123456789abcdef0123456789abcdef\nGITHUB_TOKEN=\"ghx_notatypicalshape99\"\nmodel: sonnet"; // gitleaks:allow
        assert_eq!(
            redact_secrets(config),
            "openrouter_api_key: [REDACTED]\nGITHUB_TOKEN=\"[REDACTED]\"\nmodel: sonnet"
        );
        let inline = "OPENROUTER_API_KEY=sk-or-v1-0123456789abcdef0123456789abcdef0123456789abcdef hq doctor"; // gitleaks:allow
        assert_eq!(
            redact_secrets(inline),
            "OPENROUTER_API_KEY=[REDACTED] hq doctor"
        );
        assert_eq!(
            redact_secrets("key is sk-ant-api03-AbCdEf0123456789_AbCdEf0123456789-xyz"),
            "key is [REDACTED]"
        );
        for untouched in [
            "max_tokens: 100",
            "private_key_path: /etc/example/key",
            "max_tokens: 4096",
            "input_token: 1234",
            "password_hint: ask the owner",
        ] {
            assert_eq!(redact_secrets(untouched), untouched);
        }
    }

    #[test]
    fn does_not_redact_dotted_identifiers_or_paths_that_only_look_token_shaped() {
        // Regression: the original bot-token pattern matched any three
        // dot-separated runs of word-ish characters with a 6-char middle
        // run — extremely common in dotted module paths and hyphenated
        // identifiers, none of which are secrets.
        let module_path =
            "python -m anthropic_skills_office_validate.render.docx_schema_validator_module";
        assert_eq!(redact_secrets(module_path), module_path);

        let file_path = "see crates/hq-relay-adapter.protocol-implementation-notes for details";
        assert_eq!(redact_secrets(file_path), file_path);
    }

    #[test]
    fn loggable_command_never_prints_argument_text() {
        let secret_shapes = [
            "curl -u admin:hunter2 https://example.com", // gitleaks:allow
            "mysql -phunter2 -h db",
            "tool --password hunter2",
            "curl -H 'X-Api-Key: abc123' https://example.com",
            concat!("git clone https://user:", "hunter2@host/repo.git"),
            "export TOKEN=hunter2; cmd",
            "GITHUB_TOKEN=ghp_abcdefghijklmnopqrstu1234 MYSQL_PWD=hunter2 gh pr list", // gitleaks:allow
        ];
        for cmd in secret_shapes {
            let out = loggable_command(cmd);
            assert!(
                !out.contains("hunter2") && !out.contains("abc123") && !out.contains("ghp_"),
                "{cmd} -> {out}"
            );
            assert!(out.contains(&format!("len {}", cmd.len())), "{out}");
        }
        assert_eq!(
            loggable_command("GITHUB_TOKEN=x MYSQL_PWD=y gh pr list"),
            "gh (len 37, 2 arg(s), 2 env assignment(s))"
        );
        assert_eq!(
            loggable_command(""),
            " (len 0, 0 arg(s), 0 env assignment(s))"
        );
        assert!(loggable_command("echo a=b").starts_with("echo (len 8, 1 arg(s)"));
    }

    #[test]
    fn secret_keys_are_recognised_but_env_names_are_not() {
        for k in [
            "openrouter_api_key",
            "web_auth_token",
            "discord_token",
            "api_key",
            "client_secret",
            "DB_PASSWORD",
        ] {
            assert!(is_secret_key(k), "{k}");
        }
        for k in [
            "api_key_env",
            "credential_env",
            "secret_ref",
            "max_tokens",
            "model",
        ] {
            assert!(!is_secret_key(k), "{k}");
        }
    }

    #[test]
    fn credential_shapes_are_detected_but_error_message_prose_is_not() {
        for text in [
            "sk-or-v1-0123456789abcdef0123456789abcdef", // gitleaks:allow
            concat!("ghp_", "abcdefghijklmnopqrstuvwxyz0123456789"),
            concat!("key AKIA", "ABCDEFGHIJKLMNOP leaked"),
            "OPENAI_API_KEY=abcd1234efgh5678ijkl", // gitleaks:allow
            "Authorization: Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9", // gitleaks:allow
            "-----BEGIN RSA PRIVATE KEY-----\nMIIB\n-----END RSA PRIVATE KEY-----", // gitleaks:allow
        ] {
            assert!(looks_like_credential(text), "{text}");
        }
        for text in [
            "invalid token: signature has expired",
            "password: incorrect",
            "bearer authentication scheme explained",
            "bearer /api/v1/users/me returns 401",
            "AWS AKIA key rotation best practice",
            "max_tokens: 4096 openai",
            "sk-learn pipeline",
            "API_KEY=changeme_placeholder", // gitleaks:allow
        ] {
            assert!(!looks_like_credential(text), "{text}");
        }
    }
}
