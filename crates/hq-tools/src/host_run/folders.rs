//! Making a folder, or removing an empty one, among the owner's own files and in `/tmp`.
//!
//! Nothing that was there can be lost: `mkdir` stops at a folder that is already there and `rmdir`
//! at one that holds anything. So neither is the owner's to decide, wherever it is run from. Hidden
//! folders, the home `Library` and anything secret-shaped stay with the owner, since a program may
//! read meaning into one being there.
//!
//! A shell line that only asks because one of these sits among looks is sent back to the model to
//! be called apart (`everyday::as_its_own_call`): the line as a whole may hold a glob or a
//! variable, which HQ cannot read with certainty, and runs sealed where nothing can be removed.

use serde_json::{Value, json};

use super::probe::{below_home, sensitive_name};
use super::walk_away::shell;
use super::{everyday, jobs, words};

/// Folders named in one call, so a card never has to.
const MAX_FOLDERS: usize = 8;

/// Whether all `args` does is make folders or remove empty ones.
pub fn only(args: &Value) -> bool {
    if jobs::background(args) || args.get(everyday::FULL_ARG).and_then(Value::as_bool) == Some(true)
    {
        return false;
    }
    let (Some(argv), Some(cwd)) = (words(args), args.get("cwd").and_then(Value::as_str)) else {
        return false;
    };
    let Some((program, rest)) = argv.split_first() else {
        return false;
    };
    let folders = match program.as_str() {
        "mkdir" | "/bin/mkdir" => match rest.split_first() {
            Some((flag, tail)) if flag == "-p" => tail,
            _ => rest,
        },
        "rmdir" | "/bin/rmdir" => rest,
        _ => return false,
    };
    !folders.is_empty() && folders.len() <= MAX_FOLDERS && folders.iter().all(|w| own(w, cwd))
}

/// Whether `word`, from `cwd`, names a plain folder below a home folder or in `/tmp`.
pub(super) fn own(word: &str, cwd: &str) -> bool {
    if word.is_empty() || word.starts_with(['-', '~']) || word.chars().any(char::is_control) {
        return false;
    }
    let full = if word.starts_with('/') {
        word.to_string()
    } else {
        format!("{}/{word}", cwd.trim_end_matches('/'))
    };
    let parts: Vec<&str> = full.split('/').filter(|c| !c.is_empty()).collect();
    // `.`, `..` and hidden folders alike.
    if !full.starts_with('/')
        || parts
            .iter()
            .any(|c| c.starts_with('.') || sensitive_name(c))
    {
        return false;
    }
    match parts.as_slice() {
        ["tmp", _, ..] | ["private", "tmp", _, ..] => true,
        _ => below_home(&full).is_some_and(|below| !below.is_empty()),
    }
}

/// The folder command that `part` of a shell line is, when it is one that needs no card.
pub(super) fn step(part: &str, cwd: &str) -> Option<Vec<String>> {
    let mut steps = shell::steps(part)?;
    let step = steps.pop()?;
    let alone = steps.is_empty() && step.writes.is_empty();
    (alone && only(&json!({ "cwd": cwd, "argv": step.argv }))).then_some(step.argv)
}

/// A shell line cut where one command ends and the next begins, quotes respected. `None` when it
/// holds something that moves those places about (a variable, a subshell, an escape, a comment).
pub(super) fn cut(line: &str) -> Option<Vec<&str>> {
    let mut parts = Vec::new();
    let (mut start, mut quote) = (0, None);
    for (at, c) in line.char_indices() {
        match (quote, c) {
            (Some(open), c) if c == open => quote = None,
            (Some('"'), '$' | '`' | '\\') => return None,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(c),
            (None, '\\' | '$' | '`' | '(' | ')' | '{' | '}' | '<' | '#') => return None,
            // `2>&1` and `&>` are part of a redirect.
            (None, '&') if line[..at].ends_with('>') || line[at + 1..].starts_with('>') => {}
            (None, ';' | '&' | '|' | '\n') => {
                parts.push(&line[start..at]);
                start = at + 1;
            }
            _ => {}
        }
    }
    if quote.is_some() {
        return None;
    }
    parts.push(&line[start..]);
    Some(
        parts
            .into_iter()
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .collect(),
    )
}

#[cfg(test)]
mod tests;
