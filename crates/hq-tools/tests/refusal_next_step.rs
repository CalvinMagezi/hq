//! Every refusal HQ can produce carries its next step, as a test.
//!
//! A refusal that only says "no" leaves the owner (or the model, which then tells the owner) with
//! nowhere to go. The rule: a message that refuses something names what to do next: a card to
//! approve, a setting to change, a tool to use instead, or who to ask.
//!
//! This reads the non-test source of the files that produce refusals (`SURFACES`) and looks at
//! every string literal that reads like a refusal ("cannot", "not allowed", "denied", ...). One
//! that names no next step must be listed in `refusal_baseline.txt`. The baseline can only shrink,
//! like `layers.toml`: a new offender fails, and so does a baseline line that no longer matches
//! anything, so the change that fixes a message deletes its line. Print the current offenders in
//! baseline form with `REFUSAL_PRINT=1 cargo test -p hq-tools --test refusal_next_step -- --nocapture`.
//!
//! It is a heuristic over text, not a proof: it cannot see a message built from pieces, and a
//! next step it accepts may be weak. It exists so a new dead end is a decision a reviewer sees,
//! not an accident. The scanner is itself tested on planted examples.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

/// Files and folders (relative to `crates/`) whose strings the owner or the model reads as the
/// answer to a refused request. Developer-facing error plumbing is deliberately not here.
const SURFACES: &[&str] = &[
    "hq-agent/src/governance",
    "hq-agent/src/session/routing.rs",
    "hq-agent/src/coding/bash.rs",
    "hq-agent/src/budget_gate.rs",
    "hq-core/src/merge_check.rs",
    "hq-core/src/self_management.rs",
    "hq-tools-web/src/web/ssrf.rs",
    "hq-tools-web/src/web/fetch.rs",
    "hq-tools/src/a2a.rs",
    "hq-tools/src/background_turns.rs",
    "hq-tools/src/config_edit.rs",
    "hq-tools/src/host_run.rs",
    "hq-tools/src/host_update",
    "hq-tools/src/pr_merge.rs",
    "hq-tools/src/harness_session",
];

/// Files inside a surface that only measure or print, never answer a request.
const EXCLUDED: &[&str] = &["hq-agent/src/governance/injection_eval.rs"];

/// Phrases that make a string a refusal. Matched on the lowercased text.
const REFUSES: &[&str] = &[
    "cannot",
    "can't",
    "not allowed",
    "not permitted",
    "denied",
    "blocked",
    "refused",
    "refuses",
    "never merged",
    "only the user",
    "only the owner",
];

/// Words that start a next step (whole words).
const NEXT_STEP: &[&str] = &[
    "card",
    "cards",
    "approve",
    "approval",
    "approvals",
    "ask",
    "setting",
    "settings",
    "config",
    "configure",
    "enable",
    "enabled",
    "instead",
    "try",
    "owner",
    "tell",
    "open",
    "connect",
    "install",
    "retry",
    "start",
    "again",
    "wait",
    "switch",
    "use",
    "run",
    "send",
    "give",
    "pick",
    "choose",
    "grant",
    "allow",
];

/// Shortest string looked at: shorter ones are labels, not messages. The longest: a longer one is
/// a tool description or a help text, not a refusal.
const MIN_CHARS: usize = 30;
const MAX_CHARS: usize = 220;
/// Characters of the message kept in a baseline line.
const KEY_CHARS: usize = 70;

fn crates_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates dir")
        .to_path_buf()
}

/// Every string literal in `source` outside comments, with its line, up to the first
/// `#[cfg(test)]` (tests sit at the end of a file here). Handles escapes, line continuations,
/// raw strings and char literals.
fn literals(source: &str) -> Vec<(usize, String)> {
    let source = source
        .find("#[cfg(test)]")
        .map_or(source, |at| &source[..at]);
    let b: Vec<char> = source.chars().collect();
    let (mut i, mut line) = (0, 1);
    let mut out = Vec::new();
    while i < b.len() {
        let c = b[i];
        match c {
            '\n' => {
                line += 1;
                i += 1;
            }
            '/' if b.get(i + 1) == Some(&'/') => {
                while i < b.len() && b[i] != '\n' {
                    i += 1;
                }
            }
            '/' if b.get(i + 1) == Some(&'*') => {
                i += 2;
                while i + 1 < b.len() && !(b[i] == '*' && b[i + 1] == '/') {
                    line += usize::from(b[i] == '\n');
                    i += 1;
                }
                i += 2;
            }
            'r' if matches!(b.get(i + 1), Some('"' | '#'))
                && (i == 0 || !(b[i - 1].is_alphanumeric() || b[i - 1] == '_')) =>
            {
                let hashes = b[i + 1..].iter().take_while(|c| **c == '#').count();
                if b.get(i + 1 + hashes) != Some(&'"') {
                    i += 1;
                    continue;
                }
                let start = i + 2 + hashes;
                let close: Vec<char> = std::iter::once('"')
                    .chain(std::iter::repeat_n('#', hashes))
                    .collect();
                let mut j = start;
                while j + close.len() <= b.len() && b[j..j + close.len()] != close[..] {
                    j += 1;
                }
                let text: String = b[start..j.min(b.len())].iter().collect();
                out.push((line, text.clone()));
                line += text.matches('\n').count();
                i = j + close.len();
            }
            '"' => {
                let at = line;
                let mut j = i + 1;
                let mut text = String::new();
                while j < b.len() && b[j] != '"' {
                    if b[j] == '\\' {
                        match b.get(j + 1) {
                            Some('\n') => {
                                line += 1;
                                j += 2;
                                while j < b.len() && b[j].is_whitespace() {
                                    line += usize::from(b[j] == '\n');
                                    j += 1;
                                }
                            }
                            Some('n' | 't') => {
                                text.push(' ');
                                j += 2;
                            }
                            Some(other) => {
                                text.push(*other);
                                j += 2;
                            }
                            None => j += 1,
                        }
                        continue;
                    }
                    line += usize::from(b[j] == '\n');
                    text.push(b[j]);
                    j += 1;
                }
                out.push((at, text));
                i = j + 1;
            }
            '\'' => {
                // A char literal ('x', '\n') is skipped; a lifetime ('a) is not one.
                let rest: String = b[i + 1..(i + 5).min(b.len())].iter().collect();
                let is_char = rest.starts_with('\\') && rest.chars().nth(2) == Some('\'')
                    || rest.chars().nth(1) == Some('\'') && !rest.starts_with('\\');
                i += if is_char {
                    if rest.starts_with('\\') { 4 } else { 3 }
                } else {
                    1
                };
            }
            _ => i += 1,
        }
    }
    out
}

/// Lines that hold something other than an answer: a log call, a schema description, a doc line.
fn is_plumbing(line_text: &str) -> bool {
    let t = line_text.trim_start();
    ["warn!", "debug!", "info!", "error!", "trace!", "///", "//!", "println!", "eprintln!"]
        .iter()
        .any(|p| t.contains(p))
        || line_text.contains("\"description\"")
        || line_text.contains("description:")
        // A reply that carries its own `"next"` or `"how"` field already points on.
        || line_text.contains("\"next\":")
        || line_text.contains("\"how\":")
}

/// Whether the literal on `line` (1-based) is plumbing: on a plumbing line itself, or within the
/// few lines of a log call that opened above it (`debug!(` then the message on its own line).
fn in_plumbing(lines: &[&str], line: usize) -> bool {
    let at = line - 1;
    if lines.get(at).is_some_and(|l| is_plumbing(l)) {
        return true;
    }
    (at.saturating_sub(3)..at).any(|i| {
        let t = lines[i].trim_start();
        ["warn!(", "debug!(", "info!(", "error!(", "trace!("]
            .iter()
            .any(|p| t.starts_with(p))
            && !lines[i].contains(");")
    })
}

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// Whether `message` reads as a refusal.
fn refuses(message: &str) -> bool {
    let lower = message.to_lowercase();
    (MIN_CHARS..=MAX_CHARS).contains(&message.chars().count())
        && REFUSES.iter().any(|p| lower.contains(p))
}

/// Whether `message` points anywhere: a word that starts a next step (`use`, `ask`, `settings`...),
/// something in code font, or a tool or setting name written with underscores (`host_run`).
fn has_next_step(message: &str) -> bool {
    message.contains('`')
        || message
            .split_whitespace()
            .any(|w| w.trim_matches(|c: char| !c.is_alphanumeric()).contains('_'))
        || words(message)
            .iter()
            .any(|w| NEXT_STEP.contains(&w.as_str()))
}

/// The baseline line for one offender: `file :: first words of the message`.
fn key(file: &str, message: &str) -> String {
    let flat = message.split_whitespace().collect::<Vec<_>>().join(" ");
    let cut: String = flat.chars().take(KEY_CHARS).collect();
    format!("{file} :: {}", cut.trim_end())
}

/// The refusals in `source` that name no next step, as baseline keys.
fn offenders(file: &str, source: &str) -> Vec<String> {
    let lines: Vec<&str> = source.lines().collect();
    literals(source)
        .into_iter()
        .filter(|(line, text)| refuses(text) && !has_next_step(text) && !in_plumbing(&lines, *line))
        .map(|(_, text)| key(file, &text))
        .collect()
}

fn rust_files(path: &Path, out: &mut Vec<PathBuf>) {
    if path.is_file() {
        out.push(path.to_path_buf());
        return;
    }
    let mut entries: Vec<_> = fs::read_dir(path).unwrap().flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if p.is_dir() {
            if name != "tests" {
                rust_files(&p, out);
            }
        } else if name.ends_with(".rs") && name != "tests.rs" && !name.ends_with("_tests.rs") {
            out.push(p);
        }
    }
}

fn current_offenders() -> BTreeSet<String> {
    let root = crates_dir();
    let mut found = BTreeSet::new();
    for surface in SURFACES {
        let mut files = Vec::new();
        let path = root.join(surface);
        assert!(path.exists(), "SURFACES names {surface}, which is gone");
        rust_files(&path, &mut files);
        for f in files {
            let rel = f
                .strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if EXCLUDED.contains(&rel.as_str()) {
                continue;
            }
            found.extend(offenders(&rel, &fs::read_to_string(&f).unwrap()));
        }
    }
    found
}

fn baseline() -> BTreeSet<String> {
    include_str!("refusal_baseline.txt")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(str::to_string)
        .collect()
}

#[test]
fn every_refusal_names_a_next_step_or_is_on_the_shrinking_baseline() {
    let found = current_offenders();
    if std::env::var_os("REFUSAL_PRINT").is_some() {
        for line in &found {
            println!("{line}");
        }
    }
    let known = baseline();
    let new: Vec<_> = found.difference(&known).collect();
    assert!(
        new.is_empty(),
        "a refusal names no next step (a card, a setting, a tool to use instead, or who to ask). \
         Say what to do next in the message; do not add it to refusal_baseline.txt:\n{}",
        new.iter()
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    );
    let fixed: Vec<_> = known.difference(&found).collect();
    assert!(
        fixed.is_empty(),
        "these baseline lines no longer match a refusal: delete them from refusal_baseline.txt:\n{}",
        fixed
            .iter()
            .map(|s| s.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    );
}

#[test]
fn the_scanner_catches_a_planted_dead_end_and_accepts_a_next_step() {
    let dead = r#"
fn a() -> String { "Access denied: the folder is outside what HQ may read.".into() }
"#;
    assert_eq!(offenders("x.rs", dead).len(), 1);

    let with_step = r#"
fn a() -> String { "Access denied: the folder is outside what HQ may read. Ask the owner to allow it.".into() }
fn b() -> String { "Fetching private addresses is not permitted; use `web_search` instead".into() }
fn c() -> String {
    "this turn cannot change settings; \
     the owner can, in the Settings page"
        .into()
}
"#;
    assert!(
        offenders("x.rs", with_step).is_empty(),
        "{:?}",
        offenders("x.rs", with_step)
    );

    // Raw strings, a multi-line message and a char literal do not confuse the reader.
    let tricky = "fn a() { let q = '\"'; let r = r#\"this call is not allowed here at all\"#; }\n";
    assert_eq!(offenders("x.rs", tricky).len(), 1);

    // Logs, descriptions, comments, short labels and test code are not refusals.
    let quiet = r#"
// the user cannot do this and it is not allowed anywhere at all
fn a() {
    warn!(error = "session cannot be reached right now, giving up");
    let d = json!({ "description": "the value is never allowed to be empty or blank" });
    let s = "denied";
}
#[cfg(test)]
mod tests { fn t() { let _ = "this is blocked and cannot ever be done by anyone"; } }
"#;
    assert!(
        offenders("x.rs", quiet).is_empty(),
        "{:?}",
        offenders("x.rs", quiet)
    );
}

#[test]
fn the_baseline_has_no_duplicates_and_no_stale_surface() {
    let text = include_str!("refusal_baseline.txt");
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect();
    let unique: BTreeSet<&&str> = lines.iter().collect();
    assert_eq!(lines.len(), unique.len(), "duplicate baseline lines");
    for l in lines {
        let file = l.split(" :: ").next().unwrap();
        assert!(
            SURFACES.iter().any(|s| file.starts_with(s)),
            "{file} is not under a surface in SURFACES"
        );
    }
}

#[test]
fn a_tool_name_or_a_wrapped_log_call_is_not_a_dead_end() {
    // A snake_case name is a tool or setting to go to.
    let named = r#"fn a() -> String { "That session cannot be reached; read harness_session_logs.".into() }"#;
    assert!(offenders("x.rs", named).is_empty());
    // The message of a log call that wraps onto its own line is not an answer to anyone.
    let logged = "fn a() {\n    debug!(\n        tool = t,\n        \"path access denied by governance, nothing was read\"\n    );\n}\n";
    assert!(offenders("x.rs", logged).is_empty());
    // A string after a finished log call still counts.
    let after = "fn a() -> String {\n    debug!(x = 1);\n    \"Access denied: the folder is outside what HQ may read.\".into()\n}\n";
    assert_eq!(offenders("x.rs", after).len(), 1);
}
