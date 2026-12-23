//! The deterministic pre-publish guard of a native `hq-edge` session: what the coder changed
//! against the base commit (files, `+`/`-` lines), and whether any of it lies outside the paths
//! the session was told to work in. No model is involved anywhere in this module.
//!
//! The machine asks `Steps::preview` for a [`DiffStats`] before it pushes. With no declared
//! [`Scope`], or with every file inside it, the push goes ahead. Otherwise the session pauses and
//! HQ's driving turn decides (see `drift`).

use anyhow::{Result, bail};
use hq_core::text::counted;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;

/// Changed files named one by one in a completion payload; the rest are counted.
pub const MAX_LISTED_FILES: usize = 50;
/// The most paths a declared scope may hold.
const MAX_SCOPE_PATHS: usize = 32;
/// Beyond this many cells the exact line diff gives way to counting lines per distinct text.
const MAX_LCS_CELLS: usize = 4_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChangeKind {
    Added,
    Modified,
    Deleted,
}

/// What one file changed by, against the base commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileDiff {
    pub path: String,
    pub kind: ChangeKind,
    pub added: u32,
    pub removed: u32,
    /// The counts are an estimate: a binary file, or a base text that could not be read.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub approx: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffStats {
    pub files: Vec<FileDiff>,
}

impl DiffStats {
    pub fn added(&self) -> u32 {
        self.files.iter().map(|f| f.added).sum()
    }

    pub fn removed(&self) -> u32 {
        self.files.iter().map(|f| f.removed).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// The compact form HQ reads: totals, then the files with their own counts, and the files HQ
    /// approved outside the scope.
    pub fn compact(&self, approved_out_of_scope: &[String]) -> Value {
        let listed: Vec<Value> = self
            .files
            .iter()
            .take(MAX_LISTED_FILES)
            .map(|f| {
                json!({ "path": f.path, "kind": f.kind, "added": f.added, "removed": f.removed })
            })
            .collect();
        let mut out = json!({
            "files": self.files.len(),
            "added": self.added(),
            "removed": self.removed(),
            "changed": listed,
            "approved_out_of_scope": approved_out_of_scope,
        });
        if self.files.len() > MAX_LISTED_FILES {
            out["more"] = json!(self.files.len() - MAX_LISTED_FILES);
        }
        if self.files.iter().any(|f| f.approx) {
            out["approx"] = json!(true);
        }
        out
    }

    /// One line for a task comment or a chat message.
    pub fn line(&self) -> String {
        format!(
            "{}, +{} / -{}",
            counted(self.files.len(), "file"),
            self.added(),
            self.removed()
        )
    }
}

/// Lines added and removed turning `old` into `new`, and whether the figure is an estimate.
/// Exact (a longest common subsequence of the lines) unless the middle left after trimming the
/// shared head and tail is huge; then each distinct line is counted on both sides.
pub fn line_delta(old: &str, new: &str) -> (u32, u32, bool) {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let tail = a[head..]
        .iter()
        .rev()
        .zip(b[head..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let (a, b) = (&a[head..a.len() - tail], &b[head..b.len() - tail]);
    if a.is_empty() || b.is_empty() {
        return (b.len() as u32, a.len() as u32, false);
    }
    if a.len().saturating_mul(b.len()) > MAX_LCS_CELLS {
        let mut balance: HashMap<&str, i64> = HashMap::new();
        for l in a {
            *balance.entry(l).or_default() -= 1;
        }
        for l in b {
            *balance.entry(l).or_default() += 1;
        }
        let added: i64 = balance.values().filter(|v| **v > 0).sum();
        let removed: i64 = -balance.values().filter(|v| **v < 0).sum::<i64>();
        return (added as u32, removed as u32, true);
    }
    let width = b.len() + 1;
    let mut table = vec![0u32; (a.len() + 1) * width];
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            table[i * width + j] = if a[i - 1] == b[j - 1] {
                table[(i - 1) * width + j - 1] + 1
            } else {
                table[(i - 1) * width + j].max(table[i * width + j - 1])
            };
        }
    }
    let common = table[a.len() * width + b.len()];
    (b.len() as u32 - common, a.len() as u32 - common, false)
}

/// The paths a session may edit: folders (a path and everything under it) or single files.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scope(Vec<String>);

impl Scope {
    /// Paths as written by a person or a tool: a leading `./` and a trailing `/`, `/**` or `/*`
    /// are dropped. Anything that names the whole repository, leaves it (`..`, absolute) or is
    /// empty is not a scope and is left out.
    pub fn new<I, S>(paths: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut out: Vec<String> = Vec::new();
        for raw in paths {
            let mut p = raw
                .as_ref()
                .trim()
                .trim_matches(|c| c == '`' || c == '"' || c == '\'');
            p = p.trim_start_matches("./");
            loop {
                let before = p;
                p = p
                    .trim_end_matches("/**")
                    .trim_end_matches("/*")
                    .trim_end_matches('/');
                if p == before {
                    break;
                }
            }
            let escapes = p.starts_with('/') || p.split('/').any(|c| c == "..");
            if p.is_empty() || p == "." || p == "*" || p == "**" || escapes {
                continue;
            }
            if out.len() < MAX_SCOPE_PATHS && !out.iter().any(|x| x == p) {
                out.push(p.to_string());
            }
        }
        Scope(out)
    }

    /// The declared scope of a spawn: its `owns` argument when given, else the `Scope:` or `Owns:`
    /// lines in the texts it was given (the prompt, the task title and description). A declaration
    /// naming only unusable paths is an error, never a silently unguarded session.
    pub fn declared(args: &Value, texts: &[&str]) -> Result<Self> {
        let mut paths = crate::harness_session::checkout::parse_owns(args)?;
        if paths.is_empty() {
            paths = texts
                .iter()
                .flat_map(|t| t.lines())
                .flat_map(scope_line)
                .collect();
        }
        let scope = Scope::new(&paths);
        if scope.is_empty() && !paths.is_empty() {
            bail!(
                "the declared scope ({}) names no usable path: give folders or files inside the repository in `owns`, or leave the scope out",
                paths.join(", ")
            );
        }
        Ok(scope)
    }

    pub fn from_json(text: &str) -> Self {
        Scope::new(serde_json::from_str::<Vec<String>>(text).unwrap_or_default())
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(&self.0).unwrap_or_else(|_| "[]".into())
    }

    pub fn paths(&self) -> &[String] {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn contains(&self, path: &str) -> bool {
        self.0.iter().any(|s| {
            path == s
                || path
                    .strip_prefix(s.as_str())
                    .is_some_and(|r| r.starts_with('/'))
        })
    }

    /// The changed files outside the scope that nobody approved. With no scope declared there is
    /// nothing to be outside of.
    pub fn out_of_scope(&self, stats: &DiffStats, approved: &[String]) -> Vec<String> {
        if self.is_empty() {
            return Vec::new();
        }
        stats
            .files
            .iter()
            .map(|f| f.path.as_str())
            .filter(|p| !self.contains(p) && !approved.iter().any(|a| a == p))
            .map(str::to_string)
            .collect()
    }
}

/// The paths a `Scope:` or `Owns:` line names. Bullets, bold markers and quote marks before the
/// label are ignored. In a list item of several words only path-shaped words count, so prose does
/// not become a scope; a lone word (`Scope: src`) is taken as a path.
fn scope_line(line: &str) -> Vec<String> {
    let line = line.trim().trim_start_matches(['-', '*', '>', ' ', '#']);
    let lower = line.to_ascii_lowercase();
    let Some(label) = ["scope:", "owns:", "target scope:", "target directories:"]
        .into_iter()
        .find(|l| lower.starts_with(l))
    else {
        return Vec::new();
    };
    let value = line[label.len()..].trim_start_matches("** ");
    let mut out = Vec::new();
    for item in value.split([',', ';']) {
        let words: Vec<&str> = item
            .split_whitespace()
            .map(clean_word)
            .filter(|w| !w.is_empty())
            .collect();
        let lone = words.len() == 1;
        out.extend(
            words
                .into_iter()
                .filter(|w| lone || path_shaped(w))
                .map(str::to_string),
        );
    }
    out
}

/// A word without the quoting and sentence punctuation around it.
fn clean_word(word: &str) -> &str {
    let word = word.trim_matches(['`', '"', '\'', '(', ')', ':']);
    match word.chars().all(|c| c == '.') {
        true => word,
        false => word
            .trim_end_matches('.')
            .trim_end_matches(['`', '"', '\'', ')']),
    }
}

/// A slash, or a file name with an extension (`e.g` and `v1.2` are neither).
fn path_shaped(word: &str) -> bool {
    if word.contains('/') {
        return true;
    }
    word.rsplit_once('.').is_some_and(|(stem, ext)| {
        stem.len() != 1
            && ext.len() <= 8
            && ext.chars().all(|c| c.is_ascii_alphanumeric())
            && ext.chars().any(|c| c.is_ascii_alphabetic())
    })
}

/// The files `previous` approved plus `more`, in order and without repeats.
pub fn merge_paths(previous: &[String], more: &[String]) -> Vec<String> {
    let mut out = previous.to_vec();
    for p in more {
        if !out.contains(p) {
            out.push(p.clone());
        }
    }
    out
}

pub fn parse_list(text: &str) -> Vec<String> {
    serde_json::from_str(text).unwrap_or_default()
}

pub fn parse_stats(text: Option<&str>) -> Option<DiffStats> {
    serde_json::from_str(text?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stats(paths: &[&str]) -> DiffStats {
        DiffStats {
            files: paths
                .iter()
                .map(|p| FileDiff {
                    path: p.to_string(),
                    kind: ChangeKind::Modified,
                    added: 2,
                    removed: 1,
                    approx: false,
                })
                .collect(),
        }
    }

    #[test]
    fn line_delta_counts_added_and_removed_lines_exactly() {
        assert_eq!(line_delta("a\nb\nc\n", "a\nb\nc\n"), (0, 0, false));
        assert_eq!(line_delta("", "x\ny\n"), (2, 0, false));
        assert_eq!(line_delta("x\ny\n", ""), (0, 2, false));
        assert_eq!(line_delta("a\nb\nc\n", "a\nB\nc\nd\n"), (2, 1, false));
        // Moved lines are removals plus additions, as in a unified diff.
        assert_eq!(line_delta("a\nb\nc\nd\n", "d\nb\nc\na\n"), (2, 2, false));
    }

    #[test]
    fn a_huge_middle_falls_back_to_an_estimate() {
        let old: String = (0..3000).map(|i| format!("old {i}\n")).collect();
        let new: String = (0..3000).map(|i| format!("new {i}\n")).collect();
        assert_eq!(line_delta(&old, &new), (3000, 3000, true));
    }

    #[test]
    fn scope_matches_folders_by_component_and_files_exactly() {
        let s = Scope::new(["src/log/", "./docs/guide.md", "crates/x/**"]);
        assert_eq!(s.paths(), ["src/log", "docs/guide.md", "crates/x"]);
        assert!(s.contains("src/log/a.rs"));
        assert!(s.contains("src/log/deep/b.rs"));
        assert!(s.contains("docs/guide.md"));
        assert!(s.contains("crates/x/lib.rs"));
        assert!(
            !s.contains("src/logger/a.rs"),
            "a sibling with the same prefix"
        );
        assert!(!s.contains("src/other.rs"));
        assert!(!s.contains("docs/guide.md.bak"));
    }

    #[test]
    fn a_scope_that_names_everything_or_escapes_is_no_scope() {
        assert!(Scope::new([".", "*", "/etc", "../x", "", "  "]).is_empty());
    }

    #[test]
    fn declared_reads_owns_and_scope_lines() {
        let args = json!({ "owns": ["crates/a"] });
        let text =
            "Fix it.\n- **Scope:** `src/log`, docs/guide.md\nowns: crates/b/\nNot scope: elsewhere";
        let s = Scope::declared(&args, &[text, text]).unwrap();
        assert_eq!(s.paths(), ["crates/a"], "task text never widens `owns`");
        let s = Scope::declared(&json!({}), &[text, text]).unwrap();
        assert_eq!(s.paths(), ["src/log", "docs/guide.md", "crates/b"]);
        assert!(
            Scope::declared(&json!({}), &["just a goal"])
                .unwrap()
                .is_empty()
        );
        assert!(Scope::declared(&json!({ "owns": ["../x"] }), &[]).is_err());
    }

    #[test]
    fn prose_is_not_a_scope_and_punctuation_is_dropped() {
        let read = |t: &str| Scope::declared(&json!({}), &[t]).unwrap().paths().to_vec();
        assert!(read("Scope: only the logger module, e.g. errors.").is_empty());
        assert_eq!(read("Scope: the files in src/log."), ["src/log"]);
        assert_eq!(read("Scope: src, Cargo.toml."), ["src", "Cargo.toml"]);
        assert_eq!(read("Scope: src/a, /etc"), ["src/a"]);
    }

    #[test]
    fn a_declaration_with_no_usable_path_is_refused() {
        for line in ["Scope: /x", "Owns: *", "Scope: ../up, **"] {
            assert!(Scope::declared(&json!({}), &[line]).is_err(), "{line}");
        }
        assert!(Scope::declared(&json!({ "owns": ["*"] }), &[]).is_err());
    }

    #[test]
    fn out_of_scope_skips_approved_files_and_an_empty_scope() {
        let s = Scope::new(["src"]);
        let st = stats(&["src/a.rs", "Cargo.toml", "docs/x.md"]);
        assert_eq!(s.out_of_scope(&st, &[]), ["Cargo.toml", "docs/x.md"]);
        assert_eq!(
            s.out_of_scope(&st, &["Cargo.toml".to_string()]),
            ["docs/x.md"]
        );
        assert!(Scope::default().out_of_scope(&st, &[]).is_empty());
    }

    #[test]
    fn the_compact_form_totals_and_lists_files() {
        let st = stats(&["a", "b"]);
        let v = st.compact(&["b".to_string()]);
        assert_eq!(v["files"], 2);
        assert_eq!(
            (v["added"].as_u64(), v["removed"].as_u64()),
            (Some(4), Some(2))
        );
        assert_eq!(v["approved_out_of_scope"], json!(["b"]));
        assert_eq!(v["changed"][0]["path"], "a");
        assert_eq!(st.line(), "2 files, +4 / -2");
    }
}
