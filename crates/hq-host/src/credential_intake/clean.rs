//! `host.credential_clean`: a value that is in the Lockbox goes out of the note it stood in, and
//! the item's name stands there instead.
//!
//! HQ calls this only on the owner's signed yes, once it has seen that the Lockbox holds exactly this
//! value (`hq_tools::lockbox::door::from_file`). The new text takes the old one's place in one step, so
//! a crash leaves one or the other whole. No copy of the old file is kept.

use std::fs::File;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use hq_core::credential_finder as finder;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{changed, err, places, read};
use crate::proto::ErrorBody;

const OWNER_WRITES: u32 = 0o200;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Params {
    path: String,
    /// SHA-256 of the file the look read.
    sha256: String,
    id: String,
    /// The Lockbox item that holds the value now.
    item: String,
}

/// A file that cannot be replaced without losing something, or without leaving the value elsewhere.
fn replaceable(file: &File) -> Result<(), ErrorBody> {
    let meta = file
        .metadata()
        .map_err(|_| err("io", "the file could not be read"))?;
    if meta.nlink() > 1 {
        return Err(err(
            "not_changed",
            "the same file also stands under another name, where the value would stay. Change it by hand",
        ));
    }
    if meta.uid() != rustix::process::geteuid().as_raw() || meta.mode() & OWNER_WRITES == 0 {
        return Err(err(
            "not_changed",
            "the file is read-only or belongs to another user. Change it by hand",
        ));
    }
    Ok(())
}

pub(super) fn clean(home: &Path, p: &Params) -> Result<Value, ErrorBody> {
    let marker =
        finder::marker(&p.item).ok_or_else(|| err("invalid_params", "that is no item's name"))?;
    let place = super::place(home, &p.path)?;
    if !places::is_note(&place) {
        return Err(err(
            "not_a_note",
            "a value is taken out of a note only (.md, .markdown, .txt): a program may be using this file",
        ));
    }
    let seen = read(home, &place)?;
    if seen.sha256 != p.sha256 {
        return Err(changed());
    }
    replaceable(&seen.file)?;
    let out = finder::take_out(&seen.text, &p.id, &marker).ok_or_else(changed)?;
    // Right before the new text goes in: somebody may have saved the file since.
    if read(home, &seen.real)?.sha256 != p.sha256 {
        return Err(changed());
    }
    hq_core::fs_atomic::write_atomic(&seen.real, out.text.as_bytes())
        .map_err(|_| err("io", "the file could not be written, so it is as it was"))?;
    Ok(json!({
        "path": seen.real.to_string_lossy(),
        "sha256": hex::encode(Sha256::digest(&out.text)),
        "lines": out.lines,
        "left": out.left,
    }))
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    use super::super::tests::{home, look_at, planted};
    use super::super::{call_in, read};
    use super::*;

    const NOTE: &str = "~/Documents/notes.md";

    fn note() -> String {
        format!(
            "# acme\nPassword: {0}\n\nIt was {0} before.\n\nOld password: {0}\n",
            planted()
        )
    }

    fn with_note() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let (tmp, home) = home();
        let file = home.join("Documents/notes.md");
        std::fs::write(&file, note()).unwrap();
        (tmp, home, file)
    }

    fn ask(path: &str, seen: &Value) -> Value {
        json!({ "path": path, "sha256": seen["sha256"], "id": seen["findings"][0]["id"],
            "item": "acme-staging" })
    }

    fn call(home: &Path, params: &Value) -> Result<Value, ErrorBody> {
        call_in(home, "host.credential_clean", params)
    }

    #[test]
    fn the_value_goes_and_the_items_name_stands_there_with_nothing_left_beside() {
        let (_tmp, home, file) = with_note();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o640)).unwrap();
        let seen = look_at(&home, NOTE).unwrap();
        let done = call(&home, &ask(NOTE, &seen)).unwrap();
        assert_eq!(done["lines"], json!([2, 6]));
        assert_eq!(done["left"], 1);
        assert!(!done.to_string().contains(&planted()));
        let now = std::fs::read_to_string(&file).unwrap();
        let mark = "[in-hq-lockbox:acme-staging]";
        let expected = format!(
            "# acme\nPassword: {mark}\n\nIt was {} before.\n\nOld password: {mark}\n",
            planted()
        );
        assert!(now == expected);
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o640);
        let names = std::fs::read_dir(file.parent().unwrap()).unwrap().count();
        assert_eq!(names, 1, "no copy stays");
        let place = file.canonicalize().unwrap();
        assert_eq!(done["sha256"], json!(read(&home, &place).unwrap().sha256));
        // The same call again finds another file than the one it was for.
        let again = call(&home, &ask(NOTE, &seen)).unwrap_err();
        assert_eq!(again.code, "changed");
    }

    #[test]
    fn a_file_that_changed_or_cannot_be_replaced_whole_stays_as_it_is() {
        let refused = |home: &Path, path: &str, params: &Value, code: &str| {
            let file = home.join(path.trim_start_matches("~/"));
            let before = std::fs::read(&file).unwrap();
            assert_eq!(call(home, params).unwrap_err().code, code, "{path}");
            assert!(std::fs::read(&file).unwrap() == before);
        };
        let (_tmp, home, file) = with_note();
        let seen = look_at(&home, NOTE).unwrap();

        let mut other = ask(NOTE, &seen);
        other["id"] = json!("x");
        refused(&home, NOTE, &other, "changed");
        let mut name = ask(NOTE, &seen);
        name["item"] = json!("acme] or so");
        refused(&home, NOTE, &name, "invalid_params");

        std::fs::hard_link(&file, home.join("Documents/twin.md")).unwrap();
        refused(&home, NOTE, &ask(NOTE, &seen), "not_changed");
        std::fs::remove_file(home.join("Documents/twin.md")).unwrap();

        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o444)).unwrap();
        refused(&home, NOTE, &ask(NOTE, &seen), "not_changed");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();

        std::fs::write(home.join("Documents/app.yaml"), note()).unwrap();
        let yaml = "~/Documents/app.yaml";
        let seen_yaml = look_at(&home, yaml).unwrap();
        refused(&home, yaml, &ask(yaml, &seen_yaml), "not_a_note");

        std::fs::write(&file, note() + "one more line\n").unwrap();
        refused(&home, NOTE, &ask(NOTE, &seen), "changed");
    }
}
