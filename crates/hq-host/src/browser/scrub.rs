//! For ten minutes after a saved login is typed, its values are cut out of everything the browser
//! hands back: a page that echoes a password (a "show password" toggle, a bad error message, a
//! sign-in form that puts it in the address) must not give it to the model. The extension already
//! withholds the filled fields themselves; this is the second layer. Exact runs only, so a page
//! that rewrites the value (reverses it, say) is not caught: a page that receives a password can
//! do anything with it, and the list of sites it may be typed on is the defence against that.

use base64::Engine as _;
use serde_json::Value;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

/// How long after a fill its values are cut out.
pub const WINDOW: Duration = Duration::from_secs(10 * 60);
/// A shorter value is left alone: cutting it would mangle ordinary output. No saved password is
/// shorter (`browser_logins::MIN_PASSWORD_CHARS`).
pub const MIN_CHARS: usize = crate::browser_logins::MIN_PASSWORD_CHARS;
const CUT: &str = "[saved login]";
/// Fields that hold an encoded picture, where a short match is chance and a cut breaks it.
const PICTURE_KEYS: [&str; 2] = ["data_b64", "data"];

type Needles = Vec<(Zeroizing<String>, Instant)>;

static NEEDLES: Mutex<Needles> = Mutex::new(Vec::new());

fn needles() -> std::sync::MutexGuard<'static, Needles> {
    NEEDLES.lock().unwrap_or_else(|e| e.into_inner())
}

fn percent(value: &str, keep: &str, space_as_plus: bool, upper: bool) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || keep.as_bytes().contains(&byte) {
            out.push(byte as char);
        } else if byte == b' ' && space_as_plus {
            out.push('+');
        } else if upper {
            out.push_str(&format!("%{byte:02X}"));
        } else {
            out.push_str(&format!("%{byte:02x}"));
        }
    }
    out
}

/// The forms a value commonly comes back in: as typed, in an address, in a form body, in JSON,
/// in base64.
fn forms(value: &str) -> Vec<String> {
    let mut out = vec![value.to_string()];
    for upper in [true, false] {
        // `encodeURIComponent`, a form body, and everything encoded.
        out.push(percent(value, "-_.!~*'()", false, upper));
        out.push(percent(value, "-_.*", true, upper));
        out.push(percent(value, "-_.~", false, upper));
    }
    let quoted = Value::from(value).to_string();
    out.push(quoted[1..quoted.len() - 1].to_string());
    let b64 = base64::engine::general_purpose::STANDARD_NO_PAD.encode(value);
    let url64 = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(value);
    out.push(b64);
    out.push(url64);
    out.sort();
    out.dedup();
    out
}

/// Starts (or renews) the window for one typed value.
pub(crate) fn remember(value: &str) {
    if value.chars().count() < MIN_CHARS {
        return;
    }
    let until = Instant::now() + WINDOW;
    let mut held = needles();
    for form in forms(value) {
        held.retain(|(n, _)| **n != form);
        held.push((Zeroizing::new(form), until));
    }
    // Longest first, so a longer form is not left half cut by a shorter one inside it.
    held.sort_by_key(|(n, _)| std::cmp::Reverse(n.len()));
}

/// `text` with every remembered value cut out.
pub(crate) fn text(text: &str) -> String {
    let now = Instant::now();
    let mut held = needles();
    held.retain(|(_, until)| *until > now);
    let mut out = text.to_string();
    for (needle, _) in held.iter() {
        if out.contains(needle.as_str()) {
            out = out.replace(needle.as_str(), CUT);
        }
    }
    out
}

/// Cuts every remembered value out of every string in `value`.
pub(crate) fn value(value: &mut Value) {
    match value {
        Value::String(s) => *s = text(s),
        Value::Array(list) => list.iter_mut().for_each(self::value),
        Value::Object(map) => map
            .iter_mut()
            .filter(|(k, _)| !PICTURE_KEYS.contains(&k.as_str()))
            .for_each(|(_, v)| self::value(v)),
        _ => {}
    }
}
