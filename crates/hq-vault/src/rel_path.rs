//! One reading of a vault-relative path, shared by every rule that keys on a vault folder.
//!
//! A folder rule that compares raw strings can be walked around by spelling the same path
//! another way: `./_system/SOUL.md`, `skills//x/SKILL.md`, `.//./_commands/x.md`, or
//! `_System/SOUL.md` on a case-insensitive volume all open the protected file. Parsing the
//! path into components first, and folding the top folder's name, closes those spellings in
//! one place. The vault note tools, the reorganization tools and the connector gateway all
//! classify paths through [`RelPath`].

use anyhow::{Result, bail};
use std::path::{Component, Path};

/// Folders that hold HQ's identity, threads and databases. Note tools never write here.
///
/// This is the one list. `hq_convert::vault_guard` sits below this crate and keeps a copy of it
/// (plus `_trash`) that a test in `hq-suite-adapter` holds equal; everything else imports it.
pub const PRIVATE_FOLDERS: &[&str] = &["_system", "_threads", "_data"];

/// Folders whose files HQ loads as instructions or acts on as messages: skills (matched by
/// hint and loaded into sessions), slash commands, agent definitions and agent mailboxes.
/// Each has a managed path with its own approval and checks (`skill_manage`,
/// `slash_command_manage`, the mailbox tools), so generic note tools do not write here.
pub const INSTRUCTION_FOLDERS: &[&str] =
    &["skills", "_skills", "_commands", "agents", "_mailboxes"];

/// Folders an outside agent with its own key may read but not write: the owner's people,
/// money and family. The agent profile's note writes into them are refused, so such an agent
/// leaves what it found elsewhere and tells the owner. Lowercase; each is matched at the top of
/// the vault or directly under `Notebooks/`, whatever the case. Meant to be configurable: see
/// `docs/techdebt/agent-owner-only-folders-fixed.md`.
pub const OWNER_ONLY_FOLDERS: &[&str] = &["people", "finances", "family"];

/// The entry of [`OWNER_ONLY_FOLDERS`] that `raw` is, or sits inside, at the top of the vault or
/// directly under `Notebooks/`. `Err` when `raw` is not a vault path at all, which callers treat
/// as inside.
pub fn owner_only_folder(raw: &str) -> Result<Option<&'static str>> {
    let path = RelPath::parse(raw)?;
    let mut parts = path.parts.iter().map(|p| fold(p));
    let first = parts.next();
    let candidate = match first.as_deref() {
        Some("notebooks") => parts.next(),
        other => other.map(str::to_string),
    };
    Ok(candidate.and_then(|c| OWNER_ONLY_FOLDERS.iter().copied().find(|f| *f == c)))
}

/// Where a note goes when it is deleted; kept for 30 days.
pub const TRASH_FOLDER: &str = "_trash";

/// Every folder a connector's vault write waits for approval in: the instruction folders, the
/// private ones and the trash. A vault tool refuses writes into most of them itself; this is the
/// second layer.
pub fn system_folders() -> Vec<&'static str> {
    PRIVATE_FOLDERS
        .iter()
        .chain(INSTRUCTION_FOLDERS)
        .copied()
        .chain([TRASH_FOLDER])
        .collect()
}

/// The folder that holds keys, the database and other machine state. Note tools do not read it.
pub const DATA_FOLDER: &str = "_data";

/// A vault-relative path as its components: no `.`, no empty segments, no `..`, no root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelPath {
    parts: Vec<String>,
}

impl RelPath {
    /// Parse `raw` as a path inside the vault. The empty string and `.` are the vault root.
    ///
    /// Refused: a parent step (`..`), an absolute path or drive prefix, a NUL byte, and a
    /// backslash. A backslash is a separator on Windows and an ordinary character elsewhere,
    /// so the same text would name two different files depending on the machine.
    pub fn parse(raw: &str) -> Result<Self> {
        if raw.contains('\0') {
            bail!("invalid vault path: contains a NUL byte");
        }
        if raw.contains('\\') {
            bail!("invalid vault path '{raw}': use / to separate folders");
        }
        let mut parts = Vec::new();
        for c in Path::new(raw).components() {
            match c {
                Component::CurDir => {}
                Component::Normal(p) => parts.push(p.to_string_lossy().into_owned()),
                Component::ParentDir => {
                    bail!("invalid vault path '{raw}': must stay inside the vault, no '..'")
                }
                Component::RootDir | Component::Prefix(_) => {
                    bail!("invalid vault path '{raw}': must be relative to the vault")
                }
            }
        }
        Ok(Self { parts })
    }

    /// Whether this is the vault root itself.
    pub fn is_root(&self) -> bool {
        self.parts.is_empty()
    }

    /// The path in its one spelling, `a/b/c.md` (empty for the root).
    pub fn normalized(&self) -> String {
        self.parts.join("/")
    }

    /// The top-level folder (or file) name folded the way a case-insensitive volume compares
    /// it, so `_System`, `SKILLS` and `Agents` match their lowercase rule.
    pub fn top(&self) -> Option<String> {
        self.parts.first().map(|p| fold(p))
    }

    /// The entry of `folders` this path is, or sits inside, if any.
    pub fn top_in<'a>(&self, folders: &[&'a str]) -> Option<&'a str> {
        let top = self.top()?;
        folders.iter().copied().find(|f| *f == top)
    }
}

/// Fold a name for comparison with a lowercase folder rule. Beyond Unicode lowercasing (which
/// maps the Kelvin sign to `k`), the long s folds to `s` as case-insensitive volumes fold it,
/// and trailing dots and spaces go because Windows drops them when it opens a path.
fn fold(name: &str) -> String {
    name.to_lowercase()
        .replace('\u{17f}', "s")
        .trim_end_matches(['.', ' '])
        .to_string()
}

/// The protected folder `raw` is in, or `Err` when it cannot be read as a vault path at all.
/// Callers that gate on the answer treat `Err` as protected.
pub fn protected_folder<'a>(raw: &str, folders: &[&'a str]) -> Result<Option<&'a str>> {
    Ok(RelPath::parse(raw)?.top_in(folders))
}

/// Whether a path climbs: one of its parts is `..`. Two dots inside a name (`Hm..then.md`) are just
/// a name.
pub fn climbs(path: &str) -> bool {
    path.split(['/', '\\']).any(|part| part.trim() == "..")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owner_only_folders_match_at_the_top_or_under_notebooks_in_any_case() {
        for inside in [
            "People/ann.md",
            "people",
            "./Finances/2026/ledger.md",
            "Notebooks/Family/trip.md",
            "notebooks/PEOPLE/x.md",
            "Notebooks/People",
        ] {
            assert!(
                owner_only_folder(inside).unwrap().is_some(),
                "{inside} should be owner-only"
            );
        }
        for outside in [
            "Notebooks/Projects/People-and-culture.md",
            "Notebooks/Projects/Family/x.md",
            "Inbox/people.md",
            "Notebooks/Meetings/a.md",
            "peoples/x.md",
            "",
        ] {
            assert_eq!(
                owner_only_folder(outside).unwrap(),
                None,
                "{outside} should not be owner-only"
            );
        }
        assert!(owner_only_folder("../People/x.md").is_err());
    }

    #[test]
    fn the_system_folders_are_the_private_ones_the_instruction_ones_and_the_trash() {
        let mut got = system_folders();
        got.sort_unstable();
        let mut want = vec![
            "skills",
            "_skills",
            "_commands",
            "agents",
            "_system",
            "_threads",
            "_data",
            "_trash",
            "_mailboxes",
        ];
        want.sort_unstable();
        assert_eq!(got, want);
    }

    #[test]
    fn spellings_of_one_path_parse_alike() {
        for raw in [
            "_system/SOUL.md",
            "./_system/SOUL.md",
            ".//./_system/SOUL.md",
            "_system//SOUL.md",
            "_system/./SOUL.md",
            "_system/SOUL.md/",
        ] {
            assert_eq!(RelPath::parse(raw).unwrap().normalized(), "_system/SOUL.md");
        }
    }

    #[test]
    fn traversal_roots_and_backslashes_are_refused() {
        for raw in [
            "../x.md",
            "a/../../x.md",
            "a/../b.md",
            "/etc/passwd",
            "skills\\x\\SKILL.md",
            "a\0b",
        ] {
            assert!(RelPath::parse(raw).is_err(), "{raw}");
        }
        // Two dots inside a name are not a parent step.
        assert!(RelPath::parse("Notebooks/a..b.md").is_ok());
    }

    #[test]
    fn the_root_has_no_top_folder() {
        for raw in ["", ".", "./"] {
            let p = RelPath::parse(raw).unwrap();
            assert!(p.is_root() && p.top().is_none(), "{raw:?}");
        }
    }

    #[test]
    fn top_folders_match_however_they_are_cased() {
        let cases = [
            ("_System/SOUL.md", Some("_system")),
            ("./SKILLS/x/SKILL.md", Some("skills")),
            ("Agents/coder.md", Some("agents")),
            ("s\u{212a}ills/x/SKILL.md", Some("skills")),
            ("_\u{17f}ystem/SOUL.md", Some("_system")),
            ("skills./x/SKILL.md", Some("skills")),
            ("_mailboxes", Some("_mailboxes")),
            ("Notebooks/skills/x.md", None),
            ("skills.md", None),
            ("Inbox/agents.md", None),
        ];
        let all: Vec<&str> = PRIVATE_FOLDERS
            .iter()
            .chain(INSTRUCTION_FOLDERS)
            .copied()
            .collect();
        for (raw, want) in cases {
            assert_eq!(protected_folder(raw, &all).unwrap(), want, "{raw}");
        }
    }

    #[test]
    fn two_dots_in_a_name_are_a_name_and_a_part_of_two_dots_climbs() {
        for name in [
            "Hm..then.md",
            "Notes/wait...what.md",
            "a../b.md",
            "..hidden/x.md",
        ] {
            assert!(!climbs(name), "{name}");
            assert!(RelPath::parse(name).is_ok(), "{name}");
        }
        for path in [
            "../x.md",
            "a/../x.md",
            "a/..",
            "..",
            "a\\..\\x.md",
            "a/ .. /x.md",
        ] {
            assert!(climbs(path), "{path}");
        }
    }
}
