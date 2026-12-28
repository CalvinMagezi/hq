//! Repairs a failed formatter check without the model, from the diff the check printed.
//!
//! A phone has no formatter, so a model fixing a format failure applies it by hand: slow, paid
//! for, and able to break the syntax it was only meant to lay out. `cargo fmt --check` (and any
//! step that ends in `git diff`) prints the exact change, so it is applied as it stands.
//!
//! The log is untrusted: a test can print anything that looks like a diff. So a hunk is applied
//! only to a file this session already changed, only where its old lines are exactly what the
//! file holds, and only when the whole file it leaves differs in layout alone: the same code
//! tokens in the same order, apart from separators and the order of import lines. Anything else
//! leaves the checkout untouched and the model gets the failure as before.

use anyhow::{Result, bail};
use regex::Regex;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::LazyLock;

/// Languages where moving whitespace keeps the meaning, so the layout guard can judge them.
const LAYOUT_SAFE: [&str; 12] = [
    "rs", "dart", "js", "jsx", "ts", "tsx", "kt", "go", "java", "swift", "css", "json",
];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Hunk {
    /// The path as the check printed it.
    pub path: String,
    /// First old line, from 1. For a hunk with no old lines, the line it goes after.
    pub start: usize,
    pub old: Vec<String>,
    pub new: Vec<String>,
}

static RUSTFMT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^Diff in (.+?)(?::| at line )(\d+):$").unwrap());
static UNIFIED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^@@ -(\d+)(?:,(\d+))? \+\d+(?:,(\d+))? @@").unwrap());

/// Every hunk in `log`, in `rustfmt --check` or unified diff form.
pub fn parse(log: &str) -> Vec<Hunk> {
    let lines: Vec<&str> = log.lines().collect();
    let mut hunks = Vec::new();
    let mut file = String::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        i += 1;
        if let Some(c) = RUSTFMT.captures(line) {
            let mut h = Hunk {
                path: c[1].to_string(),
                start: c[2].parse().unwrap_or(0),
                ..Hunk::default()
            };
            while i < lines.len() && take(lines[i], &mut h) {
                i += 1;
            }
            hunks.push(h);
        } else if let Some(path) = line.strip_prefix("+++ ") {
            let path = path.split('\t').next().unwrap_or(path);
            file = path.strip_prefix("b/").unwrap_or(path).to_string();
        } else if let Some(c) = UNIFIED.captures(line) {
            let count = |n: usize| c.get(n).map_or(1, |m| m.as_str().parse().unwrap_or(0));
            let (old, new): (usize, usize) = (count(2), count(3));
            let mut h = Hunk {
                path: file.clone(),
                start: c[1].parse().unwrap_or(0),
                ..Hunk::default()
            };
            while i < lines.len() && (h.old.len() < old || h.new.len() < new) {
                let l = lines[i];
                if l.starts_with('\\') {
                    i += 1;
                    continue;
                }
                // A blank context line whose one space was trimmed away.
                if !take(if l.is_empty() { " " } else { l }, &mut h) {
                    break;
                }
                i += 1;
            }
            // A cut log leaves a hunk short of its count: half a change is not applied.
            if h.old.len() == old && h.new.len() == new && !file.is_empty() {
                hunks.push(h);
            }
        }
    }
    hunks.retain(|h| h.old != h.new);
    hunks
}

fn take(line: &str, h: &mut Hunk) -> bool {
    match line.split_at_checked(1) {
        Some((" ", rest)) => {
            h.old.push(rest.to_string());
            h.new.push(rest.to_string());
        }
        Some(("-", rest)) => h.old.push(rest.to_string()),
        Some(("+", rest)) => h.new.push(rest.to_string()),
        _ => return false,
    }
    true
}

/// The code tokens of a file: those of import and `mod` lines, sorted, since a formatter
/// reorders them, and the rest in order. Separators a formatter adds or drops are left out.
fn tokens(text: &str, rust: bool) -> (Vec<String>, Vec<String>, i64) {
    let (mut imports, mut code) = (Vec::new(), String::new());
    let mut braces = 0i64;
    let mut open = 0i64;
    let mut chunk: Option<String> = None;
    for line in text.lines() {
        let t = line.trim_start();
        let starts = chunk.is_none()
            && [
                "use ",
                "pub use ",
                "pub(crate) use ",
                "pub(super) use ",
                "mod ",
                "pub mod ",
                "pub(crate) mod ",
                "import ",
                "export '",
                "export {",
                "export * ",
            ]
            .iter()
            .any(|p| t.starts_with(p))
            // An inline `mod x {` holds code, whose order matters.
            && !(t.contains("mod ") && t.trim_end().ends_with('{'));
        if starts {
            (chunk, open) = (Some(String::new()), 0);
        }
        let Some(import) = chunk.as_mut() else {
            code.push_str(line);
            code.push('\n');
            continue;
        };
        import.push_str(line);
        import.push('\n');
        open += line.matches('{').count() as i64 - line.matches('}').count() as i64;
        let end = t.trim_end();
        if open <= 0 && (end.ends_with(';') || !end.ends_with(['{', ','])) {
            lex(import, rust, &mut imports, &mut braces);
            chunk = None;
        }
    }
    if let Some(unfinished) = chunk {
        code.push_str(&unfinished);
    }
    let mut rest = Vec::new();
    lex(&code, rust, &mut rest, &mut braces);
    imports.sort();
    (imports, rest, braces)
}

/// Words, string literals, whole comments and single marks. `,`, `;` and braces are counted
/// (braces) or dropped (the others).
fn lex(text: &str, rust: bool, out: &mut Vec<String>, braces: &mut i64) {
    let chars: Vec<char> = text.chars().collect();
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let from = i;
        i += 1;
        match c {
            _ if c.is_whitespace() => continue,
            ',' | ';' => continue,
            '{' => *braces += 1,
            '}' => *braces -= 1,
            '/' if chars.get(i) == Some(&'*') => {
                while i < chars.len() && !(chars[i] == '/' && chars[i - 1] == '*' && i > from + 2) {
                    i += 1;
                }
                i = (i + 1).min(chars.len());
                out.push(chars[from..i].iter().collect());
            }
            // To the end of the line, so code joined onto a comment does not match.
            '/' if chars.get(i) == Some(&'/') => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
                let comment: String = chars[from..i].iter().collect();
                out.push(comment.trim_end().to_string());
            }
            // A raw string ends at a quote and as many `#` as opened it.
            'r' if rust && raw_string_end(&chars, i).is_some() => {
                i = raw_string_end(&chars, i).unwrap_or(chars.len());
                out.push(chars[from..i].iter().collect());
            }
            // In Rust `'` also starts a lifetime: it opens a character only when one closes.
            '"' | '\'' | '`'
                if c != '\''
                    || !rust
                    || chars.get(i) == Some(&'\\')
                    || chars.get(i + 1) == Some(&'\'') =>
            {
                while i < chars.len() && chars[i] != c {
                    i += if chars[i] == '\\' { 2 } else { 1 };
                }
                i = (i + 1).min(chars.len());
                out.push(chars[from..i].iter().collect());
            }
            _ if word(c) => {
                while i < chars.len() && word(chars[i]) {
                    i += 1;
                }
                out.push(chars[from..i].iter().collect());
            }
            _ => out.push(c.to_string()),
        }
    }
}

/// Where a raw string that starts at `from`, just after its `r`, ends.
fn raw_string_end(chars: &[char], from: usize) -> Option<usize> {
    let hashes = chars[from..].iter().take_while(|c| **c == '#').count();
    let body = from + hashes;
    if chars.get(body) != Some(&'"') {
        return None;
    }
    let mut i = body + 1;
    while i < chars.len() {
        if chars[i] == '"' && chars[i + 1..].iter().take_while(|c| **c == '#').count() >= hashes {
            return Some(i + 1 + hashes);
        }
        i += 1;
    }
    Some(chars.len())
}

fn layout_only(old: &str, new: &str, rust: bool) -> bool {
    tokens(old, rust) == tokens(new, rust)
}

/// The file of `changed` that `printed` names. A check prints a runner's absolute path, or one
/// relative to the folder it ran in.
fn resolve<'a>(printed: &str, changed: &'a [String]) -> Option<&'a str> {
    let printed = printed.replace('\\', "/");
    let printed = printed.strip_prefix("./").unwrap_or(&printed);
    if let Some(c) = changed.iter().find(|c| c.as_str() == printed) {
        return Some(c);
    }
    let absolute = printed.starts_with('/') || printed.get(1..3) == Some(":/");
    if absolute {
        return changed
            .iter()
            .filter(|c| printed.ends_with(&format!("/{c}")))
            .max_by_key(|c| c.len())
            .map(String::as_str);
    }
    // Relative to a folder of the repository: only one changed file may end with it.
    let tail = format!("/{printed}");
    let mut under = changed.iter().filter(|c| c.ends_with(&tail));
    match (under.next(), under.next()) {
        (Some(c), None) => Some(c),
        _ => None,
    }
}

fn splice(text: &str, hunks: &mut [&Hunk]) -> Result<String> {
    let crlf = text.contains("\r\n");
    let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
    // Bottom up, so an earlier hunk's line numbers still hold.
    hunks.sort_by_key(|h| std::cmp::Reverse(h.start));
    let mut limit = lines.len();
    for h in hunks {
        let at = match h.old.is_empty() {
            true => h.start,
            false => h.start.saturating_sub(1),
        };
        let end = at + h.old.len();
        if end > limit
            || lines[at..end]
                .iter()
                .zip(&h.old)
                .any(|(a, b)| a.trim_end() != b.trim_end())
        {
            bail!("the diff does not match line {} of the file", h.start);
        }
        let new: Vec<String> = h
            .new
            .iter()
            .map(|l| match crlf && !l.ends_with('\r') {
                true => format!("{l}\r"),
                false => l.clone(),
            })
            .collect();
        lines.splice(at..end, new);
        limit = at;
    }
    Ok(lines.join("\n"))
}

/// Applies `hunks` to the checkout, all of them or none, and returns the files rewritten.
/// `changed` are the files this session wrote; no other file is touched.
pub fn apply(checkout: &Path, changed: &[String], hunks: &[Hunk]) -> Result<Vec<String>> {
    if hunks.is_empty() {
        bail!("the check printed no diff");
    }
    let mut by_file: BTreeMap<&str, Vec<&Hunk>> = BTreeMap::new();
    for h in hunks {
        let Some(file) = resolve(&h.path, changed) else {
            bail!("{} is not a file this session changed", h.path);
        };
        by_file.entry(file).or_default().push(h);
    }
    let mut out = Vec::new();
    for (file, mut list) in by_file {
        let target = checkout.join(file);
        if !std::fs::symlink_metadata(&target)?.is_file() {
            bail!("{file} is not a plain file");
        }
        let text = std::fs::read_to_string(&target)?;
        let fixed = splice(&text, &mut list)?;
        let ext = file.rsplit('.').next().unwrap_or_default();
        if !LAYOUT_SAFE.contains(&ext) || !layout_only(&text, &fixed, ext == "rs") {
            bail!("the diff for {file} changes more than layout");
        }
        if fixed != text {
            out.push((file.to_string(), target, fixed));
        }
    }
    for (_, target, fixed) in &out {
        std::fs::write(target, fixed)?;
    }
    Ok(out.into_iter().map(|(file, ..)| file).collect())
}

#[cfg(test)]
#[path = "fmt_fix_tests.rs"]
mod tests;
