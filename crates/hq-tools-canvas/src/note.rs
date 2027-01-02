//! A canvas lives in a vault note: front matter saying so, any words the writer likes, and one
//! fenced `canvas` block holding the markup. This file finds and replaces that block, and says
//! which paths and pictures a canvas may use.

use std::ops::Range;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use hq_convert::brand::load_brand_kit;
use hq_vault::rel_path::{RelPath, owner_only_folder};

/// Where new canvases go when no path is given.
pub const DESIGN_DIR: &str = "Notebooks/Design";
/// The front matter value that marks a note as a canvas, so the apps offer its boards as pages.
pub const KIND: &str = "canvas";
/// The most bytes read for a picture a canvas shows.
const MAX_PICTURE: u64 = 12 * 1024 * 1024;

/// The clean vault-relative path of a canvas note. Folders HQ keeps for itself (`_…`, `.…`) and
/// the ones it reads as instructions are refused.
pub fn note_path(vault: &Path, raw: &str) -> Result<String> {
    let raw = raw.trim();
    let mut rel = RelPath::parse(raw)?.normalized();
    if rel.is_empty() {
        bail!("`path` is empty: give a note such as {DESIGN_DIR}/Checkout.md");
    }
    if !rel.to_ascii_lowercase().ends_with(".md") {
        rel.push_str(".md");
    }
    let parsed = RelPath::parse(&rel)?;
    let hidden = rel.split('/').any(|p| p.starts_with(['.', '_']));
    if hidden
        || parsed
            .top_in(&hq_vault::rel_path::system_folders())
            .is_some()
    {
        bail!("'{rel}' is in a folder HQ keeps for itself; put the canvas under {DESIGN_DIR}/");
    }
    inside(vault, &rel)?;
    Ok(rel)
}

/// Refuses a path that leaves the vault through a link: the nearest folder that exists must
/// resolve to somewhere inside it.
fn inside(vault: &Path, rel: &str) -> Result<PathBuf> {
    let root = vault
        .canonicalize()
        .context("the vault folder is missing")?;
    let full = vault.join(rel);
    let mut probe: &Path = &full;
    while std::fs::symlink_metadata(probe).is_err() {
        probe = probe.parent().context("the vault folder is missing")?;
    }
    let real = probe
        .canonicalize()
        .with_context(|| format!("'{rel}' cannot be opened"))?;
    if !real.starts_with(&root) {
        bail!("'{rel}' leads outside the vault");
    }
    Ok(full)
}

/// The opening line of a fence: how many backticks, when it opens a `kind` block.
fn opens(line: &str, kind: &str) -> Option<usize> {
    let line = line.trim_end();
    let ticks = line.chars().take_while(|c| *c == '`').count();
    (ticks >= 3 && line[ticks..].trim() == kind).then_some(ticks)
}

/// Where the first `canvas` block of `text` is: the whole block with its fences, and the markup.
pub fn find_block(text: &str) -> Option<(Range<usize>, Range<usize>)> {
    find_fence(text, KIND)
}

/// [`find_block`] for a block of another kind.
pub fn find_fence(text: &str, kind: &str) -> Option<(Range<usize>, Range<usize>)> {
    let mut at = 0;
    let mut open: Option<(usize, usize, usize)> = None;
    // A canvas block shown inside another fence is an example, not the canvas.
    let mut other: Option<usize> = None;
    for line in text.split_inclusive('\n') {
        let start = at;
        at += line.len();
        let bare = line.trim();
        let ticks = bare.chars().take_while(|c| *c == '`').count();
        let closes = |n: usize| ticks >= n && ticks == bare.len();
        if let Some((from, body, n)) = open {
            if closes(n) {
                return Some((from..start + line.trim_end().len(), body..start));
            }
        } else if let Some(n) = other {
            if closes(n) {
                other = None;
            }
        } else if let Some(n) = opens(line, kind) {
            open = Some((start, at, n));
        } else if ticks >= 3 {
            other = Some(ticks);
        }
    }
    None
}

/// The markup of a note's canvas.
pub fn markup<'a>(text: &'a str, rel: &str) -> Result<&'a str> {
    let (_, body) = find_block(text)
        .with_context(|| format!("{rel} has no canvas block; make one with action draw"))?;
    Ok(&text[body])
}

pub(crate) fn fenced(kind: &str, markup: &str) -> String {
    let longest = markup
        .lines()
        .map(|l| l.trim_start().chars().take_while(|c| *c == '`').count())
        .max()
        .unwrap_or(0);
    let fence = "`".repeat((longest + 1).max(3));
    format!("{fence}{kind}\n{}\n{fence}", markup.trim_matches('\n'))
}

/// `text` with its canvas block replaced by `markup`, or with one added at the end. Every other
/// byte stays as it was.
pub fn with_markup(text: &str, markup: &str) -> String {
    let block = fenced(KIND, markup);
    match find_block(text) {
        Some((whole, _)) => format!("{}{block}{}", &text[..whole.start], &text[whole.end..]),
        None => {
            let body = mark(text);
            format!("{}\n\n{block}\n", body.trim_end())
        }
    }
}

/// A new canvas note.
pub fn new_note(title: &str, markup: &str) -> String {
    let title = title.replace(['\n', '\r'], " ").replace('\\', "\\\\");
    format!(
        "---\ntitle: \"{}\"\nsuite_kind: {KIND}\n---\n\n{}\n",
        title.replace('"', "\\\""),
        fenced(KIND, markup)
    )
}

/// Adds `suite_kind: canvas` to a note that names no kind of its own.
fn mark(text: &str) -> String {
    let Some(rest) = text.strip_prefix("---\n") else {
        return format!("---\nsuite_kind: {KIND}\n---\n\n{text}");
    };
    let Some(end) = rest.find("\n---") else {
        return text.to_string();
    };
    if rest[..end].lines().any(|l| l.starts_with("suite_kind:")) {
        return text.to_string();
    }
    format!("---\nsuite_kind: {KIND}\n{rest}")
}

/// Whether the note says it is a canvas.
pub fn is_canvas(text: &str) -> bool {
    let Some(rest) = text.strip_prefix("---\n") else {
        return false;
    };
    rest.lines()
        .take_while(|l| l.trim_end() != "---")
        .filter_map(|l| l.strip_prefix("suite_kind:"))
        .any(|v| v.trim().trim_matches(['"', '\'']) == KIND)
}

/// The pictures a canvas may show: files of the owner's own folders in the vault. No addresses,
/// nothing from HQ's folders, and nothing from the folders only the owner reads.
pub struct VaultPictures<'a>(pub &'a Path);

impl hq_canvas::Assets for VaultPictures<'_> {
    fn brand(&self, name: &str) -> Option<hq_canvas::Brand> {
        let kit = load_brand_kit(self.0, name).ok()?;
        Some(hq_canvas::Brand {
            accent: kit.primary_color,
            others: kit.secondary_colors,
            bg: kit.canvas.bg,
            surface: kit.canvas.surface,
            text: kit.canvas.text,
            radius: kit.canvas.radius,
            dark: kit.canvas.theme.as_deref() == Some("dark"),
        })
    }

    fn read(&self, src: &str) -> Option<Vec<u8>> {
        if let Some(logo) = src.strip_prefix("brand:") {
            let (name, shade) = logo.rsplit_once('/')?;
            // The kit's paths are already held inside the vault by `load_brand_kit`.
            let kit = load_brand_kit(self.0, name).ok()?;
            let file = match shade {
                "dark" => kit.logo_dark.or(kit.logo_light),
                _ => kit.logo_light.or(kit.logo_dark),
            }?;
            let meta = std::fs::metadata(&file).ok()?;
            return (meta.is_file() && meta.len() <= MAX_PICTURE)
                .then(|| std::fs::read(file).ok())?;
        }
        let path = RelPath::parse(src.trim()).ok()?;
        let rel = path.normalized();
        let hidden = rel.split('/').any(|p| p.starts_with(['.', '_']));
        if rel.is_empty() || hidden || src.contains("://") {
            return None;
        }
        if owner_only_folder(&rel).ok()?.is_some() {
            return None;
        }
        let full = inside(self.0, &rel).ok()?;
        // A link may not reach into a folder the plain path could not name.
        let real = full.canonicalize().ok()?;
        let below = real.strip_prefix(self.0.canonicalize().ok()?).ok()?;
        if below
            .components()
            .any(|c| c.as_os_str().to_string_lossy().starts_with(['.', '_']))
        {
            return None;
        }
        let meta = std::fs::metadata(&real).ok()?;
        if !meta.is_file() || meta.len() > MAX_PICTURE {
            return None;
        }
        std::fs::read(real).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_block_is_found_and_replaced_without_touching_the_rest() {
        let note = "---\ntitle: A\n---\n\nWhy.\n\n```canvas\n<board/>\n```\n\nAfter.\n";
        assert_eq!(markup(note, "a.md").unwrap(), "<board/>\n");
        let changed = with_markup(note, "<board name=\"B\"/>");
        assert_eq!(
            changed,
            "---\ntitle: A\n---\n\nWhy.\n\n```canvas\n<board name=\"B\"/>\n```\n\nAfter.\n"
        );
    }

    #[test]
    fn an_example_inside_another_fence_is_not_the_canvas() {
        let note = "````md\n```canvas\n<board/>\n```\n````\n";
        assert!(find_block(note).is_none());
    }

    #[test]
    fn a_plain_note_gains_a_block_and_is_marked_but_a_document_keeps_its_kind() {
        let out = with_markup("# Plan\n", "<board/>");
        assert!(is_canvas(&out), "{out}");
        assert!(out.contains("# Plan\n\n```canvas\n<board/>\n```\n"));
        let doc = with_markup("---\nsuite_kind: doc\n---\n\nText\n", "<board/>");
        assert!(!is_canvas(&doc));
    }

    #[test]
    fn markup_holding_backticks_is_fenced_longer() {
        let note = new_note("A \"b\"", "<board><text>\n```\n</text></board>");
        let body = markup(&note, "a.md").unwrap();
        assert!(body.contains("```\n</text>"), "{body}");
        assert!(note.contains("title: \"A \\\"b\\\"\""));
    }

    #[test]
    fn only_the_owners_folders_hold_canvases_and_pictures() {
        let v = tempfile::tempdir().unwrap();
        assert_eq!(
            note_path(v.path(), "./Notebooks//a").unwrap(),
            "Notebooks/a.md"
        );
        for bad in ["_data/a.md", "skills/a.md", "../a.md", ".obsidian/a.md", ""] {
            assert!(note_path(v.path(), bad).is_err(), "{bad}");
        }
        for (rel, ok) in [
            ("Notebooks/a.png", true),
            ("_data/a.png", false),
            ("People/a.png", false),
        ] {
            let full = v.path().join(rel);
            std::fs::create_dir_all(full.parent().unwrap()).unwrap();
            std::fs::write(full, b"png").unwrap();
            let got = hq_canvas::Assets::read(&VaultPictures(v.path()), rel);
            assert_eq!(got.is_some(), ok, "{rel}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_out_of_the_vault_is_refused() {
        let v = tempfile::tempdir().unwrap();
        let out = tempfile::tempdir().unwrap();
        std::fs::write(out.path().join("s.png"), b"secret").unwrap();
        std::os::unix::fs::symlink(out.path(), v.path().join("Shared")).unwrap();
        assert!(note_path(v.path(), "Shared/a.md").is_err());
        let got = hq_canvas::Assets::read(&VaultPictures(v.path()), "Shared/s.png");
        assert!(got.is_none());
    }
}
