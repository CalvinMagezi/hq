//! Terminals opened for an agent from elsewhere (`desktop.term_open`, after the owner's card): the
//! shell already runs in the terminals host, and a note in `opened/` asks the window to show it as
//! a tab, so the owner can watch it, type in it and close it.

use serde::Deserialize;
use std::fs;
use std::path::{Path, PathBuf};

/// Notes read in one look, and the largest one: more or bigger are not ours.
const MAX_NOTES: usize = 32;
const MAX_BYTES: u64 = 4096;

#[derive(Debug, Deserialize)]
struct Written {
    pane: String,
    folder: PathBuf,
}

/// One terminal waiting for its tab.
#[derive(Debug, PartialEq, Eq)]
pub struct Note {
    pub file: PathBuf,
    pub pane: String,
    pub folder: PathBuf,
}

/// The notes under the desktop folder. One that cannot be what it says is removed.
pub fn notes(desktop_dir: &Path) -> Vec<Note> {
    let Ok(entries) = fs::read_dir(desktop_dir.join("opened")) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for file in entries.flatten().map(|e| e.path()).take(MAX_NOTES) {
        if file.extension().is_none_or(|x| x != "json") {
            continue;
        }
        match read(&file) {
            Some(note) => found.push(note),
            None => drop(fs::remove_file(&file)),
        }
    }
    found
}

fn read(file: &Path) -> Option<Note> {
    let meta = fs::symlink_metadata(file).ok()?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return None;
    }
    let written: Written = serde_json::from_slice(&fs::read(file).ok()?).ok()?;
    let rest = written.pane.strip_prefix(hq_host::DESK_OPENED_PREFIX)?;
    let plain =
        !rest.is_empty() && rest.len() <= 32 && rest.bytes().all(|b| b.is_ascii_alphanumeric());
    (plain && written.folder.is_absolute()).then(|| Note {
        file: file.to_path_buf(),
        pane: written.pane,
        folder: written.folder,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_note_about_a_terminal_hq_may_open_is_taken() {
        let dir = tempfile::tempdir().unwrap();
        let opened = dir.path().join("opened");
        fs::create_dir_all(&opened).unwrap();
        fs::write(
            opened.join("a.json"),
            r#"{"pane":"ag-1a2b","folder":"/w","at":1}"#,
        )
        .unwrap();
        fs::write(opened.join("b.json"), r#"{"pane":"t3","folder":"/w"}"#).unwrap();
        fs::write(opened.join("c.json"), r#"{"pane":"ag-x","folder":"w"}"#).unwrap();
        fs::write(opened.join("d.json"), "not json").unwrap();
        let found = notes(dir.path());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].pane, "ag-1a2b");
        assert_eq!(
            fs::read_dir(&opened).unwrap().count(),
            1,
            "the rest are removed"
        );
    }
}
