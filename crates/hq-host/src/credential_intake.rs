//! `host.credential_look` and `host.credential_take`: a login or key that stands in one of the owner's
//! files, on its way to the Lockbox.
//!
//! A look reads one file and answers with where a credential stands and a masked line, never a value
//! (`hq_core::credential_finder`). A take gives HQ one value, by an id from a look of exactly these
//! bytes: a file that changed since gives nothing. The ids, and the hash that tells one state of the
//! file from another, are keyed with a secret that never leaves this process, so nobody who hears
//! them can try guesses against them. A restart ends them like a change to the file does. HQ asks for it only on the owner's signed yes to
//! that item (`hq_tools::lockbox::door::from_file`). Neither changes the file: that is
//! `host.credential_clean`, on a yes of its own (`clean`).
//!
//! `host.credential_sweep` goes through whole folders and says only which files hold one (`sweep`).
//!
//! `host.google_client_look` and `host.google_client_take` do the same for one thing in a fixed place
//! (`google`).
//!
//! Which files are read is in `places`. A link in the file's place is refused.

use std::fs::File;
use std::io::{ErrorKind, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Component, Path, PathBuf};
use std::sync::LazyLock;

use hq_core::credential_finder as finder;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::proto::ErrorBody;

mod clean;
mod google;
mod places;
mod sweep;

/// Notes with logins in them are small. This is also what the finder reads in well under a second.
const MAX_BYTES: u64 = 1024 * 1024;
/// Findings one look says; the reply is one line on the control socket.
const MAX_FINDINGS: usize = 200;

static KEY: LazyLock<finder::LookKey> = LazyLock::new(rand::random);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LookParams {
    path: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TakeParams {
    path: String,
    /// What the look called this state of the file: a keyed hash.
    sha256: String,
    id: String,
}

fn err(code: &str, message: impl Into<String>) -> ErrorBody {
    ErrorBody {
        code: code.into(),
        message: message.into(),
    }
}

fn changed() -> ErrorBody {
    err(
        "changed",
        "the file is not what it was at the look; look again",
    )
}

/// The calls. The server has already refused them on a locked-down host.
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
        "host.credential_clean" => clean::clean(home, &parse(params)?),
        "host.credential_sweep" => sweep::sweep(home, &parse(params)?),
        "host.google_client_look" => Ok(google::look(home)),
        "host.google_client_take" => google::take(home, &parse(params)?),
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
    places::allowed(home, &real)?;
    Ok(real)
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

/// One file, all of it from one open handle.
struct Opened {
    file: File,
    /// Where it really is.
    real: PathBuf,
    text: String,
    /// A keyed hash of the text. Its name is from before it was keyed.
    sha256: String,
}

fn read(home: &Path, path: &Path) -> Result<Opened, ErrorBody> {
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
    let real = opened_at(&file).ok_or_else(not_a_file)?;
    places::allowed(home, &real)?;
    let mut bytes = Vec::new();
    (&file)
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| err("io", "the file could not be read"))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(err(
            "too_large",
            format!("only files up to {MAX_BYTES} bytes are read"),
        ));
    }
    let text = String::from_utf8(bytes).map_err(|_| err("not_text", "that file is not text"))?;
    let sha256 = finder::fingerprint(&text, &KEY);
    Ok(Opened {
        file,
        real,
        text,
        sha256,
    })
}

fn look(home: &Path, p: &LookParams) -> Result<Value, ErrorBody> {
    let path = place(home, &p.path)?;
    let Opened { text, sha256, .. } = read(home, &path)?;
    let mut findings = finder::look(&text, &KEY);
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
    let Opened { text, sha256, .. } = read(home, &place(home, &p.path)?)?;
    if sha256 != p.sha256 {
        return Err(changed());
    }
    let taken = finder::take(&text, &p.id, &KEY).ok_or_else(changed)?;
    Ok(json!({ "value": taken.value }))
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn planted() -> String {
        ["acme", "-0123"].concat()
    }

    pub(super) fn home() -> (tempfile::TempDir, PathBuf) {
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

    pub(super) fn look_at(home: &Path, path: &str) -> Result<Value, ErrorBody> {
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
        assert_eq!(read(&home, &checked).err().unwrap().code, "not_here");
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
