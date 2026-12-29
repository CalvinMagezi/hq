//! System context — SOUL.md, MEMORY.md, PREFERENCES.md, HEARTBEAT.md
//!
//! The `_system/` directory in the vault holds identity and state files
//! that define agent personality, memory, preferences, and heartbeat.

use anyhow::{Context, Result};
use hq_core::types::{Note, PinnedScanReport, SystemContext};
use std::collections::HashMap;
use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tracing::{debug, warn};

const SYSTEM_DIR: &str = "_system";

const SOUL_FILE: &str = "SOUL.md";
const MEMORY_FILE: &str = "MEMORY.md";
const PREFERENCES_FILE: &str = "PREFERENCES.md";
const HEARTBEAT_FILE: &str = "HEARTBEAT.md";
const CONFIG_FILE: &str = "CONFIG.md";
const USER_FILE: &str = "USER.md";
const PURPOSE_FILE: &str = "PURPOSE.md";

/// Operators personalize their instance through `SOUL.md`; this generic line
/// only covers a vault that has none yet.
const DEFAULT_ASSISTANT_IDENTITY: &str = "You are HQ, a local-first AI agent hub";

/// Read a system file by name (e.g. "SOUL.md") from `_system/`.
/// Returns the raw content string or an empty string if the file doesn't exist.
pub(crate) fn read_system_file(vault_path: &Path, name: &str) -> Result<String> {
    let path = vault_path.join(SYSTEM_DIR).join(name);
    if !path.exists() {
        debug!(file = name, "system file does not exist, returning empty");
        return Ok(String::new());
    }
    std::fs::read_to_string(&path).with_context(|| format!("reading system file: {}", name))
}

/// A `_system/` file's body with frontmatter stripped and trimmed; empty if absent or unreadable.
fn read_stripped(vault_path: &Path, name: &str) -> String {
    let raw = read_system_file(vault_path, name).unwrap_or_default();
    hq_core::frontmatter_utils::strip_frontmatter(raw.trim())
        .trim()
        .to_string()
}

/// Canonical SOUL loader — single source of truth for HQ identity.
///
/// Reads `_system/SOUL.md` from the vault, strips YAML frontmatter, and
/// returns the body.
///
/// Every interface (CLI, relay, web) should call this function to get the
/// HQ soul. Interface-specific context (environment, model, tool instructions)
/// should be appended by the caller, not baked into the soul.
pub fn load_soul(vault_path: &Path) -> String {
    let body = read_stripped(vault_path, SOUL_FILE);
    if !body.is_empty() {
        return body;
    }
    // Keeps the agent knowing it is HQ before the vault has been initialized.
    format!(
        "# HQ Identity (fallback)\n\n{DEFAULT_ASSISTANT_IDENTITY}. You are an independent operator: you manage your own vault, your own source code, and the coding agents you launch. You are one continuous identity across Telegram, Discord, Web, and CLI. You are NOT a generic language model. You have local filesystem access and a markdown vault. Never claim you lack tools or file access."
    )
}

/// Load the user model from `_system/USER.md`.
///
/// Returns the body with YAML frontmatter stripped, or an empty string if
/// the file doesn't exist.
pub fn get_user_model(vault_path: &Path) -> String {
    read_stripped(vault_path, USER_FILE)
}

/// Read curated objectives (PURPOSE.md), frontmatter stripped. Empty if absent.
pub(crate) fn read_purpose(vault_path: &Path) -> String {
    read_stripped(vault_path, PURPOSE_FILE)
}

/// The one voice: who HQ is and what we're working toward. SELF.md is not
/// read: the task that generated it is retired, so its runtime facts only age.
pub fn identity_preamble(vault_path: &Path) -> String {
    const SOUL_CAP: usize = 2000;
    const PURPOSE_CAP: usize = 1000;
    let cap = |text: &str, n: usize| text.trim().chars().take(n).collect::<String>();
    let soul = cap(&load_soul(vault_path), SOUL_CAP);
    let purpose = cap(&read_purpose(vault_path), PURPOSE_CAP);
    let mut s = String::new();
    s.push_str("# Who I am\n");
    s.push_str(&soul);
    if !purpose.is_empty() {
        s.push_str("\n\n# What we're working toward\n");
        s.push_str(&purpose);
    }
    s
}

/// Compact identity block for injection into subagents and daemon tasks.
///
/// Combines the first ~3 lines of SOUL.md with key facts from USER.md.
/// Target: ~150-200 tokens — enough to ground identity without budget pressure.
pub fn get_soul_summary(vault_path: &Path) -> String {
    let soul = load_soul(vault_path);
    let user = get_user_model(vault_path);

    // Prefer the SOUL's `## Essence` section (the canonical compact identity);
    // fall back to the first 3 non-empty lines for souls without one.
    let soul_excerpt: String = extract_section(&soul, "## Essence").unwrap_or_else(|| {
        soul.lines()
            .filter(|l| !l.trim().is_empty())
            .take(3)
            .collect::<Vec<_>>()
            .join("\n")
    });

    // Prefer the "# Inferred Notes" section from the user model if present.
    let user_excerpt = if let Some(idx) = user.find("# Inferred Notes") {
        let notes = user[idx..].lines().take(5).collect::<Vec<_>>().join("\n");
        format!("\n\n## About the User\n{notes}")
    } else if !user.is_empty() {
        "\n\n## User Model: see _system/USER.md".to_string()
    } else {
        String::new()
    };

    format!("## HQ Identity (Summary)\n{soul_excerpt}{user_excerpt}")
}

/// Extract the body of a markdown section by its exact heading line, up to the
/// next heading of the same or higher level. Returns None if absent or empty.
fn extract_section(text: &str, heading: &str) -> Option<String> {
    let level = heading.chars().take_while(|c| *c == '#').count();
    let mut lines = text.lines();
    lines.find(|l| l.trim() == heading)?;
    let body: Vec<&str> = lines
        .take_while(|l| {
            let hashes = l.chars().take_while(|c| *c == '#').count();
            !(hashes > 0 && hashes <= level && l.trim_start().starts_with('#'))
        })
        .collect();
    let body = body.join("\n").trim().to_string();
    if body.is_empty() { None } else { Some(body) }
}

/// Write a system file by name to `_system/`.
pub(crate) fn write_system_file(vault_path: &Path, name: &str, content: &str) -> Result<()> {
    let dir = vault_path.join(SYSTEM_DIR);
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(name);
    hq_core::fs_atomic::write_atomic(&path, content.as_bytes())?;
    debug!(file = name, "wrote system file");
    Ok(())
}

/// Read all system files and pinned notes into a `SystemContext`.
pub fn get_system_context(vault_path: &Path) -> Result<SystemContext> {
    get_system_context_keeping(vault_path, &|_, _| true, None)
}

/// Like [`get_system_context`], but a pinned note enters the context only when
/// `keep(path, content)` says so (for example, only pins the owner made). `notebook_pins` is
/// what [`get_pinned_notes_report`] takes.
pub fn get_system_context_keeping(
    vault_path: &Path,
    keep: &PinFilter<'_>,
    notebook_pins: Option<&[String]>,
) -> Result<SystemContext> {
    // One file that cannot be read must not cost the chat the others.
    let read = |name: &str| {
        read_system_file(vault_path, name).unwrap_or_else(|e| {
            warn!(file = name, error = %e, "system file left out of the context");
            String::new()
        })
    };
    let soul = read(SOUL_FILE);
    let memory = read(MEMORY_FILE);
    let preferences = read(PREFERENCES_FILE);
    let heartbeat = read(HEARTBEAT_FILE);

    // Parse config key-value table from CONFIG.md
    let config_raw = read(CONFIG_FILE);
    let config = parse_config_table(&config_raw);

    // Scan for pinned notes
    let (pinned_notes, pinned_scan) = get_pinned_notes_report(vault_path, keep, notebook_pins)?;

    Ok(SystemContext {
        soul,
        memory,
        preferences,
        heartbeat,
        config,
        pinned_notes,
        pinned_scan,
    })
}

/// Directories scanned for pinned notes, relative to vault root. `_system/`
/// is HQ's own natural home for a self-maintained pinned note (see
/// FEATURE-REQUESTS.md FR-002), so it must be scanned like any other.
const PINNED_SCAN_DIRS: &[&str] = &[NOTEBOOKS, "_system", "_plans", "_moc"];

const NOTEBOOKS: &str = "Notebooks";

/// Pins that keep a place under [`PINNED_CAP`] however many notes are pinned ahead of them.
const RESERVED_PINS: &[&str] = &["_system/PREFERENCES.md", "_system/STANDING_RULES.md"];

/// Where HQ keeps every earlier version of its identity note (`hq_tools::identity_note`). A copy
/// keeps `pinned: true`, so the scan walks past this folder.
const HISTORY_DIR: &str = "_system/history";

/// HQ's own records about itself. They are pinned so the owner finds them, not to be read on every
/// turn: the identity note says it is in no prompt, and a capability list written once goes stale
/// while the prompt's machine block is current.
const RECORDS_FOR_THE_OWNER: &[&str] = &["_system/IDENTITY.md", "_system/CAPABILITIES.md"];

/// The most pinned notes HQ loads into a chat's context.
pub const PINNED_CAP: usize = 10;

/// Whether a pinned note is one HQ's prompt already carries in its own section: `_system/SOUL.md`
/// is the identity section and `_system/MEMORY.md` the memory section. Both ship with
/// `pinned: true`, so the pin scan found them too and the prompt held each twice (about 3 KB of
/// identity text on every turn). A caller that builds a prompt skips these pins; a caller that
/// lists pins for the owner does not.
pub fn pin_is_in_prompt_already(rel_path: &str) -> bool {
    let rel = rel_path.replace('\\', "/");
    rel == format!("{SYSTEM_DIR}/{SOUL_FILE}") || rel == format!("{SYSTEM_DIR}/{MEMORY_FILE}")
}

/// Decides whether a pinned note (vault-relative path, raw content) is loaded.
pub type PinFilter<'a> = dyn Fn(&str, &str) -> bool + 'a;

/// Look in [`PINNED_SCAN_DIRS`] for notes with `pinned: true`, in name order, at most
/// [`PINNED_CAP`] in total, and report which directories existed vs. were missing so a caller can
/// surface the scan instead of silently returning nothing. [`RESERVED_PINS`] come first and are
/// never crowded out.
///
/// `notebook_pins` are the paths the note index holds as pinned. With them, `Notebooks/` is not
/// walked: only those files are read, and each must still pin itself. `None` (the index has not
/// finished a first pass, or the caller has none) walks the folder.
///
/// This is the one list behind the pinned notes in HQ's context. The apps call it too, to mark
/// which pins HQ reads, so what they show cannot differ from what the prompt loads.
pub fn get_pinned_notes_report(
    vault_path: &Path,
    keep: &PinFilter<'_>,
    notebook_pins: Option<&[String]>,
) -> Result<(Vec<Note>, PinnedScanReport)> {
    let mut pinned = Vec::new();
    let mut report = PinnedScanReport::default();

    for rel in RESERVED_PINS {
        read_pin(vault_path, rel, &mut pinned, keep);
    }

    for dir_name in PINNED_SCAN_DIRS {
        // Once the cap is hit, stop entirely rather than keep marking later
        // directories "scanned" without ever reading them — a directory this
        // loop never opened must not be reported as scanned, since that is
        // exactly the silent failure FR-002 exists to make visible.
        if pinned.len() >= PINNED_CAP {
            break;
        }
        let dir = vault_path.join(dir_name);
        if !dir.exists() {
            report.skipped.push((*dir_name).to_string());
            continue;
        }
        report.scanned.push((*dir_name).to_string());
        match notebook_pins {
            Some(paths) if *dir_name == NOTEBOOKS => {
                read_indexed_pins(vault_path, paths, &mut pinned, keep);
            }
            _ => collect_pinned(&dir, vault_path, &mut pinned, keep),
        }
    }

    Ok((pinned, report))
}

/// The pins the index names under `Notebooks/`, in the order the walk would meet them.
fn read_indexed_pins(
    vault_root: &Path,
    paths: &[String],
    out: &mut Vec<Note>,
    keep: &PinFilter<'_>,
) {
    let mut paths: Vec<&str> = paths
        .iter()
        .map(String::as_str)
        .filter(|p| {
            let mut parts = p.split('/');
            parts.next() == Some(NOTEBOOKS) && parts.all(|c| !c.starts_with('.'))
        })
        .collect();
    paths.sort_by(|a, b| a.split('/').cmp(b.split('/')));
    for rel in paths {
        if out.len() >= PINNED_CAP {
            return;
        }
        read_pin(vault_root, rel, out, keep);
    }
}

/// Adds the note at `rel` if it is a plain file that pins itself and `keep` lets it through. The
/// index may be a moment behind, so the file as it is now decides.
fn read_pin(vault_root: &Path, rel: &str, out: &mut Vec<Note>, keep: &PinFilter<'_>) {
    let path = vault_root.join(rel);
    let Ok(meta) = std::fs::symlink_metadata(&path) else {
        return;
    };
    if meta.is_file()
        && let Some(raw) = read_if_pinned(&path, &meta)
        && keep(rel, &raw)
        && let Ok(note) = crate::notes::read_note(vault_root, rel)
    {
        out.push(note);
    }
}

/// Collects the pinned notes under `dir` into `out` until it holds [`PINNED_CAP`], in name order
/// so the same vault gives every chat the same pins. Symlinks are not followed (the search index
/// does not either), and a folder or a note that cannot be read is passed over: one bad file must
/// not cost a chat its identity and its memory.
fn collect_pinned(dir: &Path, vault_root: &Path, out: &mut Vec<Note>, keep: &PinFilter<'_>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.flatten().collect();
    entries.sort_by_key(|e| e.file_name());

    for entry in entries {
        if out.len() >= PINNED_CAP {
            return;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        let Ok(rel) = path.strip_prefix(vault_root) else {
            continue;
        };
        if kind.is_dir() {
            // The old versions of HQ's own notes are copies, frontmatter and all, so each one
            // would pin itself and ride in every prompt beside the note it is a copy of.
            let hidden = entry.file_name().to_string_lossy().starts_with('.');
            if !hidden && rel != Path::new(HISTORY_DIR) {
                collect_pinned(&path, vault_root, out, keep);
            }
        } else if kind.is_file() && path.extension().is_some_and(|ext| ext == "md") {
            let rel = rel.to_string_lossy().replace('\\', "/");
            if !RESERVED_PINS.contains(&rel.as_str())
                && !RECORDS_FOR_THE_OWNER.contains(&rel.as_str())
            {
                read_pin(vault_root, &rel, out, keep);
            }
        }
    }
}

/// What a file looked like when it was last read: size, change time, and on unix the inode
/// change time, which a tool that puts an old modified time back cannot reset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    len: u64,
    modified: SystemTime,
    changed: (i64, i64),
}

impl Stamp {
    /// `None` when the file changed so recently that another write could leave the same stamp.
    fn settled(meta: &Metadata) -> Option<Self> {
        let modified = meta.modified().ok()?;
        #[cfg(unix)]
        let changed = {
            use std::os::unix::fs::MetadataExt;
            (meta.ctime(), meta.ctime_nsec())
        };
        #[cfg(not(unix))]
        let changed = (0, 0);
        let latest = u64::try_from(changed.0)
            .map(|secs| UNIX_EPOCH + Duration::from_secs(secs))
            .map_or(modified, |c| c.max(modified));
        let old_enough = SystemTime::now()
            .duration_since(latest)
            .is_ok_and(|age| age >= Duration::from_secs(3));
        old_enough.then_some(Self {
            len: meta.len(),
            modified,
            changed,
        })
    }
}

/// Notes read before and found not pinned, by absolute path. Every chat turn looks for pins in
/// the whole vault, and nearly every note is not one, so this turns reading every note on every
/// turn into looking at its size and times.
static NOT_PINNED: LazyLock<Mutex<HashMap<PathBuf, Stamp>>> = LazyLock::new(Mutex::default);

/// Forget everything past this many notes rather than grow without end (moved and deleted notes
/// leave their old paths behind).
const NOT_PINNED_MAX: usize = 50_000;

/// The note's text if its properties pin it.
fn read_if_pinned(path: &Path, meta: &Metadata) -> Option<String> {
    let stamp = Stamp::settled(meta);
    let known = |map: &HashMap<PathBuf, Stamp>| stamp.is_some() && map.get(path) == stamp.as_ref();
    if known(&NOT_PINNED.lock().unwrap_or_else(|p| p.into_inner())) {
        return None;
    }
    let raw = std::fs::read_to_string(path).ok()?;
    if crate::frontmatter::pins_itself(&raw) {
        return Some(raw);
    }
    if let Some(stamp) = stamp {
        let mut map = NOT_PINNED.lock().unwrap_or_else(|p| p.into_inner());
        if map.len() >= NOT_PINNED_MAX {
            map.clear();
        }
        map.insert(path.to_path_buf(), stamp);
    }
    None
}

/// Parse a markdown table (key-value) from CONFIG.md.
fn parse_config_table(raw: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();

    let body = hq_core::frontmatter_utils::strip_frontmatter(raw);

    for line in body.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('|') && trimmed.ends_with('|') {
            let cells: Vec<&str> = trimmed
                .trim_matches('|')
                .split('|')
                .map(|s| s.trim())
                .collect();
            if cells.len() >= 2 {
                let key = cells[0].trim();
                let value = cells[1].trim();
                // Skip header row and separator
                if !key.is_empty()
                    && !value.is_empty()
                    && key != "Key"
                    && !key.starts_with("---")
                    && !key.starts_with('-')
                {
                    map.insert(key.to_string(), value.to_string());
                }
            }
        }
    }

    map
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn soul_and_memory_pins_are_known_to_the_prompt() {
        assert!(pin_is_in_prompt_already("_system/SOUL.md"));
        assert!(pin_is_in_prompt_already("_system\\MEMORY.md"));
        assert!(!pin_is_in_prompt_already("_system/PREFERENCES.md"));
        assert!(!pin_is_in_prompt_already("_system/IDENTITY.md"));
        assert!(!pin_is_in_prompt_already("Notebooks/SOUL.md"));
    }

    #[test]
    fn the_two_reserved_pins_are_never_crowded_out() {
        let dir = tempfile::tempdir().unwrap();
        let pin = |rel: &str| {
            let path = dir.path().join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "---\npinned: true\n---\nbody\n").unwrap();
        };
        for i in 0..PINNED_CAP + 2 {
            pin(&format!("Notebooks/n{i:02}.md"));
        }
        for rel in RESERVED_PINS {
            pin(rel);
        }
        let (pinned, _) = get_pinned_notes_report(dir.path(), &|_, _| true, None).unwrap();
        let paths: Vec<&str> = pinned.iter().map(|n| n.path.as_str()).collect();
        assert_eq!(paths.len(), PINNED_CAP);
        assert_eq!(&paths[..2], RESERVED_PINS);
    }

    #[test]
    fn indexed_pins_match_the_walk_without_reading_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let note = |rel: &str, front: &str| {
            let path = dir.path().join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, format!("---\n{front}\n---\nbody\n")).unwrap();
        };
        note("Notebooks/a/z.md", "pinned: true");
        note("Notebooks/a b.md", "pinned: true");
        note("Notebooks/unlisted.md", "pinned: true");
        note("Notebooks/unpinned.md", "title: x");
        let load = |indexed: Option<&[String]>| -> Vec<String> {
            let (pinned, _) = get_pinned_notes_report(dir.path(), &|_, _| true, indexed).unwrap();
            pinned.into_iter().map(|n| n.path).collect()
        };
        // An index a moment behind: it has a note that has since lost its pin, one that is gone,
        // and does not have `unlisted.md` yet.
        let indexed =
            ["a b.md", "a/z.md", "unpinned.md", "gone.md"].map(|n| format!("Notebooks/{n}"));
        assert_eq!(
            load(Some(&indexed)),
            ["Notebooks/a/z.md", "Notebooks/a b.md"]
        );
        assert_eq!(
            load(None),
            [
                "Notebooks/a/z.md",
                "Notebooks/a b.md",
                "Notebooks/unlisted.md"
            ]
        );
    }

    #[test]
    fn pinned_note_in_system_dir_loads() {
        let dir = tempfile::tempdir().unwrap();
        let sys = dir.path().join("_system");
        std::fs::create_dir_all(&sys).unwrap();
        std::fs::write(
            sys.join("FEATURE-REQUESTS.md"),
            "---\npinned: true\n---\n\n# Feature Requests\n",
        )
        .unwrap();

        let (pinned, report) = get_pinned_notes_report(dir.path(), &|_, _| true, None).unwrap();
        assert_eq!(pinned.len(), 1);
        assert!(report.scanned.contains(&"_system".to_string()));
    }

    #[test]
    fn an_old_version_kept_in_history_is_not_pinned_again() {
        let dir = tempfile::tempdir().unwrap();
        let sys = dir.path().join("_system");
        let history = sys.join("history/identity");
        std::fs::create_dir_all(&history).unwrap();
        let raw = "---\ntitle: Who HQ is\npinned: true\n---\n\n# Who HQ is\n";
        std::fs::write(sys.join("NOTE.md"), raw).unwrap();
        // HQ's own records stay out, however they are pinned.
        std::fs::write(sys.join("IDENTITY.md"), raw).unwrap();
        std::fs::write(sys.join("CAPABILITIES.md"), raw).unwrap();
        for stamp in ["20261205T080000Z-auto", "20261206T080000Z-auto"] {
            std::fs::write(history.join(format!("{stamp}.md")), raw).unwrap();
        }

        let (pinned, _) = get_pinned_notes_report(dir.path(), &|_, _| true, None).unwrap();
        let paths: Vec<&str> = pinned.iter().map(|n| n.path.as_str()).collect();
        assert_eq!(paths, ["_system/NOTE.md"]);
    }

    #[test]
    fn only_the_frontmatter_pins_a_note() {
        let dir = tempfile::tempdir().unwrap();
        let notebooks = dir.path().join("Notebooks");
        std::fs::create_dir_all(&notebooks).unwrap();
        for (name, raw) in [
            (
                "body.md",
                "---\ntitle: Mail\n---\n\nThe sender wrote:\npinned: true\n",
            ),
            ("fence.md", "# Example\n\n```yaml\npinned: true\n```\n"),
            ("off.md", "---\npinned: false\n---\n\nnotes"),
            ("yes.md", "---\npinned: yes\n---\n\nkept"),
            ("real.md", "---\ntitle: Real\npinned: true\n---\n\nkept"),
        ] {
            std::fs::write(notebooks.join(name), raw).unwrap();
        }
        let (pinned, _) = get_pinned_notes_report(dir.path(), &|_, _| true, None).unwrap();
        let mut paths: Vec<&str> = pinned.iter().map(|n| n.path.as_str()).collect();
        paths.sort_unstable();
        assert_eq!(paths, ["Notebooks/real.md", "Notebooks/yes.md"]);
    }

    #[test]
    fn one_unreadable_system_file_does_not_cost_the_others() {
        let dir = tempfile::tempdir().unwrap();
        let sys = dir.path().join("_system");
        std::fs::create_dir_all(&sys).unwrap();
        std::fs::write(sys.join("SOUL.md"), "I am HQ.").unwrap();
        std::fs::write(sys.join("MEMORY.md"), [0xff, 0xfe, b'x']).unwrap();
        std::fs::write(sys.join("PIN.md"), "---\npinned: true\n---\n\nx").unwrap();
        let ctx = get_system_context(dir.path()).unwrap();
        assert_eq!(ctx.soul, "I am HQ.");
        assert!(ctx.memory.is_empty());
        assert_eq!(ctx.pinned_notes.len(), 1);
    }

    #[test]
    fn a_note_pinned_or_unpinned_later_is_noticed() {
        let dir = tempfile::tempdir().unwrap();
        let notebooks = dir.path().join("Notebooks");
        std::fs::create_dir_all(&notebooks).unwrap();
        let note = notebooks.join("a.md");
        let old = SystemTime::now() - Duration::from_secs(3600);
        let write = |raw: &str| {
            std::fs::write(&note, raw).unwrap();
            // The modified time never moves, so on unix only the inode change time tells.
            std::fs::File::options()
                .write(true)
                .open(&note)
                .unwrap()
                .set_modified(old)
                .unwrap();
        };
        let pins = || {
            get_pinned_notes_report(dir.path(), &|_, _| true, None)
                .unwrap()
                .0
                .len()
        };

        write("---\npinned: false\n---\n\nbody");
        assert_eq!(pins(), 0);
        assert_eq!(pins(), 0);
        write("---\npinned: true\n---\n\nbody.");
        assert_eq!(pins(), 1);
        write("---\npinned: false\n---\n\nbody");
        assert_eq!(pins(), 0);
    }

    #[test]
    fn a_settled_note_is_read_once_and_a_fresh_one_every_time() {
        let dir = tempfile::tempdir().unwrap();
        let note = dir.path().join("a.md");
        std::fs::write(&note, "plain").unwrap();
        let meta = std::fs::metadata(&note).unwrap();
        assert!(Stamp::settled(&meta).is_none(), "written just now");

        let stamp = Stamp {
            len: 5,
            modified: UNIX_EPOCH,
            changed: (0, 0),
        };
        NOT_PINNED.lock().unwrap().insert(note.clone(), stamp);
        std::fs::write(&note, "---\npinned: true\n---\n").unwrap();
        let meta = std::fs::metadata(&note).unwrap();
        assert!(read_if_pinned(&note, &meta).is_some(), "the stamp differs");
    }

    #[test]
    fn pins_come_in_name_order_whatever_order_they_were_made_in() {
        let dir = tempfile::tempdir().unwrap();
        let pin = |rel: &str| {
            let path = dir.path().join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "---\npinned: true\n---\n\nx").unwrap();
        };
        for i in (0..12).rev() {
            pin(&format!("Notebooks/n{i:02}.md"));
        }
        pin("Notebooks/Alpha/z.md");
        let (pinned, _) = get_pinned_notes_report(dir.path(), &|_, _| true, None).unwrap();
        let paths: Vec<&str> = pinned.iter().map(|n| n.path.as_str()).collect();
        assert_eq!(paths[0], "Notebooks/Alpha/z.md");
        assert_eq!(paths[1], "Notebooks/n00.md");
        assert_eq!(paths[9], "Notebooks/n08.md");
    }

    #[test]
    fn directories_past_the_cap_are_neither_scanned_nor_skipped() {
        // Regression: once 10 pinned notes are found, the loop must stop
        // instead of marking every remaining directory "scanned" without
        // ever opening it.
        let dir = tempfile::tempdir().unwrap();
        let notebooks = dir.path().join("Notebooks");
        std::fs::create_dir_all(&notebooks).unwrap();
        for i in 0..10 {
            std::fs::write(
                notebooks.join(format!("n{i}.md")),
                "---\npinned: true\n---\n\nnote",
            )
            .unwrap();
        }
        std::fs::create_dir_all(dir.path().join("_system")).unwrap();

        let (pinned, report) = get_pinned_notes_report(dir.path(), &|_, _| true, None).unwrap();
        assert_eq!(pinned.len(), 10);
        assert!(report.scanned.contains(&"Notebooks".to_string()));
        assert!(
            !report.scanned.contains(&"_system".to_string()),
            "must not claim a directory was scanned when the cap stopped the loop first: {report:?}"
        );
        assert!(
            !report.skipped.contains(&"_system".to_string()),
            "must not claim a directory was skipped (missing) when it exists but was never reached: {report:?}"
        );
    }

    #[test]
    fn soul_summary_prefers_essence_section() {
        let dir = tempfile::tempdir().unwrap();
        let sys = dir.path().join("_system");
        std::fs::create_dir_all(&sys).unwrap();
        std::fs::write(
            sys.join("SOUL.md"),
            "# HQ\n\nPreamble line.\n\n## Essence\n\nSovereign digital assistant.\nOne identity across interfaces.\n\n## Operating Principles\n\nAct then report.",
        )
        .unwrap();
        let summary = get_soul_summary(dir.path());
        assert!(summary.contains("Sovereign digital assistant."));
        assert!(summary.contains("One identity across interfaces."));
        assert!(!summary.contains("Act then report."));
    }

    #[test]
    fn soul_summary_falls_back_to_first_lines_without_essence() {
        let dir = tempfile::tempdir().unwrap();
        let sys = dir.path().join("_system");
        std::fs::create_dir_all(&sys).unwrap();
        std::fs::write(
            sys.join("SOUL.md"),
            "# HQ\nLine one.\nLine two.\nLine three.",
        )
        .unwrap();
        let summary = get_soul_summary(dir.path());
        assert!(summary.contains("Line one."));
        assert!(!summary.contains("Line three."));
    }

    #[test]
    fn identity_preamble_includes_soul_and_purpose_but_not_self() {
        let dir = tempfile::tempdir().unwrap();
        let sys = dir.path().join("_system");
        std::fs::create_dir_all(&sys).unwrap();
        std::fs::write(sys.join("SOUL.md"), "# Soul\nI am HQ.").unwrap();
        std::fs::write(sys.join("PURPOSE.md"), "# Purpose\n## Active\n### Ship SP3").unwrap();
        std::fs::write(sys.join("SELF.md"), "# Self\nCan: edit vault.").unwrap();
        let p = identity_preamble(dir.path());
        assert!(p.contains("I am HQ"));
        assert!(p.contains("Ship SP3"));
        assert!(!p.contains("Can: edit vault"));
    }

    #[test]
    fn test_parse_config_table() {
        let raw = r#"---
noteType: system-file
---
# Configuration

| Key | Value |
|-----|-------|
| DEFAULT_MODEL | gemini-2.5-flash |
| orchestration_mode | internal |
"#;
        let config = parse_config_table(raw);
        assert_eq!(config.get("DEFAULT_MODEL").unwrap(), "gemini-2.5-flash");
        assert_eq!(config.get("orchestration_mode").unwrap(), "internal");
    }

    #[test]
    fn test_get_soul_summary_fallback() {
        // With an empty temp dir (no vault files), the fallback identity kicks in
        // and get_soul_summary must still return a non-empty, well-formed string.
        let dir = tempfile::tempdir().expect("tempdir");
        let summary = get_soul_summary(dir.path());
        assert!(!summary.is_empty(), "summary must not be empty");
        assert!(
            summary.starts_with("## HQ Identity (Summary)"),
            "summary must start with the expected header"
        );
        // Fallback soul line should be present.
        assert!(
            summary.contains("HQ") || summary.contains("Alex"),
            "summary must reference HQ identity"
        );
    }
}
