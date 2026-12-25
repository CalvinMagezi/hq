//! `host.credential_look` and `host.credential_take`: a login or key that stands in one of the owner's
//! files, on its way to the Lockbox.
//!
//! A look reads one file and answers with where a credential stands and a masked line, never a value
//! (`hq_core::credential_finder`). A take gives HQ one value, by an id from a look of exactly these
//! bytes: a file that changed since gives nothing. HQ asks for it only on the owner's signed yes to
//! that item (`hq_tools::lockbox::door::from_file`). Neither changes the file.
//!
//! The file is an ordinary one under the owner's home. Hidden places and `Library` hold what programs
//! use themselves (`.env`, `.ssh`, `.aws`), so they are refused, and so is a link in the file's place.

use std::fs::File;
use std::io::{ErrorKind, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};

use hq_core::credential_finder as finder;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::proto::ErrorBody;

/// Notes with logins in them are small. This is also what the finder reads in well under a second.
const MAX_BYTES: u64 = 1024 * 1024;
/// Findings one look says; the reply is one line on the control socket.
const MAX_FINDINGS: usize = 200;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LookParams {
    path: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TakeParams {
    path: String,
    /// SHA-256 of the file the look read.
    sha256: String,
    id: String,
}

fn err(code: &str, message: impl Into<String>) -> ErrorBody {
    ErrorBody {
        code: code.into(),
        message: message.into(),
    }
}

/// The two calls. The server has already refused them on a locked-down host.
pub(crate) fn call(method: &str, params: &Value) -> Result<Value, ErrorBody> {
    let home = crate::workspace::home_dir()
        .ok_or_else(|| err("not_found", "this user has no home folder"))?;
    call_in(&home, method, params)
}

fn call_in(home: &Path, method: &str, params: &Value) -> Result<Value, ErrorBody> {
    fn parse<T: serde::de::DeserializeOwned>(params: &Value) -> Result<T, ErrorBody> {
        serde_json::from_value(params.clone()).map_err(|e| err("invalid_params", e.to_string()))
    }
    match method {
        "host.credential_look" => look(home, &parse::<LookParams>(params)?),
        "host.credential_take" => take(home, &parse::<TakeParams>(params)?),
        other => Err(err("unknown_method", format!("unknown method {other}"))),
    }
}

/// The real place of `path`, once its folders' links are followed. Its own name is not followed.
fn place(home: &Path, path: &str) -> Result<PathBuf, ErrorBody> {
    let full = match path.strip_prefix("~/") {
        Some(rest) => home.join(rest),
        None => PathBuf::from(path),
    };
    let steps_up = full.components().any(|c| matches!(c, Component::ParentDir));
    let named = full.parent().zip(full.file_name());
    let (Some((folder, name)), true) = (
        named,
        full.is_absolute() && !steps_up && !path.chars().any(char::is_control),
    ) else {
        return Err(err(
            "invalid_path",
            "the path is a full path on this computer, or starts with ~/, with no .. in it",
        ));
    };
    let gone = |_| err("not_found", "there is no such folder on this computer");
    let real = folder.canonicalize().map_err(gone)?.join(name);
    allowed(home, &real)?;
    Ok(real)
}

/// Whether the real place `path` is one files are read from.
fn allowed(home: &Path, path: &Path) -> Result<(), ErrorBody> {
    let elsewhere = || err("not_here", "only files in the owner's home folder are read");
    let home = home.canonicalize().map_err(|_| elsewhere())?;
    let inside = path.strip_prefix(&home).map_err(|_| elsewhere())?;
    let parts: Vec<String> = inside
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    // A Mac's disk reads `library` as `Library`.
    let library = parts
        .first()
        .is_some_and(|p| p.eq_ignore_ascii_case("Library"));
    if library || parts.iter().any(|p| p.starts_with('.')) {
        return Err(err(
            "not_here",
            "hidden places and Library hold what programs use themselves, so nothing is moved from there",
        ));
    }
    Ok(())
}

/// Where an open file really is, from the system and not from the path that opened it.
#[cfg(target_vendor = "apple")]
fn opened_at(file: &File) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    let path = rustix::fs::getpath(file).ok()?;
    Some(PathBuf::from(std::ffi::OsString::from_vec(
        path.into_bytes(),
    )))
}

#[cfg(not(target_vendor = "apple"))]
fn opened_at(file: &File) -> Option<PathBuf> {
    use std::os::fd::AsRawFd;
    std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd())).ok()
}

/// The file's text and its SHA-256, both from one open handle.
fn text_of(home: &Path, path: &Path) -> Result<(String, String), ErrorBody> {
    let not_a_file = || {
        err(
            "not_a_file",
            "that is not an ordinary file, or it is a link",
        )
    };
    // Without waiting, so a pipe in the file's place cannot hang the host.
    let flags = rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK;
    let file = File::options()
        .read(true)
        .custom_flags(flags.bits() as i32)
        .open(path)
        .map_err(|e| match e.kind() {
            ErrorKind::NotFound => err("not_found", "there is no such file on this computer"),
            ErrorKind::PermissionDenied => err(
                "not_allowed",
                "the hq program on this computer may not open it (its own file permissions, or a macOS privacy setting)",
            ),
            _ => not_a_file(),
        })?;
    let meta = file.metadata().map_err(|_| not_a_file())?;
    if !meta.is_file() {
        return Err(not_a_file());
    }
    // A folder on the way may have become a link between the check and the opening.
    allowed(home, &opened_at(&file).ok_or_else(not_a_file)?)?;
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| err("io", "the file could not be read"))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(err(
            "too_large",
            format!("only files up to {MAX_BYTES} bytes are read"),
        ));
    }
    let sha256 = hex::encode(Sha256::digest(&bytes));
    let text = String::from_utf8(bytes).map_err(|_| err("not_text", "that file is not text"))?;
    Ok((text, sha256))
}

fn look(home: &Path, p: &LookParams) -> Result<Value, ErrorBody> {
    let path = place(home, &p.path)?;
    let (text, sha256) = text_of(home, &path)?;
    let mut findings = finder::look(&text);
    let left_out = findings.len().saturating_sub(MAX_FINDINGS);
    findings.truncate(MAX_FINDINGS);
    Ok(json!({
        "path": path.to_string_lossy(),
        "sha256": sha256,
        "findings": findings,
        "accounts": finder::accounts(&text),
        "left_out": left_out,
    }))
}

fn take(home: &Path, p: &TakeParams) -> Result<Value, ErrorBody> {
    let changed = || {
        err(
            "changed",
            "the file is not what it was at the look; look again",
        )
    };
    let (text, sha256) = text_of(home, &place(home, &p.path)?)?;
    if sha256 != p.sha256 {
        return Err(changed());
    }
    let taken = finder::take(&text, &p.id).ok_or_else(changed)?;
    Ok(json!({ "value": taken.value }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn planted() -> String {
        ["acme", "-0123"].concat()
    }

    fn home() -> (tempfile::TempDir, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        std::fs::create_dir_all(home.join("Documents")).unwrap();
        (tmp, home)
    }

    fn note() -> String {
        format!(
            "# acme\nShared password: {}\n- alice@example.com\n- bob@example.com\n",
            planted()
        )
    }

    fn look_at(home: &Path, path: &str) -> Result<Value, ErrorBody> {
        call_in(home, "host.credential_look", &json!({ "path": path }))
    }

    fn take_from(home: &Path, path: &str, seen: &Value) -> Result<Value, ErrorBody> {
        let id = &seen["findings"][0]["id"];
        call_in(
            home,
            "host.credential_take",
            &json!({ "path": path, "sha256": seen["sha256"], "id": id }),
        )
    }

    #[test]
    fn a_look_shows_no_value_and_a_take_gives_exactly_it() {
        let (_tmp, home) = home();
        let file = home.join("Documents/notes.md");
        std::fs::write(&file, note()).unwrap();
        let seen = look_at(&home, "~/Documents/notes.md").unwrap();
        assert!(!seen.to_string().contains(&planted()));
        assert_eq!(
            seen["findings"][0]["accounts"][1]["name"],
            "bob@example.com"
        );
        assert_eq!(seen["accounts"].as_array().unwrap().len(), 2);
        let full = file.to_str().unwrap();
        assert_eq!(take_from(&home, full, &seen).unwrap()["value"], planted());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), note());
    }

    #[test]
    fn a_file_that_changed_gives_nothing_and_the_refusal_names_no_value() {
        let (_tmp, home) = home();
        let file = home.join("Documents/notes.md");
        std::fs::write(&file, note()).unwrap();
        let seen = look_at(&home, "~/Documents/notes.md").unwrap();
        std::fs::write(&file, note() + "\n").unwrap();
        let e = take_from(&home, "~/Documents/notes.md", &seen).unwrap_err();
        assert_eq!(e.code, "changed");
        assert!(!e.message.contains(&planted()));
        let made_up = json!({ "path": "~/Documents/notes.md", "id": "x",
            "sha256": look_at(&home, "~/Documents/notes.md").unwrap()["sha256"] });
        let e = call_in(&home, "host.credential_take", &made_up).unwrap_err();
        assert_eq!(e.code, "changed");
    }

    #[test]
    fn links_hidden_places_and_anything_outside_the_home_are_refused() {
        let (tmp, home) = home();
        let outside = tmp.path().join("outside.md");
        std::fs::write(&outside, note()).unwrap();
        for hidden in [".ssh", "Documents/.keys", "Library"] {
            std::fs::create_dir_all(home.join(hidden)).unwrap();
            std::fs::write(home.join(hidden).join("notes.md"), note()).unwrap();
        }
        std::fs::write(home.join("Documents/.env"), note()).unwrap();
        std::os::unix::fs::symlink(&outside, home.join("Documents/link.md")).unwrap();
        std::os::unix::fs::symlink(home.join(".ssh"), home.join("Documents/keys")).unwrap();
        for (path, code) in [
            (outside.to_str().unwrap(), "not_here"),
            ("~/.ssh/notes.md", "not_here"),
            ("~/Documents/.keys/notes.md", "not_here"),
            ("~/Documents/.env", "not_here"),
            ("~/Library/notes.md", "not_here"),
            (
                "~/library/notes.md",
                if cfg!(target_os = "macos") {
                    "not_here"
                } else {
                    "not_found"
                },
            ),
            ("~/Documents/keys/notes.md", "not_here"),
            ("~/Documents/link.md", "not_a_file"),
            ("~/Documents", "not_a_file"),
            ("~/Documents/none.md", "not_found"),
            ("~/Documents/../.ssh/notes.md", "invalid_path"),
            ("notes.md", "invalid_path"),
        ] {
            assert_eq!(look_at(&home, path).unwrap_err().code, code, "{path}");
        }
    }

    #[test]
    fn a_folder_that_became_a_link_after_the_check_gives_nothing() {
        let (_tmp, home) = home();
        std::fs::create_dir_all(home.join(".keys")).unwrap();
        std::fs::write(home.join(".keys/notes.md"), note()).unwrap();
        std::fs::write(home.join("Documents/notes.md"), note()).unwrap();
        let checked = place(&home, "~/Documents/notes.md").unwrap();
        std::fs::remove_dir_all(home.join("Documents")).unwrap();
        std::os::unix::fs::symlink(home.join(".keys"), home.join("Documents")).unwrap();
        assert_eq!(text_of(&home, &checked).unwrap_err().code, "not_here");
    }

    #[test]
    fn a_pipe_and_a_file_too_large_or_not_text_are_refused_at_once() {
        let (_tmp, home) = home();
        let pipe = home.join("Documents/pipe");
        let made = std::process::Command::new("mkfifo").arg(&pipe).status();
        assert!(made.unwrap().success());
        std::fs::write(home.join("Documents/big"), "a".repeat(1024 * 1024 + 1)).unwrap();
        std::fs::write(home.join("Documents/raw"), [0xff, 0xfe]).unwrap();
        for (name, code) in [
            ("pipe", "not_a_file"),
            ("big", "too_large"),
            ("raw", "not_text"),
        ] {
            let e = look_at(&home, &format!("~/Documents/{name}")).unwrap_err();
            assert_eq!(e.code, code, "{name}");
        }
    }
}
