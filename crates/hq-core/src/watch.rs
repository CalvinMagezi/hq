//! What HQ can watch for, without a model call while it waits.
//!
//! One [`Spec`] says what to look at. Some are read by HQ itself (a web page, a site, mail, a
//! computer, a note); the rest only the phone can see (a text message, a notification, the
//! battery). The phone kinds are matched **on the phone**: HQ stores the rule, the phone applies
//! it, and only "watch X fired at T" comes back, never the message.
//!
//! The same JSON is what the chat tool stores, what the sweep reads and what the phone fetches,
//! so a new kind is added here once.

use serde::{Deserialize, Serialize};

/// Longest text a filter may carry (a phrase, a sender, a search).
pub const MAX_FILTER_CHARS: usize = 200;
/// Longest arguments a connected-app watch may repeat.
pub const MAX_INPUT_BYTES: usize = 2000;

/// What the page watch waits for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageWhen {
    /// Any lasting change in the page's text.
    #[default]
    Changes,
    /// A phrase shows up that was not there.
    Appears,
    /// A phrase that was there goes away.
    Disappears,
}

/// Which way a computer watch fires.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComputerWhen {
    #[default]
    Online,
    Offline,
}

/// What the phone's battery watch waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatteryWhen {
    /// The charge drops to `level` percent while not charging.
    Low,
    Unplugged,
    Plugged,
}

/// One thing to watch for. `kind` in the JSON picks the variant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Spec {
    Page {
        url: String,
        #[serde(default)]
        when: PageWhen,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        phrase: Option<String>,
    },
    /// The site stops answering, and again when it comes back.
    Site { url: String },
    /// New mail matching a Gmail search, read through one of the owner's computers.
    Mail {
        query: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        host: Option<String>,
    },
    Computer {
        host: String,
        #[serde(default)]
        when: ComputerWhen,
    },
    /// A note or folder in the vault changes.
    Note { path: String },
    /// A file in a folder on one of the owner's computers starts to hold a password or key.
    Passwords {
        /// The folder, `~` for the whole home folder.
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        host: Option<String>,
    },
    /// Something new in a connected app (Zoho and other `remote_mcp` servers, or Google), found by
    /// repeating one read that lists items and comparing their ids.
    Connected {
        /// The connected app's name as its tools carry it (`hq_zoho`), or `google`.
        server: String,
        /// The tool on that server, or the Google method.
        tool: String,
        #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
        input: serde_json::Value,
    },
    /// A text message arrives on the phone. Matched on the phone.
    Sms {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        contains: Option<String>,
        /// Only messages naming a sum of money at least this large.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min_amount: Option<u64>,
    },
    /// An app posts a notification. Matched on the phone.
    Notification {
        /// The app's name or package, as the phone shows it.
        app: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        contains: Option<String>,
    },
    /// The phone's battery or charger. Watched on the phone.
    Battery {
        when: BatteryWhen,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        level: Option<u8>,
    },
}

/// The kinds, as the tool's arguments and the database name them.
pub const KINDS: &[&str] = &[
    "page",
    "site",
    "mail",
    "connected",
    "computer",
    "note",
    "passwords",
    "sms",
    "notification",
    "battery",
];

fn filter(name: &str, v: Option<&str>) -> Result<(), String> {
    match v {
        Some(v) if v.trim().is_empty() => Err(format!("`{name}` is empty")),
        Some(v) if v.chars().count() > MAX_FILTER_CHARS => Err(format!(
            "`{name}` is longer than {MAX_FILTER_CHARS} characters"
        )),
        _ => Ok(()),
    }
}

fn web_address(url: &str) -> Result<(), String> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .ok_or("`url` must start with https://")?;
    if rest.is_empty() || rest.starts_with('/') || url.chars().any(char::is_whitespace) {
        return Err("`url` is not a web address".into());
    }
    if rest
        .split(['/', '?', '#'])
        .next()
        .is_some_and(|a| a.contains('@'))
    {
        return Err("`url` must not carry a sign-in".into());
    }
    if url.len() > 2000 {
        return Err("`url` is too long".into());
    }
    Ok(())
}

/// `hq_zoho` as "Zoho".
fn app_name(server: &str) -> String {
    let bare = server.strip_prefix("hq_").unwrap_or(server);
    let mut letters = bare.replace(['_', '-'], " ").chars().collect::<Vec<_>>();
    if let Some(first) = letters.first_mut() {
        *first = first.to_ascii_uppercase();
    }
    letters.into_iter().collect()
}

/// What a connected call reads, in words: `ZohoMail_listEmails` as "list emails". A server that
/// runs other tools names the one it runs in `body.tool_name`.
fn call_words(tool: &str, input: &serde_json::Value) -> String {
    let named = input
        .pointer("/body/tool_name")
        .and_then(serde_json::Value::as_str)
        .unwrap_or(tool);
    // Google names a method `gmail.users.messages.list`; others `Product_listThings`.
    let last = match named.split_once('.') {
        Some((_, rest)) => rest.replace('.', " "),
        None => named.rsplit('_').next().unwrap_or(named).to_string(),
    };
    let mut out = String::new();
    for c in last.chars().take(60) {
        if c.is_uppercase() && !out.is_empty() {
            out.push(' ');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

/// The address without its scheme, query or trailing slash, short enough to read.
fn short_address(url: &str) -> String {
    let rest = url
        .split_once("://")
        .map_or(url, |(_, r)| r)
        .split(['?', '#'])
        .next()
        .unwrap_or_default()
        .trim_end_matches('/');
    if rest.chars().count() > 60 {
        format!("{}…", rest.chars().take(59).collect::<String>())
    } else {
        rest.to_string()
    }
}

/// 1234567 as `1,234,567`.
fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

impl Spec {
    pub fn kind(&self) -> &'static str {
        match self {
            Spec::Page { .. } => "page",
            Spec::Site { .. } => "site",
            Spec::Mail { .. } => "mail",
            Spec::Connected { .. } => "connected",
            Spec::Computer { .. } => "computer",
            Spec::Note { .. } => "note",
            Spec::Passwords { .. } => "passwords",
            Spec::Sms { .. } => "sms",
            Spec::Notification { .. } => "notification",
            Spec::Battery { .. } => "battery",
        }
    }

    /// Whether only the phone can see this.
    pub fn on_phone(&self) -> bool {
        matches!(
            self,
            Spec::Sms { .. } | Spec::Notification { .. } | Spec::Battery { .. }
        )
    }

    /// Whether it reads messages, so it waits for one tap on the phone before it starts. A rule
    /// slipped in by text HQ read somewhere must not be able to probe the owner's messages.
    pub fn needs_arming(&self) -> bool {
        matches!(self, Spec::Sms { .. } | Spec::Notification { .. })
    }

    /// Whether firing again later is the natural reading when the owner did not say.
    pub fn repeats_by_default(&self) -> bool {
        matches!(self, Spec::Site { .. } | Spec::Passwords { .. })
    }

    /// Seconds between two looks: the default, and the least that may be asked for. Zero for the
    /// phone kinds, which are told by the phone rather than looked at.
    pub fn every(&self) -> (i64, i64) {
        const MIN: i64 = 60;
        match self {
            Spec::Page { .. } => (60 * MIN, 10 * MIN),
            Spec::Site { .. } => (10 * MIN, 2 * MIN),
            Spec::Mail { .. } | Spec::Connected { .. } => (10 * MIN, 5 * MIN),
            Spec::Computer { .. } => (3 * MIN, MIN),
            Spec::Note { .. } => (MIN, MIN),
            // It reads every file there.
            Spec::Passwords { .. } => (24 * 60 * MIN, 6 * 60 * MIN),
            Spec::Sms { .. } | Spec::Notification { .. } | Spec::Battery { .. } => (0, 0),
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        match self {
            Spec::Page { url, when, phrase } => {
                web_address(url)?;
                filter("phrase", phrase.as_deref())?;
                if *when != PageWhen::Changes && phrase.is_none() {
                    return Err(
                        "`phrase` is needed to wait for words to appear or disappear".into(),
                    );
                }
                Ok(())
            }
            Spec::Site { url } => web_address(url),
            Spec::Mail { query, .. } => filter("query", Some(query)),
            Spec::Connected {
                server,
                tool,
                input,
            } => {
                filter("server", Some(server))?;
                filter("tool", Some(tool))?;
                if !(input.is_null() || input.is_object()) {
                    return Err("`input` is the call's arguments, as an object".into());
                }
                if input.to_string().len() > MAX_INPUT_BYTES {
                    return Err("`input` is too long".into());
                }
                Ok(())
            }
            Spec::Computer { host, .. } => filter("host", Some(host)),
            Spec::Note { path } => {
                filter("path", Some(path))?;
                let p = std::path::Path::new(path);
                let inside = p
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_)));
                if !inside {
                    return Err("`path` must be a note or folder inside the vault".into());
                }
                Ok(())
            }
            Spec::Passwords { path, host } => {
                filter("path", Some(path))?;
                filter("host", host.as_deref())?;
                if !(path == "~" || path.starts_with("~/") || path.starts_with('/')) {
                    return Err(
                        "`path` is a folder on the computer: a full path, ~/... or ~ for all of it"
                            .into(),
                    );
                }
                Ok(())
            }
            Spec::Sms {
                from,
                contains,
                min_amount,
            } => {
                filter("from", from.as_deref())?;
                filter("contains", contains.as_deref())?;
                if from.is_none() && contains.is_none() && min_amount.is_none() {
                    return Err(
                        "say which messages: `from`, `contains` or `min_amount` (watching every \
                         message is not offered)"
                            .into(),
                    );
                }
                if *min_amount == Some(0) {
                    return Err("`min_amount` must be above zero".into());
                }
                Ok(())
            }
            Spec::Notification {
                app,
                from,
                contains,
            } => {
                filter("app", Some(app))?;
                filter("from", from.as_deref())?;
                filter("contains", contains.as_deref())
            }
            Spec::Battery { when, level } => {
                if level.is_some_and(|l| !(1..=99).contains(&l)) {
                    return Err("`level` is a percentage from 1 to 99".into());
                }
                if *when != BatteryWhen::Low && level.is_some() {
                    return Err("`level` only goes with a low battery".into());
                }
                Ok(())
            }
        }
    }

    /// What is waited for, in words: "waiting until {describe}".
    pub fn describe(&self) -> String {
        let quoted =
            |v: &str| format!("\"{}\"", v.split_whitespace().collect::<Vec<_>>().join(" "));
        match self {
            Spec::Page { url, when, phrase } => {
                let at = short_address(url);
                let words = quoted(phrase.as_deref().unwrap_or_default());
                match when {
                    PageWhen::Changes => format!("the page {at} changes"),
                    PageWhen::Appears => format!("{words} shows up on {at}"),
                    PageWhen::Disappears => format!("{words} goes from {at}"),
                }
            }
            Spec::Site { url } => format!("{} stops answering or comes back", short_address(url)),
            Spec::Mail { query, .. } => format!("new Gmail matches {}", quoted(query)),
            Spec::Connected {
                server,
                tool,
                input,
            } => format!(
                "something new appears in {} ({})",
                app_name(server),
                call_words(tool, input)
            ),
            Spec::Computer { host, when } => match when {
                ComputerWhen::Online => format!("the computer {host} is reachable"),
                ComputerWhen::Offline => format!("the computer {host} stops answering"),
            },
            Spec::Note { path } => format!("{path} in the vault changes"),
            Spec::Passwords { path, host } => {
                let at = host.as_deref().unwrap_or("the computer");
                let place = if path == "~" { "a folder" } else { path };
                format!("a password is left in a file in {place} on {at}")
            }
            Spec::Sms {
                from,
                contains,
                min_amount,
            } => {
                let mut out = "a text message".to_string();
                if let Some(f) = from {
                    out.push_str(&format!(" from {}", quoted(f)));
                }
                if let Some(c) = contains {
                    out.push_str(&format!(" containing {}", quoted(c)));
                }
                if let Some(a) = min_amount {
                    out.push_str(&format!(" about {} or more", grouped(*a)));
                }
                out.push_str(" arrives");
                out
            }
            Spec::Notification {
                app,
                from,
                contains,
            } => {
                let mut out = format!("a notification from {app}");
                if let Some(f) = from {
                    out.push_str(&format!(" about {}", quoted(f)));
                }
                if let Some(c) = contains {
                    out.push_str(&format!(" containing {}", quoted(c)));
                }
                out.push_str(" arrives");
                out
            }
            Spec::Battery { when, level } => match when {
                BatteryWhen::Low => format!(
                    "the phone battery drops to {}%",
                    level.unwrap_or(DEFAULT_LOW_LEVEL)
                ),
                BatteryWhen::Unplugged => "the phone stops charging".to_string(),
                BatteryWhen::Plugged => "the phone starts charging".to_string(),
            },
        }
    }
}

/// The charge a low-battery watch fires at when none was named.
pub const DEFAULT_LOW_LEVEL: u8 = 20;

/// One read of a watched web page.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PageRead {
    /// The site said the copy last read is still current; `text` is empty.
    pub not_modified: bool,
    /// The page's readable text.
    pub text: String,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
}

/// How a watch reaches the web. The errors are for the log and the owner's `list`, never for the
/// chat line. Both calls block: run them off the async workers.
pub trait WatchWeb: Send + Sync {
    /// Reads `url`, sending what was seen last so an unchanged page costs next to no data.
    fn page(
        &self,
        url: &str,
        etag: Option<&str>,
        last_modified: Option<&str>,
    ) -> Result<PageRead, String>;
    /// Whether the site answers. `Err` when HQ cannot tell (it has no connection itself).
    fn site(&self, url: &str) -> Result<bool, String>;
}

/// How a watch reads a connected app. Only reads that would not ask the owner are run; anything
/// else is an error. Blocking: run it off the async workers.
pub trait WatchApps: Send + Sync {
    fn read(
        &self,
        server: &str,
        tool: &str,
        input: &serde_json::Value,
    ) -> Result<serde_json::Value, String>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(json: serde_json::Value) -> Spec {
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn the_json_names_the_kind_and_round_trips() {
        for (json, kind, phone) in [
            (
                serde_json::json!({"kind": "page", "url": "https://example.com/a"}),
                "page",
                false,
            ),
            (
                serde_json::json!({"kind": "sms", "from": "Bank"}),
                "sms",
                true,
            ),
            (
                serde_json::json!({"kind": "battery", "when": "low"}),
                "battery",
                true,
            ),
        ] {
            let s = spec(json);
            assert_eq!((s.kind(), s.on_phone()), (kind, phone));
            assert!(KINDS.contains(&s.kind()));
            assert_eq!(
                serde_json::from_value::<Spec>(serde_json::to_value(&s).unwrap()).unwrap(),
                s
            );
            s.validate().unwrap();
        }
    }

    #[test]
    fn a_rule_that_would_watch_everything_or_leave_its_place_is_refused() {
        for bad in [
            serde_json::json!({"kind": "sms"}),
            serde_json::json!({"kind": "sms", "contains": "  "}),
            serde_json::json!({"kind": "notification", "app": ""}),
            serde_json::json!({"kind": "note", "path": "../secrets"}),
            serde_json::json!({"kind": "note", "path": "/etc"}),
            serde_json::json!({"kind": "page", "url": "file:///etc/passwd"}),
            serde_json::json!({"kind": "site", "url": "https://user:pw@example.com"}),
            serde_json::json!({"kind": "page", "url": "https://example.com", "when": "appears"}),
            serde_json::json!({"kind": "battery", "when": "plugged", "level": 10}),
        ] {
            assert!(spec(bad.clone()).validate().is_err(), "{bad}");
        }
    }

    #[test]
    fn only_message_watches_wait_for_a_tap_on_the_phone() {
        assert!(spec(serde_json::json!({"kind": "sms", "from": "x"})).needs_arming());
        assert!(spec(serde_json::json!({"kind": "notification", "app": "x"})).needs_arming());
        assert!(!spec(serde_json::json!({"kind": "battery", "when": "low"})).needs_arming());
    }

    #[test]
    fn the_words_say_what_is_waited_for() {
        let s = spec(serde_json::json!({"kind": "sms", "from": "Bank", "min_amount": 1500000}));
        assert_eq!(
            s.describe(),
            "a text message from \"Bank\" about 1,500,000 or more arrives"
        );
        let p = spec(serde_json::json!({
            "kind": "page", "url": "https://example.com/jobs/?ref=1", "when": "appears",
            "phrase": "now  open"
        }));
        assert_eq!(p.describe(), "\"now open\" shows up on example.com/jobs");
    }
}
