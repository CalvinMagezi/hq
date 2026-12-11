//! Advisory area claims per space or repository (`<key>.claims.json`). An agent declares the
//! paths or globs it is about to change; nothing is locked or refused, and overlapping claims
//! notify both sides through [`crate::space_events`].

use crate::{presence, space_events};
use glob::{MatchOptions, Pattern};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// How long a claim stays live unless renewed, in seconds (30 minutes).
pub const CLAIM_TTL_SECS: i64 = 30 * 60;
/// Maximum number of paths or globs stored in one claim.
pub const MAX_CLAIM_PATHS: usize = 20;
/// Longest path or glob kept in a claim, in characters: a path is agent-written text other agents read.
pub const MAX_CLAIM_PATH_CHARS: usize = 200;
/// Maximum number of overlapping paths carried in one overlap event.
pub const MAX_OVERLAP_PATHS: usize = 10;

/// One pane's advisory claim over paths or globs in a space or repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Claim {
    pub pane: String,
    pub agent: String,
    pub paths: Vec<String>,
    pub label: String,
    pub at: i64,
    pub expires: i64,
}

/// Another live claim that overlaps with a new claim, together with the matching paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimOverlap {
    pub claim: Claim,
    pub paths: Vec<String>,
}

/// Outcome of recording a claim: the normalised claim and any other live claims it overlaps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimResult {
    pub claim: Claim,
    pub overlaps: Vec<ClaimOverlap>,
}

pub fn claims_file(dir: &Path, key: &str) -> PathBuf {
    dir.join(format!("{key}.claims.json"))
}

/// Whether `path` contains glob metacharacters (`*`, `?`, `[`).
pub fn is_glob(path: &str) -> bool {
    path.contains('*') || path.contains('?') || path.contains('[')
}

fn clean_slashes(path: &str) -> String {
    let mut s = path.replace('\\', "/");
    while let Some(rest) = s.strip_prefix("./") {
        s = rest.to_string();
    }
    if s.len() > 1 {
        s = s.trim_end_matches('/').to_string();
    }
    s
}

/// Normalises one claim path: globs are kept as written (with slashes normalised), and plain paths
/// are normalised repository-relative like touches.
pub fn normalize_claim_path(path: &str, cwd: Option<&Path>) -> String {
    let clean: String = path
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_CLAIM_PATH_CHARS)
        .collect();
    let trimmed = clean.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if is_glob(trimmed) {
        return clean_slashes(trimmed);
    }
    clean_slashes(&presence::normalize_touch_path(trimmed, cwd))
}

/// Normalises, deduplicates and caps a list of claim paths at [`MAX_CLAIM_PATHS`].
pub fn sanitize_paths(paths: &[String], cwd: Option<&Path>) -> Vec<String> {
    let mut out = Vec::new();
    for raw in paths {
        let norm = normalize_claim_path(raw, cwd);
        if norm.is_empty() || out.contains(&norm) {
            continue;
        }
        out.push(norm);
        if out.len() >= MAX_CLAIM_PATHS {
            break;
        }
    }
    out
}

fn is_dir_prefix(dir: &str, path: &str) -> bool {
    if dir == "/" {
        return path.starts_with('/');
    }
    path.strip_prefix(dir)
        .is_some_and(|rest| rest.starts_with('/'))
}

fn glob_matches(pattern: &str, path: &str) -> bool {
    let options = MatchOptions {
        case_sensitive: true,
        require_literal_separator: true,
        require_literal_leading_dot: false,
    };
    Pattern::new(pattern).is_ok_and(|p| p.matches_with(path, options))
}

/// True when two normalised paths or globs overlap: equal, one a directory prefix of the other on a
/// component boundary, or a glob in one matching a plain path in the other.
pub fn paths_overlap(a: &str, b: &str) -> bool {
    let a = clean_slashes(a);
    let b = clean_slashes(b);
    if a.is_empty() || b.is_empty() {
        return false;
    }
    if a == b {
        return true;
    }
    match (is_glob(&a), is_glob(&b)) {
        // ponytail: two distinct globs only overlap when equal; full glob intersection would need
        // regex/automata intersection if overlapping globs ever become common.
        (true, true) => false,
        (true, false) => glob_matches(&a, &b),
        (false, true) => glob_matches(&b, &a),
        (false, false) => is_dir_prefix(&a, &b) || is_dir_prefix(&b, &a),
    }
}

/// True when any path in `a` overlaps any path in `b`.
pub fn overlap(a: &[String], b: &[String]) -> bool {
    a.iter().any(|pa| b.iter().any(|pb| paths_overlap(pa, pb)))
}

/// Paths from `a` that overlap any path in `b`, deduplicated and capped at [`MAX_OVERLAP_PATHS`].
pub fn overlapping_paths(a: &[String], b: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for pa in a {
        if b.iter().any(|pb| paths_overlap(pa, pb)) && !out.contains(pa) {
            out.push(pa.clone());
            if out.len() >= MAX_OVERLAP_PATHS {
                break;
            }
        }
    }
    out
}

/// Reads all live (unexpired) claims for `key` at `now`.
pub fn read_live(dir: &Path, key: &str, now: i64) -> Vec<Claim> {
    let Ok(bytes) = std::fs::read(claims_file(dir, key)) else {
        return Vec::new();
    };
    let Ok(claims) = serde_json::from_slice::<Vec<Claim>>(&bytes) else {
        return Vec::new();
    };
    claims.into_iter().filter(|c| c.expires > now).collect()
}

fn write_claims(dir: &Path, key: &str, claims: &[Claim]) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let target = claims_file(dir, key);
    let tmp = dir.join(format!(".{key}.claims.tmp"));
    std::fs::write(
        &tmp,
        serde_json::to_vec(claims).map_err(std::io::Error::other)?,
    )?;
    std::fs::rename(&tmp, target)
}

/// Saves a pane's claim (replacing any earlier claim from that pane and dropping expired claims)
/// and appends a `Claimed` event plus one `Overlap` event per overlapping live claim.
pub fn record_claim(
    dir: &Path,
    key: &str,
    claim: Claim,
    cwd: Option<&Path>,
    now: i64,
) -> std::io::Result<ClaimResult> {
    let normalized = Claim {
        pane: claim.pane,
        agent: claim.agent,
        paths: sanitize_paths(&claim.paths, cwd),
        label: presence::plain(&claim.label),
        at: claim.at,
        expires: if claim.expires > claim.at {
            claim.expires
        } else {
            claim.at + CLAIM_TTL_SECS
        },
    };
    let mut live: Vec<Claim> = read_live(dir, key, now)
        .into_iter()
        .filter(|c| c.pane != normalized.pane)
        .collect();
    let overlaps = find_overlaps(&normalized, &live);
    live.push(normalized.clone());
    write_claims(dir, key, &live)?;
    append_claim_events(dir, key, now, &normalized, &overlaps)?;
    Ok(ClaimResult {
        claim: normalized,
        overlaps,
    })
}

fn find_overlaps(claim: &Claim, others: &[Claim]) -> Vec<ClaimOverlap> {
    others
        .iter()
        .filter_map(|other| {
            let shared = overlapping_paths(&claim.paths, &other.paths);
            if shared.is_empty() {
                None
            } else {
                Some(ClaimOverlap {
                    claim: other.clone(),
                    paths: shared,
                })
            }
        })
        .collect()
}

fn append_claim_events(
    dir: &Path,
    key: &str,
    now: i64,
    claim: &Claim,
    overlaps: &[ClaimOverlap],
) -> std::io::Result<()> {
    let mut events = Vec::with_capacity(1 + overlaps.len());
    events.push(space_events::Event::Claimed {
        pane: claim.pane.clone(),
        agent: claim.agent.clone(),
        paths: claim.paths.clone(),
        label: claim.label.clone(),
    });
    for ov in overlaps {
        events.push(space_events::Event::Overlap {
            pane: claim.pane.clone(),
            agent: claim.agent.clone(),
            other_pane: ov.claim.pane.clone(),
            other_agent: ov.claim.agent.clone(),
            paths: ov.paths.clone(),
        });
    }
    space_events::append(dir, key, now, &events)?;
    Ok(())
}

/// Removes `pane`'s claim (and drops expired claims). Returns `true` if a live claim was removed.
pub fn remove_claim(dir: &Path, key: &str, pane: &str, now: i64) -> std::io::Result<bool> {
    let file = claims_file(dir, key);
    if !file.exists() {
        return Ok(false);
    }
    let live = read_live(dir, key, now);
    let before = live.len();
    let kept: Vec<Claim> = live.into_iter().filter(|c| c.pane != pane).collect();
    let removed = kept.len() < before;
    if kept.is_empty() {
        let _ = std::fs::remove_file(&file);
    } else {
        write_claims(dir, key, &kept)?;
    }
    Ok(removed)
}

/// The most recent other pane's live claim that covers `path`, together with the matching claimed
/// path from that claim.
pub fn claimed_by_other(
    dir: &Path,
    key: &str,
    me: Option<&str>,
    path: &str,
    now: i64,
) -> Option<(Claim, String)> {
    let norm = clean_slashes(path);
    read_live(dir, key, now)
        .into_iter()
        .filter(|c| Some(c.pane.as_str()) != me)
        .filter_map(|c| {
            let matched = c.paths.iter().find(|p| paths_overlap(p, &norm))?.clone();
            Some((c, matched))
        })
        .max_by_key(|(c, _)| c.at)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claim(pane: &str, agent: &str, paths: &[&str], label: &str, at: i64) -> Claim {
        Claim {
            pane: pane.into(),
            agent: agent.into(),
            paths: paths.iter().map(|s| (*s).to_string()).collect(),
            label: label.into(),
            at,
            expires: at + CLAIM_TTL_SECS,
        }
    }

    #[test]
    fn claim_replaces_same_pane_and_drops_expired() {
        let dir = tempfile::tempdir().unwrap();
        let first = claim("t1", "claude", &["src/a.rs"], "first", 100);
        record_claim(dir.path(), "r-1", first, None, 100).unwrap();

        let second = claim("t1", "claude", &["src/b.rs"], "second", 200);
        record_claim(dir.path(), "r-1", second, None, 200).unwrap();

        let live = read_live(dir.path(), "r-1", 250);
        assert_eq!(live.len(), 1);
        assert_eq!(live[0].paths, vec!["src/b.rs"]);
        assert_eq!(live[0].label, "second");

        // Expired on read once now reaches expires.
        assert!(read_live(dir.path(), "r-1", 200 + CLAIM_TTL_SECS).is_empty());

        // Writing a new claim drops the expired one from disk.
        let later = 200 + CLAIM_TTL_SECS + 10;
        let other = claim("t2", "codex", &["src/c.rs"], "third", later);
        record_claim(dir.path(), "r-1", other, None, later).unwrap();
        let stored: Vec<Claim> =
            serde_json::from_slice(&std::fs::read(claims_file(dir.path(), "r-1")).unwrap())
                .unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].pane, "t2");
    }

    #[test]
    fn overlap_rules_cover_prefixes_boundaries_and_globs() {
        // Equal and directory prefix on component boundary.
        assert!(paths_overlap("src/a", "src/a"));
        assert!(paths_overlap("src/a", "src/a/b.rs"));
        assert!(paths_overlap("src/a/b.rs", "src/a"));
        assert!(!paths_overlap("src/a", "src/ab"));
        assert!(!paths_overlap("src/ab", "src/a"));

        // Glob vs plain path.
        assert!(paths_overlap("src/auth/**", "src/auth/login.rs"));
        assert!(paths_overlap("src/auth/sub/token.rs", "src/auth/**"));
        assert!(paths_overlap("src/auth/*.rs", "src/auth/login.rs"));
        assert!(!paths_overlap("src/auth/*.rs", "src/auth/sub/login.rs"));
        assert!(!paths_overlap("src/auth/**", "src/billing/pay.rs"));

        // Glob vs glob: only equal globs overlap.
        assert!(paths_overlap("src/auth/**", "src/auth/**"));
        assert!(!paths_overlap("src/auth/**", "src/auth/*.rs"));
        assert!(!paths_overlap("src/**", "src/auth/**"));

        assert!(overlap(&["src/a".into()], &["src/a/b.rs".into()]));
        assert!(!overlap(&["src/a".into()], &["src/ab".into()]));
    }

    #[test]
    fn claiming_emits_claimed_and_overlap_visible_to_both_panes() {
        let dir = tempfile::tempdir().unwrap();
        let c1 = claim("t1", "claude", &["src/auth/**"], "session refresh", 100);
        let r1 = record_claim(dir.path(), "r-1", c1, None, 100).unwrap();
        assert!(r1.overlaps.is_empty());

        let c2 = claim("t2", "codex", &["src/auth/login.rs"], "login fix", 110);
        let r2 = record_claim(dir.path(), "r-1", c2, None, 110).unwrap();
        assert_eq!(r2.overlaps.len(), 1);
        assert_eq!(r2.overlaps[0].claim.pane, "t1");
        assert_eq!(r2.overlaps[0].paths, vec!["src/auth/login.rs"]);

        // Both panes see the overlap through unseen + fold.
        let t1_unseen = space_events::unseen(dir.path(), "r-1", Some("t1"), 0);
        let t1_line = space_events::fold(&t1_unseen, 120).unwrap();
        assert!(t1_line.contains("overlap:"));
        assert!(t1_line.contains("codex t2"));
        assert!(t1_line.contains("claude t1"));
        assert!(t1_line.contains("src/auth/login.rs"));
        assert!(t1_line.chars().count() <= space_events::MAX_FOLD_CHARS);

        let t2_unseen = space_events::unseen(dir.path(), "r-1", Some("t2"), 0);
        let t2_line = space_events::fold(&t2_unseen, 120).unwrap();
        assert!(t2_line.contains("overlap:"));
        assert!(t2_line.contains("codex t2"));
        assert!(t2_line.contains("claude t1"));
        assert!(t2_line.chars().count() <= space_events::MAX_FOLD_CHARS);
    }

    #[test]
    fn label_strips_control_chars_and_caps_at_80_chars() {
        let dir = tempfile::tempdir().unwrap();
        let long = format!("fix\n\r\u{1b}[31m {}", "a".repeat(120));
        let res = record_claim(
            dir.path(),
            "r-1",
            claim("t1", "claude", &["src/lib.rs"], &long, 100),
            None,
            100,
        )
        .unwrap();
        assert!(!res.claim.label.contains('\n'));
        assert!(!res.claim.label.contains('\r'));
        assert!(!res.claim.label.contains('\u{1b}'));
        assert_eq!(res.claim.label.chars().count(), 80);
    }

    #[test]
    fn remove_except_drops_claims_file_of_gone_key_and_keeps_live() {
        let dir = tempfile::tempdir().unwrap();
        record_claim(
            dir.path(),
            "r-live",
            claim("t1", "claude", &["src/a.rs"], "keep", 100),
            None,
            100,
        )
        .unwrap();
        record_claim(
            dir.path(),
            "r-gone",
            claim("t2", "codex", &["src/b.rs"], "drop", 100),
            None,
            100,
        )
        .unwrap();

        presence::remove_except(dir.path(), &["r-live".to_string()]);
        assert!(claims_file(dir.path(), "r-live").exists());
        assert!(!claims_file(dir.path(), "r-gone").exists());
    }
}
