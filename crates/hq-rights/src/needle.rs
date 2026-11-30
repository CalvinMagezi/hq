//! The spellings searched for. Matching is ASCII case-insensitive: SQLite's `lower()` and the file
//! pass both fold ASCII only, so the two passes agree and Unicode case variants are said to be missed.

use std::fmt;

use crate::error::{Error, Result};

pub(crate) const MAX_NAME_BYTES: usize = 512;
/// Shorter names match inside too many other words to be worth counting.
pub(crate) const MIN_NAME_CHARS: usize = 3;
/// A spelling this short (a slug of a name that is mostly punctuation) is dropped.
const MIN_SPELLING_BYTES: usize = 3;

/// A name to look for. `Debug` never prints it.
pub struct Needle {
    /// Lower-cased spellings: as typed, JSON-escaped, URL-encoded (`%20` and `+`) and slugged.
    texts: Vec<String>,
}

impl fmt::Debug for Needle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Needle({} spellings)", self.texts.len())
    }
}

impl Needle {
    pub fn new(name: &str) -> Result<Self> {
        let name = name.trim();
        if name.is_empty() {
            return Err(Error::EmptyName);
        }
        if name.chars().count() < MIN_NAME_CHARS {
            return Err(Error::NameTooShort);
        }
        if name.len() > MAX_NAME_BYTES {
            return Err(Error::NameTooLong);
        }
        let mut texts: Vec<String> = Vec::new();
        for v in [
            name.to_owned(),
            json_escaped(name, false),
            json_escaped(name, true),
            url_encoded(name, false),
            url_encoded(name, true),
            slug(name, '-'),
            slug(name, '_'),
        ] {
            let v = v.to_ascii_lowercase();
            if v.len() >= MIN_SPELLING_BYTES && !texts.contains(&v) {
                texts.push(v);
            }
        }
        Ok(Self { texts })
    }

    /// The spellings as text, for database values and file names.
    pub(crate) fn texts(&self) -> impl Iterator<Item = &str> {
        self.texts.iter().map(String::as_str)
    }

    /// The spellings as bytes for file contents: UTF-8, UTF-16 little endian and big endian.
    pub(crate) fn byte_spellings(&self) -> Vec<Vec<u8>> {
        let mut out: Vec<Vec<u8>> = Vec::new();
        for t in &self.texts {
            let units: Vec<u16> = t.encode_utf16().collect();
            let le = units.iter().flat_map(|u| u.to_le_bytes()).collect();
            let be = units.iter().flat_map(|u| u.to_be_bytes()).collect();
            for v in [t.as_bytes().to_vec(), le, be] {
                if !out.contains(&v) {
                    out.push(v);
                }
            }
        }
        out
    }
}

/// The name as a URL query holds it: everything but unreserved characters is `%XX`, and a space is
/// `%20` or, with `plus`, `+`.
fn url_encoded(s: &str, plus: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            b' ' if plus => out.push('+'),
            _ => out.push_str(&format!("%{b:02x}")),
        }
    }
    out
}

/// The name as a file name or link slug: runs of anything that is not a letter or digit become one
/// `sep`.
fn slug(s: &str, sep: char) -> String {
    let mut out = String::with_capacity(s.len());
    let mut pending = false;
    for c in s.chars() {
        if c.is_alphanumeric() {
            if pending && !out.is_empty() {
                out.push(sep);
            }
            pending = false;
            out.push(c);
        } else {
            pending = true;
        }
    }
    out
}

/// The text as it appears inside a JSON string. With `ascii` every non-ASCII char is `\uXXXX`.
fn json_escaped(s: &str, ascii: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c if ascii && !c.is_ascii() => {
                let mut units = [0u16; 2];
                for u in c.encode_utf16(&mut units) {
                    out.push_str(&format!("\\u{u:04x}"));
                }
            }
            c => out.push(c),
        }
    }
    out
}

/// Counts non-overlapping matches of one spelling across chunks of a stream, folding ASCII case as
/// it goes. Memory is one chunk plus the spelling's length.
pub(crate) struct Matcher {
    needle: Vec<u8>,
    carry: Vec<u8>,
    buf: Vec<u8>,
    pub count: u64,
}

impl Matcher {
    pub fn new(needle: &[u8]) -> Self {
        Self {
            needle: needle.to_ascii_lowercase(),
            carry: Vec::new(),
            buf: Vec::new(),
            count: 0,
        }
    }
    pub fn feed(&mut self, chunk: &[u8]) {
        self.buf.clear();
        self.buf.extend_from_slice(&self.carry);
        self.buf.extend(chunk.iter().map(u8::to_ascii_lowercase));
        let n = self.needle.len();
        let mut i = 0;
        while i + n <= self.buf.len() {
            if self.buf[i..i + n] == self.needle[..] {
                self.count += 1;
                i += n;
            } else {
                i += 1;
            }
        }
        // A match that straddles the next chunk starts in the last n-1 bytes. Bytes already
        // consumed by a match are dropped so they cannot match twice.
        let keep_from = self.buf.len().saturating_sub(n - 1).max(i);
        self.carry.clear();
        self.carry.extend_from_slice(&self.buf[keep_from..]);
    }
}

/// How many times the text holds the name, over all spellings. Used for names of files.
pub(crate) fn count_in(needle: &Needle, text: &str) -> u64 {
    needle
        .texts()
        .map(|v| {
            let mut m = Matcher::new(v.as_bytes());
            m.feed(text.as_bytes());
            m.count
        })
        .sum()
}

/// Occurrences of any spelling in `text`, as (whole word, inside a longer word). A boundary is a
/// letter or digit (Unicode aware) touching the match on a side where the spelling itself ends in
/// a letter or digit, so "Ann" is not whole in "annual".
pub(crate) fn word_hits(needle: &Needle, text: &str) -> (u64, u64) {
    let lower = text.to_ascii_lowercase();
    needle.texts().fold((0, 0), |(w, i), s| {
        let (sw, si) = spelling_hits(s, &lower);
        (w + sw, i + si)
    })
}

/// As [`word_hits`] for one spelling, in text already lower-cased (ASCII).
pub(crate) fn spelling_hits(spelling: &str, lower: &str) -> (u64, u64) {
    let (mut whole, mut inside) = (0, 0);
    let first = spelling.chars().next().is_some_and(char::is_alphanumeric);
    let last = spelling
        .chars()
        .next_back()
        .is_some_and(char::is_alphanumeric);
    for (at, m) in lower.match_indices(spelling) {
        let before = lower[..at]
            .chars()
            .next_back()
            .is_some_and(char::is_alphanumeric);
        let after = lower[at + m.len()..]
            .chars()
            .next()
            .is_some_and(char::is_alphanumeric);
        if (first && before) || (last && after) {
            inside += 1;
        } else {
            whole += 1;
        }
    }
    (whole, inside)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_words_are_told_from_words_that_contain_the_name() {
        let n = Needle::new("Ann").unwrap();
        assert_eq!(
            word_hits(&n, "Ann paid. annual, Hannah, (ANN), Anné"),
            (2, 3)
        );
        let n = Needle::new("Zoë Müller").unwrap();
        assert_eq!(word_hits(&n, "zoë müller, xzoë müllerx"), (1, 1));
    }

    #[test]
    fn a_match_split_across_chunks_counts_once() {
        let mut m = Matcher::new(b"abab");
        for chunk in ["xxA", "Ba", "bab", "ab"] {
            m.feed(chunk.as_bytes());
        }
        assert_eq!(m.count, 2);
    }

    #[test]
    fn spellings_cover_json_url_slug_and_utf16() {
        let n = Needle::new("Zyxqv \"Plum\"").unwrap();
        let all: Vec<_> = n.texts().collect();
        assert!(all.contains(&"zyxqv \\\"plum\\\""));
        assert!(all.contains(&"zyxqv%20%22plum%22"));
        assert!(all.contains(&"zyxqv+%22plum%22"));
        assert!(all.contains(&"zyxqv-plum") && all.contains(&"zyxqv_plum"));
        let bytes = n.byte_spellings();
        let le: Vec<u8> = "zyxqv \"plum\""
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let be: Vec<u8> = "zyxqv \"plum\""
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect();
        assert!(bytes.contains(&le) && bytes.contains(&be));
        assert_eq!(Needle::new("plain").unwrap().texts().count(), 1);
        assert!(matches!(Needle::new("  "), Err(Error::EmptyName)));
        assert!(matches!(Needle::new(" ab "), Err(Error::NameTooShort)));
        assert!(Needle::new("a-b").is_ok());
    }
}
