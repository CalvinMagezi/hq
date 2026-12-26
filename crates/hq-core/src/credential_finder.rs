//! Find credentials in supplied text and expose only masked descriptions.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Serialize, Serializer, de::IgnoredAny};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::redact::{SecretShape, secret_value_spans};

const MASK: &str = "[REDACTED]";
const MIN_VALUE_CHARS: usize = 4;
const MAX_DISPLAY_BYTES: usize = 512;
const MAX_ACCOUNTS: usize = 100;
const PEM_START: &str = "-----BEGIN";
const PEM_END: &str = "-----END";

const EMAIL: &str =
    r"[A-Za-z0-9_+%-]+(?:\.[A-Za-z0-9_+%-]+)*@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)*\.[A-Za-z]{2,}";
const LABEL_WORDS: &str = r"shared|password|pass|passwd|passphrase|email|username|user|login|api|key|private|token|secret|authorization|bearer";
static DISPLAY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r#"(?i)(?P<url>https://[^\s<>"'\\|\x60]+)|(?P<email>{EMAIL})|(?P<label>\b(?:{LABEL_WORDS})\b)|[#*|:=-]|\s+|."#
    ))
    .expect("static display pattern")
});
static HTTPS_HOST: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^https://(?:[^/?#@]+@)?([a-z0-9.-]+|\[[0-9a-f:.]+\])(?::[0-9]+)?(?:[/?#]|$)")
        .expect("static HTTPS host pattern")
});
static LIST_EMAIL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"^\s*(?:[-+*]|[0-9]+[.)])\s+(?:[^@:]{{1,60}}:\**\s+)?[\x60<]?({EMAIL})(?:$|[\s,;:.)>\x60])"
    ))
    .expect("static list pattern")
});
static LIST_ITEM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:[-+*]|[0-9]+[.)])\s").expect("static list item pattern"));
static INTRODUCES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:accounts?|users?|logins?|emails?)\b").expect("static intro pattern")
});
static ANY_EMAIL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(EMAIL).expect("static email pattern"));
static ACCOUNT_NAME: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A[\p{L}\p{N}][\p{L}\p{N}_.@+%-]*\z").expect("static account pattern")
});
static ASSIGNMENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?ix)^\s*(?:[-+*]\s+|[0-9]+[.)]\s+)?(?:export\s+)?
        (?:\*\*(?P<bold>[\w\x20\t()-]+)[:=]\s*\*\*
        |(?P<label>\*\*[\w\x20\t()-]+\*\*(?:\s*\([^)]*\))?|[a-z0-9_\x20\t()./&-]+?)\s*[:=])
        \s*(?P<value>.*)$"#,
    )
    .expect("static label pattern")
});
static JSON_TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#""(?:[^"\\]|\\.)*"|[{}\[\]:,]|[^\s{}\[\]:,"]+"#)
        .expect("static JSON token pattern")
});
static MARKER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\[in-hq-lockbox:[a-z0-9_-]{1,48}\]").expect("static marker pattern")
});
static TABLE_TOKEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\\.|[\x60]+|\|").expect("static table token pattern"));

/// The category of a value in the source.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Kind {
    Password,
    ApiKey,
    PrivateKey,
    UrlPassword,
    Token,
}

impl Kind {
    fn tag(self) -> &'static [u8] {
        match self {
            Self::Password => b"password",
            Self::ApiKey => b"api-key",
            Self::PrivateKey => b"private-key",
            Self::UrlPassword => b"url-password",
            Self::Token => b"token",
        }
    }
}

/// An account clearly associated with a finding.
#[derive(Debug, Serialize)]
pub struct Account {
    /// Display-safe name or a placeholder.
    pub name: String,
    /// One-based line of the account declaration.
    pub line: usize,
}

/// A display-safe description of a credential.
pub struct Finding {
    /// Opaque locator scoped to the exact input text.
    pub id: String,
    /// Credential category.
    pub kind: Kind,
    /// One-based line where the value begins.
    pub line: usize,
    /// Masked source line.
    pub context: String,
    /// Masked nearest heading, if present.
    pub section: Option<String>,
    /// Unambiguous accounts with their source locations.
    pub accounts: Vec<Account>,
    /// Whether the declaration applies to multiple distinct accounts.
    pub shared: bool,
    /// The value holds a space, a quote or an escape, has marks around it or ends early: it may not be
    /// the password exactly.
    pub doubtful: bool,
    wire: Option<Value>,
}

#[derive(Serialize)]
#[serde(remote = "Finding")]
struct FindingFields {
    id: String,
    kind: Kind,
    line: usize,
    context: String,
    section: Option<String>,
    accounts: Vec<Account>,
    shared: bool,
    doubtful: bool,
}

impl Serialize for Finding {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match &self.wire {
            Some(wire) => wire.serialize(serializer),
            None => FindingFields::serialize(self, serializer),
        }
    }
}

impl fmt::Debug for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = serde_json::to_string(self).map_err(|_| fmt::Error)?;
        f.write_str(&text)
    }
}

impl Finding {
    fn protect_wire(&mut self, guard: &Guard<'_>) {
        // Static field names and enum labels can coincide with a credential too.
        let encoded = serde_json::to_string(self).expect("finding is JSON serializable");
        if !guard.contains(&encoded) {
            return;
        }
        let mut fields: Map<String, Value> =
            serde_json::from_str(&encoded).expect("finding serializes as an object");
        fields.retain(|key, value| !guard.contains(&format!("\"{key}\":{value}")));
        let filtered = Value::Object(fields);
        self.wire = Some(if guard.contains(&filtered.to_string()) {
            let id_only = serde_json::json!({ "id": self.id });
            if guard.contains(&id_only.to_string()) {
                Value::String(String::new())
            } else {
                id_only
            }
        } else {
            filtered
        });
    }
}

/// A borrowed credential and its exact source location.
pub struct Taken<'a> {
    /// Raw source bytes as text, excluding surrounding value delimiters.
    pub value: &'a str,
    /// Half-open byte range in the original text.
    pub span: Range<usize>,
}

impl fmt::Debug for Taken<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const MARKERS: [&str; 3] = ["Taken([REDACTED])", "<hidden>", "·"];
        let marker = MARKERS.iter().find(|marker| !marker.contains(self.value));
        f.write_str(marker.copied().unwrap_or_default())
    }
}

struct Hit {
    kind: Kind,
    span: Range<usize>,
    accounts: Vec<Range<usize>>,
}

impl Hit {
    fn new(kind: Kind, span: Range<usize>) -> Self {
        Self {
            kind,
            span,
            accounts: Vec::new(),
        }
    }
}

struct Line<'a> {
    raw: &'a str,
    start: usize,
    section: Option<usize>,
    /// An address on it may be a password.
    suspect: bool,
}

struct Scan<'a> {
    lines: Vec<Line<'a>>,
    hits: Vec<Hit>,
    covered: Vec<Range<usize>>,
    escaped_value: bool,
}

/// A secret of whoever looks, kept from everybody who hears what was found. Without it an ID, or a
/// hash of a file, would let them try guesses for the one part of the file they were not shown.
pub type LookKey = [u8; 32];

/// What a text is told apart by, without saying anything about it to somebody without `key`.
pub fn fingerprint(text: &str, key: &LookKey) -> String {
    hex::encode(keyed(text, key))
}

fn keyed(text: &str, key: &LookKey) -> [u8; 32] {
    let inner = Sha256::new()
        .chain_update(key)
        .chain_update(text)
        .finalize();
    let outer = Sha256::new().chain_update(key).chain_update(inner);
    outer.finalize().into()
}

/// Find values in source order, returning only masked descriptions.
pub fn look(text: &str, key: &LookKey) -> Vec<Finding> {
    let scan = scan(text);
    if scan.hits.is_empty() {
        return Vec::new();
    }
    let guard = Guard::new(text, &scan);
    let Some(ids) = Ids::new(text, &guard, key) else {
        return Vec::new();
    };
    let mut masked = vec![None; scan.lines.len()];
    scan.hits
        .iter()
        .map(|hit| {
            let line = scan.line_at(hit.span.start);
            let mut mask_line = |index: usize| {
                masked[index]
                    .get_or_insert_with(|| scan.mask_line(index, &guard))
                    .clone()
            };
            let mut finding = Finding {
                id: ids.get(hit, line),
                kind: hit.kind,
                line: line + 1,
                context: mask_line(line),
                section: scan.lines[line].section.map(mask_line),
                accounts: hit
                    .accounts
                    .iter()
                    .map(|span| Account {
                        name: if ACCOUNT_NAME.is_match(&text[span.clone()]) {
                            guard.field(&text[span.clone()])
                        } else {
                            guard.placeholder()
                        },
                        line: scan.line_at(span.start) + 1,
                    })
                    .collect(),
                shared: hit.accounts.len() > 1,
                doubtful: is_doubtful(text, hit),
                wire: None,
            };
            finding.protect_wire(&guard);
            finding
        })
        .collect()
}

/// The email addresses in a text that holds a credential, each once with its first line, masked as in
/// [`look`]. For a caller that has to say which account a value belongs to when the text does not.
pub fn accounts(text: &str) -> Vec<Account> {
    let scan = scan(text);
    if scan.hits.is_empty() {
        return Vec::new();
    }
    let guard = Guard::new(text, &scan);
    let mut seen = HashSet::new();
    ANY_EMAIL
        .find_iter(text)
        .filter(|m| {
            let next = scan.covered.partition_point(|span| span.end <= m.start());
            scan.covered
                .get(next)
                .is_none_or(|span| span.start >= m.end())
        })
        .filter(|m| {
            let line = &scan.lines[scan.line_at(m.start())];
            !line.suspect && stands_alone(line.raw, span_of(line.raw, m.as_str()))
        })
        .filter(|m| seen.insert(m.as_str()))
        .take(MAX_ACCOUNTS)
        .map(|m| Account {
            name: guard.field(m.as_str()),
            line: scan.line_at(m.start()) + 1,
        })
        .collect()
}

/// Resolve an ID against the exact text that produced it.
pub fn take<'a>(text: &'a str, id: &str, key: &LookKey) -> Option<Taken<'a>> {
    let scan = scan(text);
    let hit = scan.hit(text, id, key)?;
    Some(Taken {
        value: &text[hit.span.clone()],
        span: hit.span.clone(),
    })
}

/// One credential in a text, for code that goes through many files and must not show it.
pub struct Spot<'a> {
    pub kind: Kind,
    /// One-based line where the value begins.
    pub line: usize,
    pub value: &'a str,
    /// The value looks chosen or made, not like a word of prose, a placeholder or the name of a
    /// variable. `Password: required` in a manual is not likely.
    pub likely: bool,
}

impl fmt::Debug for Spot<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Spot")
    }
}

/// Every credential in a text, in order, without the masked descriptions [`look`] makes.
pub fn spots(text: &str) -> Vec<Spot<'_>> {
    let scan = scan(text);
    scan.hits
        .iter()
        .map(|hit| {
            let value = &text[hit.span.clone()];
            Spot {
                kind: hit.kind,
                line: scan.line_at(hit.span.start) + 1,
                value,
                likely: is_likely(value),
            }
        })
        .collect()
}

const MIN_LIKELY_CHARS: usize = 6;
/// Pieces of values that stand for one in a manual, a template or code.
const STAND_INS: &[&str] = &[
    "...",
    "your",
    "changeme",
    "change_me",
    "change-me",
    "example",
    "placeholder",
    "redacted",
    "xxxx",
    "****",
    "${",
    "$(",
    "{{",
    "env.",
    "env[",
    "getenv",
    "os.environ",
    "secrets.",
];

fn is_likely(value: &str) -> bool {
    if value.contains(PEM_START) {
        return true;
    }
    let lower = value.to_ascii_lowercase();
    let stands_in =
        value.starts_with(['$', '<', '%', '(', '[']) || STAND_INS.iter().any(|s| lower.contains(s));
    if stands_in || value.contains(char::is_whitespace) || value.chars().count() < MIN_LIKELY_CHARS
    {
        return false;
    }
    // A name in code or a word of prose has letters, dots and dashes. A password adds one of these.
    value.contains(|c: char| c.is_ascii_digit() || !c.is_alphanumeric() && !"_-.,;:/()".contains(c))
}

/// What stands in a file in place of a value that is in the Lockbox now: whoever reads the file sees
/// which item to ask HQ for. `None` for a name no item can have.
pub fn marker(item: &str) -> Option<String> {
    let marker = format!("[in-hq-lockbox:{item}]");
    let whole = MARKER.find(&marker)?;
    (whole.len() == marker.len()).then_some(marker)
}

/// A text without one of its credentials.
pub struct TakenOut {
    pub text: String,
    /// One-based lines of the original text on which the value stood as a credential.
    pub lines: Vec<usize>,
    /// Places where the same characters stand and do not look like a credential. They are untouched.
    pub left: usize,
}

/// Why nothing was taken out.
#[derive(Debug, PartialEq, Eq)]
pub enum NotTakenOut {
    /// The text holds no such credential.
    Gone,
    /// The value may be only part of the password, or hold more than it.
    Doubtful,
}

/// Puts `marker` in place of the credential behind `id`, and of every other credential in the text
/// with the same value. One that may not be exactly the password is never touched.
pub fn take_out(
    text: &str,
    id: &str,
    marker: &str,
    key: &LookKey,
) -> Result<TakenOut, NotTakenOut> {
    let scan = scan(text);
    let named = scan.hit(text, id, key).ok_or(NotTakenOut::Gone)?;
    if is_doubtful(text, named) {
        return Err(NotTakenOut::Doubtful);
    }
    let value = &text[named.span.clone()];
    let mut out = String::with_capacity(text.len());
    let (mut lines, mut left, mut done) = (Vec::new(), 0, 0);
    for hit in &scan.hits {
        if &text[hit.span.clone()] != value || is_doubtful(text, hit) {
            continue;
        }
        let before = &text[done..hit.span.start];
        left += before.matches(value).count();
        out.push_str(before);
        out.push_str(marker);
        lines.push(scan.line_at(hit.span.start) + 1);
        done = hit.span.end;
    }
    left += text[done..].matches(value).count();
    out.push_str(&text[done..]);
    lines.dedup();
    Ok(TakenOut {
        text: out,
        lines,
        left,
    })
}

impl Scan<'_> {
    fn hit(&self, text: &str, id: &str, key: &LookKey) -> Option<&Hit> {
        let guard = Guard::new(text, self);
        let ids = Ids::new(text, &guard, key)?;
        self.hits
            .iter()
            .find(|hit| ids.get(hit, self.line_at(hit.span.start)) == id)
    }

    fn line_at(&self, offset: usize) -> usize {
        self.lines.partition_point(|line| line.start <= offset) - 1
    }

    fn mask_line(&self, index: usize, guard: &Guard<'_>) -> String {
        let line = &self.lines[index];
        if self.escaped_value || line.raw.len() > MAX_DISPLAY_BYTES {
            return guard.placeholder();
        }
        let first = self.covered.partition_point(|span| span.end <= line.start);
        let parts = display_parts(line, &self.covered[first..]);
        guard.field(&parts.join(" "))
    }
}

#[derive(PartialEq)]
enum Label {
    Before,
    In,
    Past,
}

/// Pieces of words that say a line is about a secret, also inside a longer word.
const SECRET_STEMS: &[&str] = &[
    "password",
    "passwd",
    "passphrase",
    "passcode",
    "passwort",
    "kennwort",
    "contrase",
    "secret",
    "token",
    "apikey",
    "credential",
    "bearer",
    "authorization",
];
/// The same, only as whole words.
const SECRET_WORDS: &[&str] = &[
    "pass", "passe", "pwd", "pw", "mdp", "pin", "code", "key", "keys", "auth", "senha",
];

fn is_secret_word(word: &str) -> bool {
    let word = word.to_ascii_lowercase();
    SECRET_WORDS.contains(&word.as_str()) || SECRET_STEMS.iter().any(|stem| word.contains(stem))
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
}

fn names_a_secret(text: &str) -> bool {
    words(text).any(is_secret_word)
}

/// Whether a value was found on the line, or stands behind a label there. `hits` is in order.
fn holds_a_value(line: &Line<'_>, hits: &[Hit]) -> bool {
    let next = hits.partition_point(|hit| hit.span.start < line.start);
    hits.get(next)
        .is_some_and(|hit| hit.span.start < line.start + line.raw.len())
        || ASSIGNMENT
            .captures(line.raw)
            .is_some_and(|caps| words(&caps["value"]).next().is_some())
}

/// Marks the lines on which an address may be a password: those that name a secret, and the one after
/// a line such as `Password (work)` that names one and does not hold it.
fn mark_suspects(lines: &mut [Line<'_>], hits: &[Hit]) {
    let mut announced = false;
    for line in lines {
        let said = ANY_EMAIL.replace_all(line.raw, " ");
        // A blank line or a code fence may stand between the two.
        if words(&said).next().is_none() {
            line.suspect |= announced;
            announced &= !ANY_EMAIL.is_match(line.raw);
            continue;
        }
        let named = names_a_secret(&said);
        line.suspect |= named || announced;
        announced = named && !holds_a_value(line, hits);
    }
}

/// Whether an address is a word of its own. In `alice:pass@host` and `p!ss@host` the front of what
/// looks like an address is a password.
fn stands_alone(text: &str, address: Range<usize>) -> bool {
    let before =
        text[..address.start].trim_end_matches(['<', '(', '[', '|', '\x60', '"', '\'', '*']);
    let after = text[address.end..].chars().next();
    before.chars().next_back().is_none_or(char::is_whitespace)
        && after.is_none_or(|c| c.is_whitespace() || ">)]|\x60\"'*,;.".contains(c))
}

/// Whether the source goes on right behind a quoted value, as in `'it's'`: then the quote that ended it
/// may be part of the password.
fn goes_on(text: &str, hit: &Hit) -> bool {
    let rest = &text[hit.span.end..];
    if hit.kind == Kind::UrlPassword {
        // The first @ may be part of the password, and so may a / or # after it.
        let end = rest.find(|c: char| c.is_whitespace() || "\"'<>".contains(c));
        return rest[..end.unwrap_or(rest.len())].matches('@').count() > 1;
    }
    let behind = rest.trim_start_matches(['\'', '"', '\x60']);
    behind.len() < rest.len()
        && behind
            .chars()
            .next()
            .is_some_and(|c| !c.is_whitespace() && !",;.|)]}*".contains(c))
}

const QUOTES: &[char] = &['"', '\'', '\x60'];
/// What a note, a page or a sentence puts around a word, and a password seldom begins with.
const OPENS: &[char] = &['*', '_', '~', '=', '<', '>', '(', '[', '{', '|'];
/// The same at its end. A key may end in `=`, so that says nothing alone.
const CLOSES: &[char] = &[
    '*', '_', '~', '<', '>', ')', ']', '}', '|', ',', ';', '.', ':',
];
/// A page's own way to write a sign.
const ESCAPED_SIGNS: &[&str] = &["&amp;", "&lt;", "&gt;", "&quot;", "&#", "<br", "</"];

/// Whether what stands around the value, or marks at its own ends, say that it was not read whole or
/// was read with something that is no part of it. In quotes of its own it was read whole.
fn is_ragged(text: &str, hit: &Hit) -> bool {
    let value = &text[hit.span.clone()];
    if hit.kind == Kind::PrivateKey {
        return !value.contains(PEM_END);
    }
    let before = text[..hit.span.start].chars().next_back();
    let rest = &text[hit.span.end..];
    let after = rest.chars().next();
    if let Some(quote) = before.filter(|c| after == Some(*c) && QUOTES.contains(c)) {
        // One more of them further on: the first may be a sign of the password.
        let behind = rest[1..].lines().next().unwrap_or_default();
        return behind.matches(quote).count() % 2 == 1;
    }
    // Curly quotes, bullets, an ellipsis, a space nobody sees.
    let typeset = |c: char| !c.is_ascii() && !c.is_alphanumeric();
    let decorated = value.starts_with(OPENS)
        || value.ends_with(CLOSES)
        || value.starts_with(typeset)
        || value.ends_with(typeset)
        || ESCAPED_SIGNS.iter().any(|sign| value.contains(sign));
    // The ends of a password in an address are its own signs.
    if decorated || hit.kind == Kind::UrlPassword {
        return decorated;
    }
    let begins = before
        .is_none_or(|c| c.is_whitespace() || QUOTES.contains(&c) || "([{<>|=:,;*".contains(c));
    let ends = match after {
        None => true,
        // The end of a sentence or of an entry, and not the middle of a longer key.
        Some(',' | ';' | '.') => rest[1..]
            .chars()
            .next()
            .is_none_or(|c| c.is_whitespace() || QUOTES.contains(&c)),
        Some(c) => c.is_whitespace() || QUOTES.contains(&c) || ")]}>|<*".contains(c),
    };
    !(begins && ends)
}

/// Whether the value may not be the password exactly.
fn is_doubtful(text: &str, hit: &Hit) -> bool {
    let value = &text[hit.span.clone()];
    let odd = |c: char| match hit.kind {
        Kind::PrivateKey => c == '\\',
        Kind::UrlPassword => c == '%' || c == '\\',
        _ => c.is_whitespace() || "\\\"'\x60".contains(c),
    };
    value.contains(odd) || goes_on(text, hit) || is_ragged(text, hit)
}

fn push_mask(parts: &mut Vec<String>) {
    if parts.last().is_none_or(|last| last != MASK) {
        parts.push(MASK.to_owned());
    }
}

fn display_parts(line: &Line<'_>, mut covered: &[Range<usize>]) -> Vec<String> {
    let mut parts = Vec::new();
    // A label is one run of words. A label word further on may be a password.
    let mut label = Label::Before;
    for caps in DISPLAY.captures_iter(line.raw) {
        let matched = caps.get(0).unwrap();
        let start = line.start + matched.start();
        let end = line.start + matched.end();
        covered = &covered[covered.partition_point(|span| span.end <= start)..];
        let token = matched.as_str();
        if label == Label::In && caps.name("label").is_none() && !token.trim().is_empty() {
            label = Label::Past;
        }
        if let Some(url) = caps.name("url") {
            if let Some(host) = https_host(line.raw, url.as_str(), line.start, covered) {
                parts.push(host.to_owned());
            } else {
                push_mask(&mut parts);
            }
        } else if covered.first().is_some_and(|span| span.start < end) {
            push_mask(&mut parts);
        } else if caps.name("label").is_some() && label != Label::Past {
            label = Label::In;
            parts.push(token.to_owned());
        } else if caps.name("email").is_some()
            && !line.suspect
            && stands_alone(line.raw, matched.range())
            || token.len() == 1 && "#*|:=-".contains(token)
        {
            parts.push(token.to_owned());
        } else if !token.trim().is_empty() {
            push_mask(&mut parts);
        }
    }
    parts
}

fn https_host<'a>(
    line: &str,
    url: &'a str,
    line_start: usize,
    covered: &[Range<usize>],
) -> Option<&'a str> {
    let host = HTTPS_HOST.captures(url)?.get(1)?.as_str();
    let span = span_of(line, host);
    let start = line_start + span.start;
    let end = line_start + span.end;
    let first = covered.partition_point(|span| span.end <= start);
    covered
        .get(first)
        .is_none_or(|span| span.start >= end)
        .then_some(host)
}

const INDEX_PREFIX_BYTES: usize = 4;
const GUARD_SCAN_FACTOR: usize = 32;

struct Guard<'a> {
    prefixes: HashMap<&'a [u8], Vec<&'a [u8]>>,
    first_chars: HashSet<char>,
    escaped_value: bool,
}

impl<'a> Guard<'a> {
    fn new(text: &'a str, scan: &Scan<'_>) -> Self {
        let unique: HashSet<_> = scan
            .hits
            .iter()
            .map(|hit| &text[hit.span.clone()])
            .collect();
        let mut prefixes = HashMap::<_, Vec<_>>::new();
        for bytes in unique.iter().map(|value| value.as_bytes()) {
            prefixes
                .entry(&bytes[..bytes.len().min(INDEX_PREFIX_BYTES)])
                .or_default()
                .push(bytes);
        }
        Self {
            prefixes,
            first_chars: unique
                .iter()
                .filter_map(|value| value.chars().next())
                .collect(),
            escaped_value: scan.escaped_value,
        }
    }

    fn contains(&self, field: &str) -> bool {
        let bytes = field.as_bytes();
        let mut budget = bytes.len().saturating_mul(GUARD_SCAN_FACTOR);
        for start in 0..bytes.len() {
            let tail = &bytes[start..];
            for length in 1..=tail.len().min(INDEX_PREFIX_BYTES) {
                let Some(values) = self.prefixes.get(&tail[..length]) else {
                    continue;
                };
                if prefix_match(tail, values, &mut budget) {
                    return true;
                }
            }
        }
        false
    }

    fn field(&self, field: &str) -> String {
        if self.escaped_value || field.len() > MAX_DISPLAY_BYTES || self.contains(field) {
            return self.placeholder();
        }
        field.to_owned()
    }

    fn placeholder(&self) -> String {
        if self.contains(MASK) {
            String::new()
        } else {
            MASK.to_owned()
        }
    }
}

fn prefix_match(tail: &[u8], values: &[&[u8]], budget: &mut usize) -> bool {
    for value in values {
        // Bound adversarial scans when many credentials have the same prefix.
        let cost = if value.len() <= tail.len() {
            value.len()
        } else {
            1
        };
        let Some(remaining) = budget.checked_sub(cost) else {
            return true;
        };
        *budget = remaining;
        if tail.starts_with(value) {
            return true;
        }
    }
    false
}

struct Ids {
    text_hash: [u8; 32],
    alternate: Option<[char; 16]>,
}

impl Ids {
    fn new(text: &str, guard: &Guard<'_>, key: &LookKey) -> Option<Self> {
        const HEX: &str = "0123456789abcdef";
        let needs_alternate = guard
            .prefixes
            .values()
            .flatten()
            .any(|value| value.iter().all(|b| HEX.as_bytes().contains(b)));
        // A separate alphabet prevents even a short hexadecimal credential in an ID.
        let alternate = if needs_alternate {
            Some(
                (0x4e00..=0x9fff)
                    .chain(0x20000..=0x2a6df)
                    .chain(0x2a700..=0x2b739)
                    .filter_map(char::from_u32)
                    .filter(|c| !guard.first_chars.contains(c))
                    .take(HEX.len())
                    .collect::<Vec<_>>()
                    .try_into()
                    .ok()?,
            )
        } else {
            None
        };
        Some(Self {
            text_hash: keyed(text, key),
            alternate,
        })
    }

    fn get(&self, hit: &Hit, line: usize) -> String {
        let mut hash = Sha256::new();
        hash.update(self.text_hash);
        hash.update(hit.kind.tag());
        hash.update((line as u64 + 1).to_be_bytes());
        hash.update((hit.span.start as u64).to_be_bytes());
        let digest = hash.finalize();
        match self.alternate {
            Some(alphabet) => digest
                .iter()
                .flat_map(|&b| [alphabet[(b >> 4) as usize], alphabet[(b & 15) as usize]])
                .collect(),
            None => hex::encode(digest),
        }
    }
}

fn span_of(text: &str, slice: &str) -> Range<usize> {
    let start = slice.as_ptr() as usize - text.as_ptr() as usize;
    start..start + slice.len()
}

fn scan(text: &str) -> Scan<'_> {
    let mut lines: Vec<_> = text
        .lines()
        .map(|raw| Line {
            raw,
            start: span_of(text, raw).start,
            section: None,
            suspect: false,
        })
        .collect();
    let markers: Vec<_> = MARKER.find_iter(text).map(|m| m.range()).collect();
    // Also with the quotes or backticks around it, but not with a word beside it.
    let is_a_marker = |hit: &Hit| {
        let next = markers.partition_point(|m| m.end <= hit.span.start);
        markers.get(next).is_some_and(|m| {
            let around = [
                hit.span.start..m.start.min(hit.span.end),
                m.end..hit.span.end,
            ];
            m.start < hit.span.end
                && around
                    .into_iter()
                    .filter_map(|r| text.get(r))
                    .all(|rest| !rest.contains(char::is_alphanumeric))
        })
    };
    let mut hits = structured_hits(text, &mut lines);
    hits.retain(|hit| !is_a_marker(hit));
    hits.sort_by_key(|hit| hit.span.start);
    mark_suspects(&mut lines, &hits);
    let mut shaped = shaped_hits(text);
    shaped.retain(|hit| !is_a_marker(hit));
    expand_private_keys(&mut hits, &shaped);
    let covered = merge_ranges(
        hits.iter()
            .chain(&shaped)
            .map(|hit| hit.span.clone())
            .collect(),
    );
    keep_disjoint(&mut hits);
    let mut fallback: Vec<_> = shaped
        .into_iter()
        .filter(|hit| {
            let index = hits.partition_point(|other| other.span.end <= hit.span.start);
            hits.get(index)
                .is_none_or(|other| other.span.start >= hit.span.end)
        })
        .collect();
    fallback.sort_by_key(|hit| (hit.span.start, std::cmp::Reverse(hit.span.end)));
    keep_disjoint(&mut fallback);
    hits.extend(fallback);
    hits.sort_by_key(|hit| hit.span.start);
    // Escaped spellings can reappear as decoded text outside their original span.
    let escaped_value = hits.iter().any(|hit| text[hit.span.clone()].contains('\\'));
    Scan {
        lines,
        hits,
        covered,
        escaped_value,
    }
}

fn shaped_hits(text: &str) -> Vec<Hit> {
    secret_value_spans(text)
        .into_iter()
        .map(|(shape, span)| {
            let kind = match shape {
                SecretShape::ApiKey => Kind::ApiKey,
                SecretShape::Token => Kind::Token,
                SecretShape::PrivateKey => Kind::PrivateKey,
                SecretShape::UrlPassword => Kind::UrlPassword,
                SecretShape::Assignment(label) => secret_kind(label).unwrap_or(Kind::Token),
            };
            Hit::new(kind, span)
        })
        .collect()
}

fn expand_private_keys(hits: &mut [Hit], shaped: &[Hit]) {
    for pem in shaped.iter().filter(|hit| hit.kind == Kind::PrivateKey) {
        let index = hits.partition_point(|other| other.span.start < pem.span.start);
        if let Some(hit) = hits
            .get_mut(index)
            .filter(|hit| hit.span.start == pem.span.start && hit.span.end < pem.span.end)
        {
            hit.span.end = pem.span.end;
            hit.kind = Kind::PrivateKey;
            hit.accounts.clear();
        }
    }
}

fn keep_disjoint(hits: &mut Vec<Hit>) {
    let mut end = 0;
    hits.retain(|hit| {
        if hit.span.start < end {
            return false;
        }
        end = hit.span.end;
        true
    });
}

fn merge_ranges(mut ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    ranges.sort_unstable_by_key(|range| range.start);
    let mut merged: Vec<Range<usize>> = Vec::new();
    for range in ranges {
        if let Some(last) = merged.last_mut().filter(|last| last.end >= range.start) {
            last.end = last.end.max(range.end);
        } else {
            merged.push(range);
        }
    }
    merged
}

fn secret_kind(label: &str) -> Option<Kind> {
    let label = label.trim().to_ascii_lowercase();
    let suffix = |names: &[&str]| {
        names.iter().any(|name| {
            label == *name
                || label.strip_suffix(name).is_some_and(|prefix| {
                    if prefix.ends_with('_') {
                        // `use ACME_TOKEN=...` is a line of prose or a command around a variable.
                        !prefix.contains(char::is_whitespace)
                    } else {
                        prefix.ends_with(|c: char| !c.is_alphanumeric())
                    }
                })
        })
    };
    if suffix(&[
        "password",
        "passwd",
        "passphrase",
        "passcode",
        "pass",
        "pwd",
        "pw",
    ]) || is_shared(&label)
    {
        Some(Kind::Password)
    } else if suffix(&["private_key", "private key"]) {
        Some(Kind::PrivateKey)
    } else if suffix(&["api_key", "apikey", "api key", "access_key", "secret_key"]) {
        Some(Kind::ApiKey)
    } else if suffix(&["token", "secret"]) {
        Some(Kind::Token)
    } else {
        None
    }
}

/// "Shared password", "Password (all accounts)", "Same password for everyone".
fn is_shared(label: &str) -> bool {
    let names = |wanted: &[&str]| {
        label
            .split(|c: char| !c.is_alphanumeric())
            .any(|word| wanted.iter().any(|w| word.eq_ignore_ascii_case(w)))
    };
    names(&["password", "passphrase"]) && names(&["shared", "same", "common", "all", "both"])
}

fn is_account(label: &str) -> bool {
    ["email", "username", "user", "login"]
        .iter()
        .any(|name| label.eq_ignore_ascii_case(name))
}

fn value_inner(raw: &str) -> &str {
    let raw = raw.trim();
    if raw.starts_with('\x60') {
        return backtick_value(raw);
    }
    let Some(delimiter @ ('"' | '\'')) = raw.chars().next() else {
        return raw;
    };
    let mut escaped = false;
    for (index, ch) in raw[1..].char_indices() {
        if !escaped && ch == delimiter {
            return &raw[1..1 + index];
        }
        escaped = !escaped && ch == '\\';
    }
    raw
}

fn backtick_value(raw: &str) -> &str {
    let opening = backtick_run(raw);
    let tail = &raw[opening..];
    let mut offset = 0;
    while let Some(start) = tail[offset..].find('\x60') {
        let start = offset + start;
        let length = backtick_run(&tail[start..]);
        if length == opening {
            return &tail[..start];
        }
        offset = start + length;
    }
    raw
}

fn backtick_run(text: &str) -> usize {
    text.bytes().take_while(|&byte| byte == b'\x60').count()
}

fn long_enough(value: &str) -> bool {
    value.chars().take(MIN_VALUE_CHARS).count() == MIN_VALUE_CHARS
}

/// Whether a line declares an account or a password, so a rule under it does not make it a heading.
fn names_a_value(line: &str) -> bool {
    ASSIGNMENT.captures(line).is_some_and(|caps| {
        let label = caps.name("bold").or_else(|| caps.name("label"));
        let label = label.map_or("", |m| m.as_str()).trim_matches('*').trim();
        is_account(label) || names_a_secret(label)
    })
}

fn is_heading(line: &str, next: &str) -> bool {
    let trimmed = line.trim_start();
    let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
    if (1..=6).contains(&hashes)
        && trimmed[hashes..]
            .chars()
            .next()
            .is_none_or(char::is_whitespace)
    {
        return true;
    }
    let underline = next.trim();
    !trimmed.is_empty()
        && !names_a_value(trimmed)
        && !trimmed.contains('|')
        && !underline.is_empty()
        && (underline.bytes().all(|b| b == b'=') || underline.bytes().all(|b| b == b'-'))
}

#[derive(Default)]
struct Block {
    accounts: Vec<Range<usize>>,
    passwords: Vec<usize>,
}

impl Block {
    fn finish(&mut self, hits: &mut [Hit]) {
        if let ([account], [password]) = (self.accounts.as_slice(), self.passwords.as_slice())
            && !account.is_empty()
        {
            hits[*password].accounts.push(account.clone());
        }
        *self = Self::default();
    }
}

#[derive(Default)]
struct Shared {
    declarations: Vec<usize>,
    /// The list under the declaration is over. A later one may be about something else.
    closed: bool,
    accounts: Vec<Range<usize>>,
}

impl Shared {
    /// Takes the accounts of the list right under the declaration, after at most a line that
    /// introduces it.
    fn line(&mut self, text: &str, raw: &str) {
        if self.declarations.is_empty() || self.closed || raw.trim().is_empty() {
            return;
        }
        if let Some(caps) = LIST_EMAIL.captures(raw) {
            self.accounts
                .push(span_of(text, caps.get(1).unwrap().as_str()));
            return;
        }
        let in_list = raw.starts_with(char::is_whitespace) || LIST_ITEM.is_match(raw);
        let introduces = self.accounts.is_empty() && INTRODUCES.is_match(raw);
        self.closed = !in_list && !introduces;
    }

    fn finish(&mut self, text: &str, hits: &mut [Hit]) {
        if let [index] = self.declarations.as_slice() {
            let hit = &mut hits[*index];
            let end = hit.span.end;
            let mut seen = HashSet::new();
            hit.accounts.extend(
                self.accounts
                    .drain(..)
                    .filter(|span| span.start >= end && seen.insert(&text[span.clone()])),
            );
        }
        *self = Self::default();
    }
}

fn structured_hits(text: &str, lines: &mut [Line<'_>]) -> Vec<Hit> {
    let mut hits = Vec::new();
    let mut section = None;
    let mut ctx = Notes::default();
    let mut index = 0;
    while index < lines.len() {
        let raw = lines[index].raw;
        let next = lines.get(index + 1).map_or("", |line| line.raw);
        lines[index].section = section;
        if is_heading(raw, next) {
            ctx.finish_section(text, &mut hits);
            section = Some(index);
            lines[index].section = None;
            // A password may stand in the heading itself. It belongs to nothing below it.
            ctx.line(text, raw.trim_start().trim_start_matches('#'), &mut hits);
            ctx.finish_section(text, &mut hits);
            index += 1;
            continue;
        }
        if let Some(json) = ctx.json(text, &lines[index], index) {
            ctx.block.finish(&mut hits);
            ctx.shared.closed = true;
            json_hits(text, json, &mut hits);
            let end = span_of(text, json).end;
            let after = lines.partition_point(|line| line.start < end);
            for line in &mut lines[index..after] {
                line.section = section;
            }
            index = after;
            continue;
        }
        if let Some(table) = table_header(raw, next) {
            ctx.block.finish(&mut hits);
            ctx.shared.closed = true;
            lines[index + 1].section = section;
            index = table_hits(text, lines, index + 2, section, table, &mut hits);
            continue;
        }
        ctx.line(text, raw, &mut hits);
        index += 1;
    }
    ctx.finish_section(text, &mut hits);
    hits
}

#[derive(Default)]
struct Notes {
    block: Block,
    shared: Shared,
    json_retry_at: usize,
}

impl Notes {
    fn finish_section(&mut self, text: &str, hits: &mut [Hit]) {
        self.block.finish(hits);
        self.shared.finish(text, hits);
    }

    fn json<'a>(&mut self, text: &'a str, line: &Line<'_>, index: usize) -> Option<&'a str> {
        if index < self.json_retry_at {
            return None;
        }
        match json_prefix(text, line) {
            Ok(json) => json,
            Err(error) => {
                // Rechecking every opener inside malformed JSON could scan the same tail repeatedly.
                self.json_retry_at = index.saturating_add(error.line());
                None
            }
        }
    }

    fn line(&mut self, text: &str, raw: &str, hits: &mut Vec<Hit>) {
        let declared = self.shared.declarations.len();
        if self.assignment(text, raw, hits) {
            // Another account or password begins, so a list from here on is not the shared one's.
            self.shared.closed |= self.shared.declarations.len() == declared;
            return;
        }
        self.block.finish(hits);
        self.shared.line(text, raw);
    }

    fn assignment(&mut self, text: &str, raw: &str, hits: &mut Vec<Hit>) -> bool {
        let Some(caps) = ASSIGNMENT.captures(raw) else {
            return false;
        };
        let label = caps
            .name("bold")
            .or_else(|| caps.name("label"))
            .unwrap()
            .as_str();
        let shared = is_shared(label);
        // A remark in brackets after a label is not part of it.
        let label = label.split('(').next().unwrap_or_default();
        let label = label.trim().trim_matches('*').trim();
        let raw_value = caps.name("value").unwrap().as_str();
        let value = value_inner(raw_value);
        if is_account(label) {
            self.block.accounts.push(span_of(text, value));
            return true;
        }
        let kind = secret_kind(label).or(shared.then_some(Kind::Password));
        let Some(kind) = kind.filter(|_| long_enough(value)) else {
            return false;
        };
        let index = hits.len();
        hits.push(Hit::new(kind, span_of(text, value)));
        if shared {
            self.shared.declarations.push(index);
        } else if kind == Kind::Password {
            self.block.passwords.push(index);
        }
        true
    }
}

fn json_prefix<'a>(text: &'a str, line: &Line<'_>) -> Result<Option<&'a str>, serde_json::Error> {
    let trimmed = line.raw.trim_start();
    if !trimmed.starts_with(['{', '[']) {
        return Ok(None);
    }
    let rest = &text[span_of(text, trimmed).start..];
    let mut stream = serde_json::Deserializer::from_str(rest).into_iter::<IgnoredAny>();
    stream.next().transpose()?;
    Ok(Some(&rest[..stream.byte_offset()]))
}

fn json_hits(text: &str, json: &str, hits: &mut Vec<Hit>) {
    let mut objects = Vec::<Block>::new();
    let mut tokens = JSON_TOKEN.find_iter(json).map(|m| m.as_str()).peekable();
    while let Some(token) = tokens.next() {
        match token {
            "{" => objects.push(Block::default()),
            "}" => {
                if let Some(mut block) = objects.pop() {
                    block.finish(hits);
                }
            }
            _ if token.starts_with('"') && tokens.peek() == Some(&":") => {
                tokens.next();
                if let Some(value) = tokens.next_if(|s| s.starts_with('"')) {
                    json_pair(text, token, value, objects.last_mut(), hits);
                }
            }
            _ => {}
        }
    }
}

fn json_pair(text: &str, key: &str, literal: &str, block: Option<&mut Block>, hits: &mut Vec<Hit>) {
    let key = &key[1..key.len() - 1];
    let value = &literal[1..literal.len() - 1];
    let span = span_of(text, value);
    if is_account(key) {
        if let Some(block) = block {
            block.accounts.push(span);
        }
        return;
    }
    let Some(kind) = secret_kind(key).filter(|_| long_enough(value)) else {
        return;
    };
    if let Some(block) = block.filter(|_| kind == Kind::Password) {
        block.passwords.push(hits.len());
    }
    hits.push(Hit::new(kind, span));
}

struct Table {
    user: Option<usize>,
    passwords: Vec<usize>,
    width: usize,
}

fn table_cells(line: &str) -> Vec<&str> {
    let mut cells = Vec::new();
    let mut start = 0;
    let mut ticks = 0;
    let line = line.trim();
    for token in TABLE_TOKEN.find_iter(line) {
        match token.as_str().as_bytes()[0] {
            b'\x60' if ticks == 0 => ticks = token.len(),
            b'\x60' if ticks == token.len() => ticks = 0,
            b'|' if ticks == 0 => {
                if token.start() != 0 {
                    cells.push(&line[start..token.start()]);
                }
                start = token.end();
            }
            _ => {}
        }
    }
    if start < line.len() {
        cells.push(&line[start..]);
    }
    cells
}

fn table_header(line: &str, separator: &str) -> Option<Table> {
    if !line.contains('|') || !separator.contains('|') {
        return None;
    }
    let columns = table_cells(line);
    let rules = table_cells(separator);
    if rules.len() != columns.len()
        || !rules.iter().all(|rule| {
            let dashes = rule.trim().trim_matches(':');
            !dashes.is_empty() && dashes.bytes().all(|b| b == b'-')
        })
    {
        return None;
    }
    let labels = columns
        .iter()
        .map(|name| name.trim().trim_matches('*').trim());
    let passwords = labels
        .clone()
        .enumerate()
        .filter(|(_, name)| secret_kind(name) == Some(Kind::Password));
    let passwords: Vec<usize> = passwords.map(|(index, _)| index).collect();
    if passwords.is_empty() {
        return None;
    }
    let users = labels.enumerate().filter(|(_, name)| is_account(name));
    Some(Table {
        user: unique_column(users),
        passwords,
        width: columns.len(),
    })
}

fn unique_column<'a>(mut columns: impl Iterator<Item = (usize, &'a str)>) -> Option<usize> {
    let (index, _) = columns.next()?;
    columns.next().is_none().then_some(index)
}

fn table_hits(
    text: &str,
    lines: &mut [Line<'_>],
    mut index: usize,
    section: Option<usize>,
    table: Table,
    hits: &mut Vec<Hit>,
) -> usize {
    while index < lines.len() {
        let raw = lines[index].raw;
        let next = lines.get(index + 1).map_or("", |line| line.raw);
        if !raw.contains('|') || is_heading(raw, next) || table_header(raw, next).is_some() {
            break;
        }
        let cells = table_cells(raw);
        lines[index].section = section;
        if cells.len() != table.width {
            lines[index].suspect = true;
            index += 1;
            continue;
        }
        for &column in &table.passwords {
            let value = value_inner(cells[column]);
            if !long_enough(value) {
                lines[index].suspect = true;
                continue;
            }
            let mut hit = Hit::new(Kind::Password, span_of(text, value));
            if let Some(account) = table
                .user
                .filter(|_| table.passwords.len() == 1)
                .map(|i| value_inner(cells[i]))
                .filter(|name| !name.is_empty())
            {
                hit.accounts.push(span_of(text, account));
            }
            hits.push(hit);
        }
        index += 1;
    }
    index
}

#[cfg(test)]
mod tests;
