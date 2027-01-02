//! `send`: a file or folder from one of the owner's computers to another. Nothing passes through
//! the vault or the chat.
//!
//! A folder travels as one compressed archive, so it costs a handful of round trips however many
//! files it holds. Only ordinary files go: the list is made first, each file is judged by the same
//! rules as a `get`, and what holds keys or logins stays behind. A folder is only ever made new at
//! the other end, never merged into one that is there.

use anyhow::{Context, Result, bail};
use hq_host::MAX_FILE_BYTES;
use serde_json::{Value, json};

use super::{Place, fetch, last_of, look, rules, target, write_pieces};
use crate::agent_host::{ExecAsk, ExecOutcome, ExecWall, Host};
use rules::{dest_path_of, path_of, private_place, replaces};

/// A folder with more files than this is better moved as a repository or an archive of the
/// owner's own.
const MAX_FILES: usize = 5_000;
/// Lines of the file list read at a time: the host cuts a command's output at 64 KB.
const PAGE: usize = 300;
const PACK_SECS: u64 = 600;
/// Names the other end is told were left behind, at most.
const SAID_LEFT_OUT: usize = 20;

/// Folders a build or a package manager makes again, and `.git`, which holds logins in its
/// settings. None of them travels.
const REBUILT: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    ".gradle",
    "__pycache__",
    ".venv",
    "venv",
];

fn run(host: &Host, cwd: &str, argv: &[&str], secs: u64) -> Result<ExecOutcome> {
    let done = host
        .exec(&ExecAsk {
            argv: argv.iter().map(|a| a.to_string()).collect(),
            cwd: cwd.to_string(),
            timeout_secs: Some(secs),
            wall: Some(ExecWall::Closed),
        })
        .map_err(|e| anyhow::anyhow!("{} did not run {}: {e}", host.name(), argv[0]))?;
    if done.timed_out {
        bail!(
            "{} was still at it after {} minutes",
            host.name(),
            secs / 60
        );
    }
    if done.exit_code != Some(0) {
        let why = done
            .stderr
            .lines()
            .rfind(|l| !l.trim().is_empty())
            .unwrap_or("no reason given");
        bail!("{} could not do it: {why}", host.name());
    }
    Ok(done)
}

/// A scratch file on `host`, removed when this is dropped.
struct Scratch<'a> {
    host: &'a Host,
    path: String,
}

impl<'a> Scratch<'a> {
    fn new(host: &'a Host) -> Result<Self> {
        let made = run(host, "/", &["mktemp"], 30)?;
        let path = made.stdout.trim().to_string();
        if !path.starts_with('/') {
            bail!("{} gave no scratch file", host.name());
        }
        // The real place of it: the host answers with links followed (`/tmp` on a Mac).
        let path = look(host, &path)?.path;
        Ok(Self { host, path })
    }
}

impl Drop for Scratch<'_> {
    fn drop(&mut self) {
        // Best effort: a scratch file left behind is in the computer's own temporary folder.
        let _ = run(self.host, "/", &["rm", "-f", &self.path], 30);
    }
}

/// The files under `folder`, as `./a/b`, leaving out what [`REBUILT`] names.
fn list(host: &Host, folder: &str) -> Result<Vec<String>> {
    let pruned: Vec<String> = REBUILT.iter().map(|n| format!("-name {n}")).collect();
    let script = format!(
        "find . -type d \\( {} \\) -prune -o -type f -print | LC_ALL=C sort | sed -n \"$1,$2p\"",
        pruned.join(" -o ")
    );
    let mut files: Vec<String> = Vec::new();
    loop {
        let from = (files.len() + 1).to_string();
        let to = (files.len() + PAGE).to_string();
        let done = run(host, folder, &["sh", "-c", &script, "sh", &from, &to], 60)?;
        if done.truncated {
            bail!("the file names in {folder} are too long to list: pack it into one file first");
        }
        let page: Vec<String> = done.stdout.lines().map(str::to_string).collect();
        let last = page.len() < PAGE;
        files.extend(page);
        if files.len() > MAX_FILES {
            bail!(
                "{folder} holds more than {MAX_FILES} files: send a folder inside it, or pack it first"
            );
        }
        if last {
            return Ok(files);
        }
    }
}

fn too_large(what: &str, bytes: u64) -> String {
    format!(
        "{what} is {} MB; at most {} MB are moved",
        bytes >> 20,
        MAX_FILE_BYTES >> 20
    )
}

/// [`look`], for a place that may stand under folders that are not there yet.
fn look_ahead(host: &Host, path: &str) -> Result<Place> {
    let Err(e) = look(host, path) else {
        return look(host, path);
    };
    let Some((parent, name)) = path.trim_end_matches('/').rsplit_once('/') else {
        return Err(e);
    };
    let parent = if parent.is_empty() { "/" } else { parent };
    let above = look_ahead(host, parent)?;
    if !matches!(above.kind.as_str(), "folder" | "missing") {
        return Err(e);
    }
    Ok(Place {
        path: format!("{}/{name}", above.path.trim_end_matches('/')),
        kind: "missing".into(),
        bytes: 0,
    })
}

/// Where it lands: nothing may stand there but, with `replace`, the file a file replaces.
fn landing(to: &Host, args: &Value, name: &str, folder: bool) -> Result<Place> {
    let place = target(to, args, &dest_path_of(args), name, look_ahead)?;
    match place.kind.as_str() {
        "missing" => Ok(place),
        "file" if !folder && replaces(args) => Ok(place),
        "file" if !folder => bail!(
            "Nothing was written: {} is there already. Use another name, or pass replace true, which asks the owner.",
            place.path
        ),
        _ => bail!(
            "Nothing was written: {} is there already, and HQ never merges into a folder. Name one that does not exist.",
            place.path
        ),
    }
}

/// Makes the folder a new file stands in, where it is not there.
fn make_parent(to: &Host, path: &str) -> Result<()> {
    let parent = path.rsplit_once('/').map_or("/", |(p, _)| p);
    if !parent.is_empty() {
        run(to, "/", &["mkdir", "-p", "--", parent], 30)?;
    }
    Ok(())
}

fn send_file(from: &Host, to: &Host, source: &Place, dest: &Place, args: &Value) -> Result<Value> {
    if source.bytes > MAX_FILE_BYTES {
        bail!(too_large(&source.path, source.bytes));
    }
    let bytes = fetch(from, source)?;
    make_parent(to, &dest.path)?;
    write_pieces(to, &dest.path, &bytes, replaces(args))?;
    Ok(json!({
        "ok": true,
        "from": from.name(),
        "to": to.name(),
        "path": source.path,
        "to_path": dest.path,
        "bytes": bytes.len(),
        "replaced": dest.kind == "file",
        "note": "The whole file is there: the computer checked it against its SHA-256. The one it came from is unchanged.",
    }))
}

fn send_folder(
    from: &Host,
    to: &Host,
    source: &Place,
    dest: &Place,
    any_file: bool,
) -> Result<Value> {
    let root = source.path.trim_end_matches('/');
    let (mut files, mut left_out) = (Vec::new(), Vec::new());
    for file in list(from, root)? {
        let relative = file.strip_prefix("./").unwrap_or(&file).to_string();
        if !any_file && private_place(&format!("{root}/{relative}")).is_some() {
            left_out.push(relative);
        } else {
            files.push(file);
        }
    }
    if files.is_empty() {
        bail!("there is no file in {root} that can be sent");
    }

    let names = Scratch::new(from)?;
    let mut listed: Vec<u8> = Vec::new();
    for file in &files {
        listed.extend_from_slice(file.as_bytes());
        listed.push(0);
    }
    write_pieces(from, &names.path, &listed, true)?;
    let packed = Scratch::new(from)?;
    run(
        from,
        root,
        &["tar", "--null", "-czf", &packed.path, "-T", &names.path],
        PACK_SECS,
    )
    .context("the folder could not be packed")?;
    let archive = look(from, &packed.path)?;
    if archive.bytes > MAX_FILE_BYTES {
        bail!(too_large(&format!("{root}, packed,"), archive.bytes));
    }
    let bytes = fetch(from, &archive)?;

    let arrived = Scratch::new(to)?;
    write_pieces(to, &arrived.path, &bytes, true)?;
    make_parent(to, &dest.path)?;
    // `mkdir` fails on a folder that appeared meanwhile, so nothing is ever merged into one.
    run(to, "/", &["mkdir", "--", &dest.path], 30)?;
    run(to, &dest.path, &["tar", "-xzf", &arrived.path], PACK_SECS)
        .with_context(|| format!("{} was made but not filled", dest.path))?;

    let kept_back = left_out.len();
    left_out.truncate(SAID_LEFT_OUT);
    Ok(json!({
        "ok": true,
        "from": from.name(),
        "to": to.name(),
        "path": source.path,
        "to_path": dest.path,
        "files": files.len(),
        "packed_bytes": bytes.len(),
        "private_files_left_behind": kept_back,
        "left_behind": left_out,
        "note": format!(
            "The one it came from is unchanged. Links and these folders never travel: {}. A repository's history and unpushed commits are in .git, so move those with git.",
            REBUILT.join(", ")
        ),
    }))
}

pub(super) fn send(from: &Host, to: &Host, args: &Value, any_file: bool) -> Result<Value> {
    let source = look(from, &path_of(args))?;
    // Where a link leads decides, not what it is called.
    if !any_file && let Some(why) = private_place(&source.path) {
        bail!(rules::refuse_private(why));
    }
    let folder = match source.kind.as_str() {
        "file" => false,
        "folder" => true,
        "missing" => bail!("{} is not there on {}", source.path, from.name()),
        _ => bail!("{} is not an ordinary file or folder", source.path),
    };
    let name = last_of(source.path.trim_end_matches('/'));
    if name.is_empty() {
        bail!("name a file or a folder, not the whole disk");
    }
    let dest = landing(to, args, name, folder)?;
    if folder {
        send_folder(from, to, &source, &dest, any_file)
    } else {
        send_file(from, to, &source, &dest, args)
    }
}

#[cfg(all(test, unix))]
#[path = "send_tests.rs"]
mod tests;
