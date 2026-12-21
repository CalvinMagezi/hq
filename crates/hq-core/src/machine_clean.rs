//! `host.clean`: what a computer can give back, and what was given back.
//!
//! One shape for the host that finds it (`hq-host`'s `clean`) and the hub that shows it
//! (`host_clean`). A look measures and deletes nothing. A clean removes only what a look listed and
//! the host still finds eligible, by id. Every candidate is something the machine makes again by
//! itself (a build folder, a cache, a finished helper's checkout whose branch keeps every commit),
//! and says what making it again costs: compute, or a download. Downloads matter here, where data
//! is paid for by the megabyte, so a plan takes the cheapest rebuild first.
//!
//! Ids name a thing, never a path: `target:<repo>/<session>`, `worktree:<repo>/<session>` or
//! `cache:<name>`. The host resolves an id itself, so nothing a caller sends becomes a path.

use serde::{Deserialize, Serialize};

/// The shape's version, so an older reader can tell a newer one.
pub const SCHEMA: u32 = 1;
/// Most ids one clean carries.
pub const MAX_IDS: usize = 32;
/// Most candidates and kept lines one look carries.
pub const MAX_CANDIDATES: usize = 64;
/// Longest id, in characters.
pub const MAX_ID_CHARS: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rebuild {
    /// The machine makes it again by working (a compile). Costs time, no data.
    Compute,
    /// The machine fetches it again over the network. Costs data and needs a connection.
    Download,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// The `target` folder of a worktree nobody is using.
    Target,
    /// A whole finished worktree. Its branch and every commit stay in the repository.
    Worktree,
    /// A tool's cache folder under the owner's home.
    Cache,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Candidate {
    pub id: String,
    pub kind: Kind,
    /// One plain phrase for the owner, built by the host from the id, never from file contents.
    pub label: String,
    pub bytes: u64,
    /// False when the measuring stopped early: `bytes` is then at least this much.
    pub exact: bool,
    pub rebuild: Rebuild,
}

/// Something the host looked at and kept, with the reason, so the owner can see why a big folder
/// is not on the list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Kept {
    pub id: String,
    pub why: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CleanLook {
    pub schema: u32,
    pub taken_at: i64,
    pub candidates: Vec<Candidate>,
    #[serde(default)]
    pub kept: Vec<Kept>,
    /// Free bytes on the disk that holds the owner's home, when the host could read it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub free_bytes: Option<u64>,
}

impl CleanLook {
    pub fn reclaimable_bytes(&self) -> u64 {
        self.candidates
            .iter()
            .fold(0u64, |a, c| a.saturating_add(c.bytes))
    }

    /// How far under `min_free_gib` of free space the machine was at the look, in bytes. 0 when it
    /// is above it or the host could not read its free space.
    pub fn short_by(&self, min_free_gib: f64) -> u64 {
        let target = (min_free_gib * 1024.0 * 1024.0 * 1024.0) as u64;
        self.free_bytes.map_or(0, |f| target.saturating_sub(f))
    }

    /// The ids to clean, cheapest rebuild first and biggest first within a cost, until `need`
    /// bytes would be given back. Downloads are taken only when compute alone falls short, so a
    /// plan never spends data it does not need to. Empty when `need` is 0.
    pub fn suggest(&self, need: u64) -> Vec<String> {
        if need == 0 {
            return Vec::new();
        }
        let mut order: Vec<&Candidate> = self.candidates.iter().collect();
        order.sort_by(|a, b| {
            let cost = |c: &Candidate| matches!(c.rebuild, Rebuild::Download) as u8;
            cost(a)
                .cmp(&cost(b))
                .then(b.bytes.cmp(&a.bytes))
                .then(a.id.cmp(&b.id))
        });
        let mut got = 0u64;
        let mut ids = Vec::new();
        for c in order {
            if got >= need {
                break;
            }
            got = got.saturating_add(c.bytes);
            ids.push(c.id.clone());
        }
        ids
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Removed,
    /// Not eligible now (in use, changed, not on the host's list): nothing was touched.
    Skipped,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Removal {
    pub id: String,
    pub outcome: Outcome,
    pub freed_bytes: u64,
    /// Why it was skipped or failed, in plain words. Empty for a removal.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CleanReport {
    pub schema: u32,
    pub removals: Vec<Removal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub free_before: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub free_after: Option<u64>,
}

impl CleanReport {
    pub fn freed_bytes(&self) -> u64 {
        self.removals
            .iter()
            .filter(|r| r.outcome == Outcome::Removed)
            .fold(0u64, |a, r| a.saturating_add(r.freed_bytes))
    }
}

/// The only caches the host knows, by the name an id carries.
pub const CACHE_NAMES: &[&str] = &[
    "cargo-registry",
    "npm",
    "bun",
    "gradle",
    "xcode-derived-data",
    "homebrew",
    "pip",
];

/// One folder name the host made or the owner's repository gave it: letters, digits, `-`, `_` and
/// `.`, not starting with a dot, short. Anything else is left alone and said so.
pub fn plain_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 80
        && !s.starts_with('.')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// An id the host may resolve: a known kind and a plain name or two. Checked by the hub before a
/// card is made and again by the host.
pub fn valid_id(id: &str) -> bool {
    if id.is_empty() || id.chars().count() > MAX_ID_CHARS {
        return false;
    }
    let Some((kind, rest)) = id.split_once(':') else {
        return false;
    };
    match kind {
        "target" | "worktree" => rest
            .split_once('/')
            .is_some_and(|(repo, session)| plain_name(repo) && plain_name(session)),
        "cache" => CACHE_NAMES.contains(&rest),
        _ => false,
    }
}

/// What getting the thing back costs, from its id alone (so a card can say it before the host has
/// looked): a checkout and a build folder are made again by working, Xcode's build output too, and
/// every other cache is downloaded again.
pub fn rebuild_of(id: &str) -> Rebuild {
    match id.split_once(':') {
        Some(("target" | "worktree", _)) | Some(("cache", "xcode-derived-data")) => {
            Rebuild::Compute
        }
        _ => Rebuild::Download,
    }
}

/// The plain phrase for an id, for a card and a reply. Built from the id alone.
pub fn describe_id(id: &str) -> String {
    match id.split_once(':') {
        Some(("target", rest)) => format!("the build output of finished helper checkout {rest}"),
        Some(("worktree", rest)) => {
            format!("the finished helper checkout {rest} (its branch and commits stay)")
        }
        Some(("cache", "cargo-registry")) => "the Rust crate download cache".into(),
        Some(("cache", "npm")) => "the npm download cache".into(),
        Some(("cache", "bun")) => "the Bun download cache".into(),
        Some(("cache", "gradle")) => "the Gradle download cache".into(),
        Some(("cache", "xcode-derived-data")) => "Xcode's build output (DerivedData)".into(),
        Some(("cache", "homebrew")) => "Homebrew's download cache".into(),
        Some(("cache", "pip")) => "the pip download cache".into(),
        _ => "something HQ does not recognise".into(),
    }
}

/// `1.4 GB`, `820 MB`, `3 KB`: sizes for words, one decimal above a gigabyte.
pub fn size_words(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    if b >= KB * KB * KB {
        format!("{:.1} GB", b / (KB * KB * KB))
    } else if b >= KB * KB {
        format!("{:.0} MB", b / (KB * KB))
    } else {
        format!("{:.0} KB", (b / KB).max(if bytes > 0 { 1.0 } else { 0.0 }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1024 * 1024;
    const GB: u64 = 1024 * MB;

    fn cand(id: &str, bytes: u64, rebuild: Rebuild) -> Candidate {
        Candidate {
            id: id.into(),
            kind: Kind::Cache,
            label: id.into(),
            bytes,
            exact: true,
            rebuild,
        }
    }

    fn look(candidates: Vec<Candidate>) -> CleanLook {
        CleanLook {
            schema: SCHEMA,
            taken_at: 1,
            candidates,
            kept: vec![],
            free_bytes: None,
        }
    }

    #[test]
    fn a_plan_takes_compute_before_downloads_and_the_biggest_first() {
        let l = look(vec![
            cand("cache:npm", 5 * GB, Rebuild::Download),
            cand("target:app/a", 2 * GB, Rebuild::Compute),
            cand("target:app/b", 6 * GB, Rebuild::Compute),
        ]);
        assert_eq!(l.suggest(7 * GB), ["target:app/b", "target:app/a"]);
        assert_eq!(
            l.suggest(9 * GB),
            ["target:app/b", "target:app/a", "cache:npm"],
            "a download is spent only when compute falls short"
        );
        assert!(l.suggest(0).is_empty());
        assert_eq!(l.reclaimable_bytes(), 13 * GB);
    }

    #[test]
    fn a_look_says_how_far_under_the_target_the_machine_was() {
        let mut l = look(vec![]);
        l.free_bytes = Some(9 * GB);
        assert_eq!(l.short_by(15.0), 6 * GB);
        l.free_bytes = Some(20 * GB);
        assert_eq!(l.short_by(15.0), 0);
        l.free_bytes = None;
        assert_eq!(
            l.short_by(15.0),
            0,
            "an unreadable disk is never a guessed shortfall"
        );
    }

    #[test]
    fn a_plan_that_cannot_reach_the_need_lists_everything_it_has() {
        let l = look(vec![cand("cache:pip", GB, Rebuild::Download)]);
        assert_eq!(l.suggest(50 * GB), ["cache:pip"]);
    }

    #[test]
    fn ids_name_a_thing_never_a_path() {
        for ok in [
            "target:my-app/hs-1",
            "worktree:repo.name/session_2",
            "cache:npm",
            "cache:xcode-derived-data",
        ] {
            assert!(valid_id(ok), "{ok}");
        }
        for bad in [
            "",
            "target:",
            "target:app",
            "target:../etc",
            "target:app/..",
            "target:app/.hidden",
            "target:a/b/c",
            "worktree:/abs/path",
            "cache:../../etc",
            "cache:unknown",
            "path:/etc",
            "target:app/with space",
            "target:app/semi;colon",
        ] {
            assert!(!valid_id(bad), "{bad}");
        }
        assert!(!valid_id(&format!("target:a/{}", "x".repeat(300))));
    }

    #[test]
    fn every_id_has_plain_words_and_an_unknown_one_says_so() {
        assert!(describe_id("target:app/a").contains("app/a"));
        for n in CACHE_NAMES {
            assert!(!describe_id(&format!("cache:{n}")).contains("not recognise"));
        }
        assert!(describe_id("zzz").contains("does not recognise"));
    }

    #[test]
    fn what_getting_it_back_costs_follows_the_id() {
        assert_eq!(rebuild_of("target:a/b"), Rebuild::Compute);
        assert_eq!(rebuild_of("worktree:a/b"), Rebuild::Compute);
        assert_eq!(rebuild_of("cache:xcode-derived-data"), Rebuild::Compute);
        for n in ["npm", "cargo-registry", "bun", "gradle", "homebrew", "pip"] {
            assert_eq!(rebuild_of(&format!("cache:{n}")), Rebuild::Download, "{n}");
        }
    }

    #[test]
    fn sizes_read_as_words() {
        assert_eq!(size_words(0), "0 KB");
        assert_eq!(size_words(10), "1 KB");
        assert_eq!(size_words(820 * MB), "820 MB");
        assert_eq!(size_words(GB + GB / 2), "1.5 GB");
    }

    #[test]
    fn the_report_counts_only_what_was_removed() {
        let r = CleanReport {
            schema: SCHEMA,
            removals: vec![
                Removal {
                    id: "a".into(),
                    outcome: Outcome::Removed,
                    freed_bytes: 5,
                    why: String::new(),
                },
                Removal {
                    id: "b".into(),
                    outcome: Outcome::Skipped,
                    freed_bytes: 9,
                    why: "in use".into(),
                },
            ],
            free_before: None,
            free_after: None,
        };
        assert_eq!(r.freed_bytes(), 5);
    }

    #[test]
    fn the_shape_round_trips_and_ignores_a_future_field() {
        let l = look(vec![cand("cache:npm", MB, Rebuild::Download)]);
        let mut v = serde_json::to_value(&l).unwrap();
        v["later"] = serde_json::json!(true);
        assert_eq!(serde_json::from_value::<CleanLook>(v).unwrap(), l);
    }
}
