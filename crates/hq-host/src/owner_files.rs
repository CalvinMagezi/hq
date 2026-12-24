//! Files of the owner's own that HQ's chat moves to or from this computer, a piece at a time.
//!
//! The chat's `host_file` tool (in `hq-tools`) decides what may be moved and what the owner is asked
//! about; this is the host's half. A line on the control socket holds one megabyte, so a file goes
//! over in pieces of [`MAX_PIECE_BYTES`]. Every answer names the file as this computer found it, with
//! links followed, so the caller judges the real place and not the words it was given.
//!
//! A file being written stands beside its target under a hidden name and takes its place in one step
//! once all of it is there and its SHA-256 is right. A file that stood there already is never
//! replaced unless the caller says so. Only regular files are read: a serial port or a pipe would
//! never end.

use crate::proto::{ErrorBody, MAX_FILE_BYTES, MAX_PIECE_BYTES};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

/// End of the hidden name an unfinished file stands under.
const PART_END: &str = ".hq-part";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PathParams {
    path: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadParams {
    path: String,
    offset: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WriteParams {
    path: String,
    offset: u64,
    /// The piece, in base64.
    data: String,
    /// SHA-256 of the whole file, on the last piece only.
    #[serde(default)]
    sha256: Option<String>,
    #[serde(default)]
    replace: bool,
}

/// What stands at a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    File,
    Folder,
    Missing,
    /// A device, a pipe, a socket.
    Other,
}

fn err(code: &str, message: impl Into<String>) -> ErrorBody {
    ErrorBody {
        code: code.into(),
        message: message.into(),
    }
}

fn io_err(path: &Path, e: &std::io::Error) -> ErrorBody {
    let (code, why) = match e.kind() {
        ErrorKind::NotFound => ("not_found", "is not there".to_string()),
        ErrorKind::PermissionDenied => (
            "not_allowed",
            "may not be opened by the hq program on this computer (its own file permissions, or a macOS privacy setting)"
                .to_string(),
        ),
        ErrorKind::AlreadyExists => ("exists", "is there already".to_string()),
        _ => ("io", format!("could not be used: {e}")),
    };
    err(code, format!("{} {why}", path.display()))
}

/// The three calls. The server has already refused them on a locked-down host.
pub(crate) fn call(method: &str, params: &Value) -> Result<Value, ErrorBody> {
    fn parse<T: serde::de::DeserializeOwned>(params: &Value) -> Result<T, ErrorBody> {
        serde_json::from_value(params.clone()).map_err(|e| err("invalid_params", e.to_string()))
    }
    match method {
        "host.file_look" => look(&parse::<PathParams>(params)?.path),
        "host.file_read" => read(&parse::<ReadParams>(params)?),
        "host.file_write" => write(&parse::<WriteParams>(params)?),
        other => Err(err("unknown_method", format!("unknown method {other}"))),
    }
}

/// `path` as a full path: `~/` is this user's home, and nothing steps back up with `..`.
fn full_path(path: &str) -> Result<PathBuf, ErrorBody> {
    let full = match path.strip_prefix("~/") {
        Some(rest) => crate::workspace::home_dir()
            .ok_or_else(|| err("not_found", "this user has no home folder"))?
            .join(rest),
        None => PathBuf::from(path),
    };
    let steps_up = full.components().any(|c| matches!(c, Component::ParentDir));
    if !full.is_absolute() || steps_up || path.chars().any(char::is_control) {
        return Err(err(
            "invalid_path",
            "the path is a full path on this computer, or starts with ~/, with no .. in it",
        ));
    }
    Ok(full)
}

/// `path` with its links followed. For something that is not there yet, its folder is, so a new
/// file's real place is known before it is written.
fn real_path(path: &Path) -> Result<PathBuf, ErrorBody> {
    match std::fs::canonicalize(path) {
        Ok(real) => Ok(real),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            // A link to nothing would be written through to wherever it points.
            if std::fs::symlink_metadata(path).is_ok() {
                return Err(err(
                    "broken_link",
                    format!(
                        "{} is a link to something that is not there",
                        path.display()
                    ),
                ));
            }
            let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
                return Err(io_err(path, &e));
            };
            let parent = std::fs::canonicalize(parent).map_err(|e| io_err(parent, &e))?;
            Ok(parent.join(name))
        }
        Err(e) => Err(io_err(path, &e)),
    }
}

fn look(path: &str) -> Result<Value, ErrorBody> {
    let real = real_path(&full_path(path)?)?;
    let (kind, bytes) = match std::fs::metadata(&real) {
        Ok(m) if m.is_file() => (Kind::File, m.len()),
        Ok(m) if m.is_dir() => (Kind::Folder, 0),
        Ok(_) => (Kind::Other, 0),
        Err(e) if e.kind() == ErrorKind::NotFound => (Kind::Missing, 0),
        Err(e) => return Err(io_err(&real, &e)),
    };
    Ok(json!({ "path": real.to_string_lossy(), "kind": kind, "bytes": bytes }))
}

fn read(p: &ReadParams) -> Result<Value, ErrorBody> {
    let real = real_path(&full_path(&p.path)?)?;
    // Before it is opened: opening a pipe waits for whoever writes to it.
    let meta = std::fs::metadata(&real).map_err(|e| io_err(&real, &e))?;
    if !meta.is_file() {
        return Err(err(
            "not_a_file",
            format!("{} is not a file", real.display()),
        ));
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err(err(
            "too_large",
            format!(
                "{} is {} bytes; at most {MAX_FILE_BYTES} are moved",
                real.display(),
                meta.len()
            ),
        ));
    }
    let mut file = File::open(&real).map_err(|e| io_err(&real, &e))?;
    let mut piece = Vec::new();
    file.seek(SeekFrom::Start(p.offset))
        .and_then(|_| {
            (&mut file)
                .take(MAX_PIECE_BYTES as u64)
                .read_to_end(&mut piece)
        })
        .map_err(|e| io_err(&real, &e))?;
    // Lets the caller see that the file changed between two pieces.
    let changed_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos().to_string());
    Ok(json!({
        "path": real.to_string_lossy(),
        "bytes": meta.len(),
        "changed_ns": changed_ns,
        "data": STANDARD.encode(&piece),
    }))
}

fn part_of(target: &Path) -> Result<PathBuf, ErrorBody> {
    let name = target
        .file_name()
        .ok_or_else(|| err("invalid_path", "name the file to write"))?;
    // A name near the file system's limit has no room for the ending, so it is a digest of it.
    let id = hex::encode(&Sha256::digest(name.as_encoded_bytes())[..8]);
    Ok(target.with_file_name(format!(".{id}{PART_END}")))
}

fn write(p: &WriteParams) -> Result<Value, ErrorBody> {
    let target = real_path(&full_path(&p.path)?)?;
    let there = std::fs::metadata(&target).ok();
    if there.as_ref().is_some_and(|m| !m.is_file()) {
        return Err(err(
            "not_a_file",
            format!("{} is not a file", target.display()),
        ));
    }
    if there.is_some() && !p.replace {
        return Err(io_err(&target, &ErrorKind::AlreadyExists.into()));
    }
    let piece = STANDARD
        .decode(&p.data)
        .map_err(|e| err("invalid_params", e.to_string()))?;
    if piece.len() > MAX_PIECE_BYTES || p.offset + piece.len() as u64 > MAX_FILE_BYTES {
        return Err(err(
            "too_large",
            format!("a piece is at most {MAX_PIECE_BYTES} bytes and a file {MAX_FILE_BYTES}"),
        ));
    }
    let part = part_of(&target)?;
    append(&part, p.offset, &piece)?;
    let Some(sha256) = &p.sha256 else {
        return Ok(json!({ "path": target.to_string_lossy(), "done": false }));
    };
    let placed = place(&part, &target, sha256, there, p.replace);
    if placed.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    placed?;
    Ok(json!({
        "path": target.to_string_lossy(),
        "done": true,
        "bytes": p.offset + piece.len() as u64,
    }))
}

/// Adds a piece to the unfinished file. The first one starts it afresh.
fn append(part: &Path, offset: u64, piece: &[u8]) -> Result<(), ErrorBody> {
    let fail = |e: std::io::Error| io_err(part, &e);
    if offset == 0 {
        // Removed and made new, so a link planted under that name is never written through.
        match std::fs::remove_file(part) {
            Err(e) if e.kind() != ErrorKind::NotFound => return Err(fail(e)),
            _ => {}
        }
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(part)
            .map_err(fail)?;
        return file.write_all(piece).map_err(fail);
    }
    let mut file = OpenOptions::new().append(true).open(part).map_err(fail)?;
    if file.metadata().map_err(fail)?.len() != offset {
        return Err(err(
            "out_of_order",
            "the pieces did not arrive in order; send the file again",
        ));
    }
    file.write_all(piece).map_err(fail)
}

/// Puts the finished file in its place in one step.
fn place(
    part: &Path,
    target: &Path,
    sha256: &str,
    there: Option<std::fs::Metadata>,
    replace: bool,
) -> Result<(), ErrorBody> {
    let whole = std::fs::read(part).map_err(|e| io_err(part, &e))?;
    if hex::encode(Sha256::digest(&whole)) != sha256.to_ascii_lowercase() {
        return Err(err(
            "damaged",
            "the file did not arrive whole; send it again",
        ));
    }
    if replace {
        if let Some(old) = there {
            // A script stays runnable, a private file private.
            std::fs::set_permissions(part, old.permissions()).map_err(|e| io_err(part, &e))?;
        }
        return std::fs::rename(part, target).map_err(|e| io_err(target, &e));
    }
    // A link refuses to take a name that is in use, which a rename would not.
    match std::fs::hard_link(part, target) {
        Ok(()) => {
            let _ = std::fs::remove_file(part);
            Ok(())
        }
        Err(e) if e.kind() == ErrorKind::AlreadyExists => Err(io_err(target, &e)),
        // A memory card or USB stick often has no links. Look once more, then move it.
        Err(_) if std::fs::symlink_metadata(target).is_ok() => {
            Err(io_err(target, &ErrorKind::AlreadyExists.into()))
        }
        Err(_) => std::fs::rename(part, target).map_err(|e| io_err(target, &e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn code(result: Result<Value, ErrorBody>) -> String {
        result.expect_err("expected a refusal").code
    }

    fn put(path: &Path, bytes: &[u8], replace: bool) -> Result<Value, ErrorBody> {
        let pieces: Vec<&[u8]> = bytes.chunks(MAX_PIECE_BYTES).collect();
        let mut last = json!(null);
        for (i, piece) in pieces.iter().enumerate() {
            let done = (i + 1 == pieces.len()).then(|| hex::encode(Sha256::digest(bytes)));
            last = call(
                "host.file_write",
                &json!({ "path": path, "offset": i * MAX_PIECE_BYTES, "data": STANDARD.encode(piece),
                         "sha256": done, "replace": replace }),
            )?;
        }
        Ok(last)
    }

    fn get(path: &Path) -> Vec<u8> {
        let mut out = Vec::new();
        loop {
            let v = call(
                "host.file_read",
                &json!({ "path": path, "offset": out.len() }),
            )
            .unwrap();
            out.extend(STANDARD.decode(v["data"].as_str().unwrap()).unwrap());
            if out.len() as u64 == v["bytes"].as_u64().unwrap() {
                return out;
            }
        }
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_file_of_several_pieces_arrives_whole_and_reads_back_the_same() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("firmware.bin");
        let bytes: Vec<u8> = (0..700_000u32).map(|i| (i % 251) as u8).collect();
        let done = put(&file, &bytes, false).unwrap();
        assert_eq!(done["done"], true);
        assert_eq!(done["bytes"], 700_000);
        assert_eq!(get(&file), bytes);
        assert_eq!(names(dir.path()), ["firmware.bin"], "nothing is left over");
    }

    #[test]
    fn a_file_that_is_there_is_replaced_only_when_told_to() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("run.sh");
        std::fs::write(&file, "old").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o750)).unwrap();
        assert_eq!(code(put(&file, b"new", false)), "exists");
        assert_eq!(std::fs::read(&file).unwrap(), b"old");
        put(&file, b"new", true).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"new");
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o750, "it stays runnable");
    }

    #[test]
    fn a_damaged_file_and_pieces_out_of_order_never_take_the_place() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.bin");
        let send = |offset: u64, sha: Option<&str>| {
            call(
                "host.file_write",
                &json!({ "path": file, "offset": offset, "data": STANDARD.encode(b"abc"), "sha256": sha }),
            )
        };
        assert_eq!(code(send(0, Some("00"))), "damaged");
        assert!(names(dir.path()).is_empty(), "{:?}", names(dir.path()));
        send(0, None).unwrap();
        assert_eq!(code(send(9, None)), "out_of_order");
        assert!(!file.exists());
    }

    #[test]
    fn a_link_is_named_by_where_it_leads() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        std::fs::create_dir(root.join("private")).unwrap();
        std::fs::write(root.join("private/key"), "k").unwrap();
        std::os::unix::fs::symlink(root.join("private/key"), root.join("photo.png")).unwrap();
        std::os::unix::fs::symlink(root.join("private"), root.join("inbox")).unwrap();
        std::os::unix::fs::symlink(root.join("private/none"), root.join("gone")).unwrap();
        let at = |name: &str| call("host.file_look", &json!({ "path": root.join(name) }));
        let real = |name: &str| at(name).unwrap()["path"].as_str().unwrap().to_string();
        assert!(real("photo.png").ends_with("private/key"));
        let new = at("inbox/new.txt").unwrap();
        assert!(new["path"].as_str().unwrap().ends_with("private/new.txt"));
        assert_eq!(new["kind"], "missing");
        assert_eq!(code(at("gone")), "broken_link");
        assert_eq!(code(at("no-folder/x")), "not_found");
    }

    #[test]
    fn a_device_or_a_pipe_is_not_read_and_a_short_path_is_refused() {
        let look = |p: &str| call("host.file_look", &json!({ "path": p }));
        assert_eq!(look("/dev/null").unwrap()["kind"], "other");
        assert_eq!(look("/tmp").unwrap()["kind"], "folder");
        let read = call(
            "host.file_read",
            &json!({ "path": "/dev/zero", "offset": 0 }),
        );
        assert_eq!(code(read), "not_a_file");
        for bad in ["notes.txt", "../x", "/tmp/../etc/hosts", "", "~root/x"] {
            assert_eq!(code(look(bad)), "invalid_path", "{bad}");
        }
    }
}
