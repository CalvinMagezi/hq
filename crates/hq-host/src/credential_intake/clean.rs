//! `host.credential_clean`: a value that is in the Lockbox goes out of the note it stood in, and
//! the item's name stands there instead.
//!
//! HQ calls this only on the owner's signed yes, once it has seen that the Lockbox holds exactly this
//! value (`hq_tools::lockbox::door::from_file`). The new text takes the old one's place in one step, so
//! a crash leaves one or the other whole. No copy of the old file is kept. A value that may not be
//! exactly the password stays: the Lockbox would then hold something else than the owner lost.

use std::fs::File;
use std::io::{Seek, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use hq_core::credential_finder as finder;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{KEY, Opened, changed, err, places, read};
use crate::proto::ErrorBody;

const OWNER_WRITES: u32 = 0o200;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Params {
    path: String,
    /// What the look called this state of the file: a keyed hash.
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

/// A new file beside the one it will replace. Gone again unless it took that place.
struct Beside {
    path: PathBuf,
    kept: bool,
}

impl Drop for Beside {
    fn drop(&mut self) {
        if !self.kept {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// An empty file with the mode, group, access list and tags of `old`. A Mac's own copying brings all of
/// them along.
#[cfg(target_vendor = "apple")]
fn twin(_old: &File, real: &Path, at: &Path) -> std::io::Result<File> {
    std::fs::copy(real, at)?;
    let new = File::options().write(true).open(at)?;
    new.set_len(0)?;
    Ok(new)
}

#[cfg(not(target_vendor = "apple"))]
fn twin(old: &File, _real: &Path, at: &Path) -> std::io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    let new = File::options()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(at)?;
    let meta = old.metadata()?;
    if new.metadata()?.gid() != meta.gid() {
        std::os::unix::fs::fchown(&new, None, Some(meta.gid()))?;
    }
    new.set_permissions(meta.permissions())?;
    copy_tags(old, &new)?;
    Ok(new)
}

/// Extended attributes, an access list among them.
#[cfg(not(target_vendor = "apple"))]
fn copy_tags(old: &File, new: &File) -> std::io::Result<()> {
    use rustix::fs::{XattrFlags, fgetxattr, flistxattr, fsetxattr};
    const MOST: usize = 64 * 1024;
    let mut names = vec![0; MOST];
    let length = match flistxattr(old, &mut names[..]) {
        // A file system without them.
        Err(rustix::io::Errno::NOTSUP) => return Ok(()),
        other => other?,
    };
    let mut value = vec![0; MOST];
    for name in names[..length].split(|b| *b == 0).filter(|n| !n.is_empty()) {
        // The system sets these itself.
        if name.starts_with(b"security.") || name.starts_with(b"trusted.") {
            continue;
        }
        let length = fgetxattr(old, name, &mut value[..])?;
        fsetxattr(new, name, &value[..length], XattrFlags::empty())?;
    }
    Ok(())
}

/// Puts `text` in the file's place. The whole of it is on disk before the file is looked at once more,
/// so there is next to no time in which somebody's edit could be lost.
fn replace(home: &Path, seen: &Opened, sha256: &str, text: &str) -> Result<(), ErrorBody> {
    let unwritten = |_| err("io", "the file could not be written, so it is as it was");
    let folder = seen.real.parent().ok_or_else(changed)?;
    let mut beside = Beside {
        path: folder.join(format!(".hqtmp-{:016x}", rand::random::<u64>())),
        kept: false,
    };
    let mut new = twin(&seen.file, &seen.real, &beside.path).map_err(|_| {
        err(
            "not_changed",
            "HQ cannot give a new file here the same group, access list and tags. Change it by hand",
        )
    })?;
    new.rewind().map_err(unwritten)?;
    new.write_all(text.as_bytes()).map_err(unwritten)?;
    new.sync_all().map_err(unwritten)?;
    // Somebody may have saved the file, or put another in its place, since the first look.
    let now = read(home, &seen.real)?;
    let same_file = |a: &File, b: &File| -> std::io::Result<bool> {
        let (a, b) = (a.metadata()?, b.metadata()?);
        Ok((a.dev(), a.ino()) == (b.dev(), b.ino()))
    };
    if now.sha256 != sha256 || !same_file(&seen.file, &now.file).unwrap_or(false) {
        return Err(changed());
    }
    std::fs::rename(&beside.path, &seen.real).map_err(unwritten)?;
    beside.kept = true;
    if let Err(e) = File::open(folder).and_then(|f| f.sync_all()) {
        eprintln!("hq host: a cleaned file's folder could not be flushed: {e}");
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
    let out = finder::take_out(&seen.text, &p.id, &marker, &KEY).map_err(|why| match why {
        finder::NotTakenOut::Gone => changed(),
        finder::NotTakenOut::Doubtful => err(
            "doubtful",
            "that value may be only part of the password, or hold more than it. Change it by hand",
        ),
    })?;
    replace(home, &seen, &p.sha256, &out.text)?;
    Ok(json!({
        "path": seen.real.to_string_lossy(),
        "lines": out.lines,
        "left": out.left,
    }))
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    use super::super::call_in;
    use super::super::tests::{home, look_at, planted};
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

        std::fs::write(&file, format!("Password: **{}**\n", planted())).unwrap();
        let seen = look_at(&home, NOTE).unwrap();
        refused(&home, NOTE, &ask(NOTE, &seen), "doubtful");
    }

    #[test]
    fn an_edit_made_while_the_new_text_was_written_is_kept() {
        let (_tmp, home, file) = with_note();
        let place = file.canonicalize().unwrap();
        let home = home.canonicalize().unwrap();
        let seen = read(&home, &place).unwrap();
        let edited = note() + "one more line\n";
        std::fs::write(&file, &edited).unwrap();
        let refused = replace(&home, &seen, &seen.sha256, "cleaned").unwrap_err();
        assert_eq!(refused.code, "changed");
        // Another file with the same words, as an editor saves it.
        let seen = read(&home, &place).unwrap();
        std::fs::write(home.join("Documents/new"), &edited).unwrap();
        std::fs::rename(home.join("Documents/new"), &file).unwrap();
        let refused = replace(&home, &seen, &seen.sha256, "cleaned").unwrap_err();
        assert_eq!(refused.code, "changed");
        assert!(std::fs::read_to_string(&file).unwrap() == edited);
        let names = std::fs::read_dir(file.parent().unwrap()).unwrap().count();
        assert_eq!(names, 1, "nothing stays beside it");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_tag_and_a_group_stay_on_the_file() {
        use rustix::fs::{XattrFlags, getxattr, setxattr};
        let (_tmp, home, file) = with_note();
        let tagged = setxattr(&file, "user.color", b"green", XattrFlags::empty()).is_ok();
        // Only root may give a file to a group it is not in.
        let grouped = std::os::unix::fs::chown(&file, None, Some(1234)).is_ok();
        let group = std::fs::metadata(&file).unwrap().gid();
        call(&home, &ask(NOTE, &look_at(&home, NOTE).unwrap())).unwrap();
        assert_eq!(std::fs::metadata(&file).unwrap().gid(), group);
        assert!(!grouped || group == 1234);
        if tagged {
            let mut value = [0; 16];
            let length = getxattr(&file, "user.color", &mut value[..]).unwrap();
            assert_eq!(&value[..length], b"green");
        }
    }
}
