//! `REGEXMATCH`, `REGEXEXTRACT` and `REGEXREPLACE`, with Google Sheets' meaning: the pattern may
//! match anywhere in the text, the dialect is RE2's (the `regex` crate has no backtracking, so a
//! pattern from a file cannot run away), and a pattern that does not compile is `#VALUE!`.
//! A pattern with more than one capture group would return several cells in Sheets, which this
//! engine cannot show, so it is "cannot calculate" rather than a guess.

use regex::RegexBuilder;

use crate::value::{CalcError, Value};

/// Longest pattern and longest text read, so a hostile file cannot ask for much work.
const MAX_PATTERN_CHARS: usize = 512;
const MAX_TEXT_CHARS: usize = 32_767;
/// Compiled-program budget, in bytes (the crate's default is 10 MB).
const SIZE_LIMIT: usize = 1 << 20;

pub(super) fn apply(
    name: &str,
    text: &str,
    pattern: &str,
    replacement: Option<&str>,
) -> Result<Value, CalcError> {
    if pattern.chars().count() > MAX_PATTERN_CHARS || text.chars().count() > MAX_TEXT_CHARS {
        return Err(CalcError::Value);
    }
    let re = RegexBuilder::new(pattern)
        .size_limit(SIZE_LIMIT)
        .build()
        .map_err(|_| CalcError::Value)?;
    match name {
        "REGEXMATCH" => Ok(Value::Bool(re.is_match(text))),
        "REGEXEXTRACT" => {
            if re.captures_len() > 2 {
                return Err(CalcError::Name);
            }
            match re.captures(text) {
                None => Err(CalcError::Na),
                Some(caps) => {
                    // One group: that group; none: the whole match.
                    let m = caps.get(usize::from(re.captures_len() == 2));
                    Ok(Value::Text(m.map_or("", |m| m.as_str()).to_string()))
                }
            }
        }
        _ => {
            let replacement = replacement.unwrap_or_default();
            Ok(Value::Text(re.replace_all(text, replacement).into_owned()))
        }
    }
}
