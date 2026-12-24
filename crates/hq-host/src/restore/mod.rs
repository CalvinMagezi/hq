//! Restore points: `host.restore_begin`, `host.restore_seal`, `host.restore_undo` and
//! `host.restore_list`. The way back from a command that changed files.
//!
//! The hub takes a point before it runs a command here and closes it after. `begin` takes a picture
//! of the repository's working tree (every file git does not ignore, as a tree object, made with a
//! private copy of the index so the repository's own index, branch and files are untouched) and
//! keeps it under `refs/hq/restore/<id>`. `seal` takes the second picture and keeps both, with where
//! the branch stood. `undo` compares the two pictures: for each file the command changed it puts the
//! old file back only if the file still is what the command left, and leaves any other. So an undo
//! never reaches work done after the command, and a second undo does nothing.
//!
//! Nothing here runs a command line. A caller's words become a path only to be checked (`guard`),
//! never to be run, and an id is looked up as a ref name made of letters and digits.
//! Every git call goes through `crate::host_git`, so nothing the repository names runs.

mod git;
mod guard;
mod undo;

#[cfg(test)]
mod tests;

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use hq_core::restore_point::{
    Begun, KEEP_DAYS, KEEP_POINTS, Listed, MAX_NAMED, SCHEMA, Sealed, valid_id,
};
use serde_json::{Value, json};

use crate::proto::ErrorBody;

const REF_PREFIX: &str = "refs/hq/restore/";
const DONE_PREFIX: &str = "refs/hq/restore-done/";
/// Commits are made by this name, so no one's own identity or signing is needed.
const IDENTITY: [(&str, &str); 4] = [
    ("GIT_AUTHOR_NAME", "HQ"),
    ("GIT_AUTHOR_EMAIL", "hq@localhost"),
    ("GIT_COMMITTER_NAME", "HQ"),
    ("GIT_COMMITTER_EMAIL", "hq@localhost"),
];

fn error(code: &str, message: impl Into<String>) -> ErrorBody {
    ErrorBody {
        code: code.into(),
        message: message.into(),
    }
}

fn refuse(message: impl Into<String>) -> ErrorBody {
    error("restore_refused", message)
}

/// A repository folder and its top.
pub(super) struct Repo {
    /// The folder the command runs in.
    pub dir: PathBuf,
    /// The repository's top folder.
    pub top: PathBuf,
}

impl Repo {
    fn open(cwd: &str) -> Result<Self, ErrorBody> {
        if !cwd.starts_with('/') || cwd.contains('\0') {
            return Err(error("invalid_params", "cwd is a full path"));
        }
        let dir = std::fs::canonicalize(cwd)
            .map_err(|_| error("cwd_missing", format!("{cwd} is not a folder here")))?;
        let top = git::text(
            &dir,
            &[],
            &["rev-parse", "--path-format=absolute", "--show-toplevel"],
        )
        .and_then(|t| std::fs::canonicalize(t).ok())
        .ok_or_else(|| {
            refuse(format!(
                "{cwd} is not in a git repository, so there is nothing to keep a restore point in"
            ))
        })?;
        Ok(Self { dir, top })
    }
}

/// One picture: the tree, where the branch stood, and what it was called.
struct Picture {
    tree: String,
    head: Option<String>,
    branch: Option<String>,
}

/// Takes a picture with a private copy of the index.
fn picture(repo: &Repo) -> Option<Picture> {
    let scratch = tempfile::tempdir().ok()?;
    let index = scratch.path().join("index");
    // Start from the repository's own index (a copy) so only changed files are read again.
    if let Some(real) = git::text(
        &repo.dir,
        &[],
        &["rev-parse", "--path-format=absolute", "--git-path", "index"],
    ) {
        let _ = std::fs::copy(real, &index);
    }
    let index = index.to_string_lossy().into_owned();
    let env = [("GIT_INDEX_FILE", index.as_str())];
    git::ok(&repo.dir, &env, &["add", "-A"]).then_some(())?;
    let tree = git::text(&repo.dir, &env, &["write-tree"])?;
    Some(Picture {
        tree,
        head: git::text(&repo.dir, &[], &["rev-parse", "-q", "--verify", "HEAD"]),
        branch: git::text(&repo.dir, &[], &["symbolic-ref", "-q", "HEAD"]),
    })
}

fn new_id() -> String {
    static N: AtomicU32 = AtomicU32::new(0);
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    format!(
        "r{ms:x}{:x}{:x}",
        std::process::id() & 0xfff,
        N.fetch_add(1, Ordering::Relaxed) & 0xfff
    )
}

fn commit(
    repo: &Repo,
    tree: &str,
    parent: Option<&str>,
    message: &str,
) -> Result<String, ErrorBody> {
    let mut args = vec!["commit-tree", tree];
    if let Some(p) = parent {
        args.extend(["-p", p]);
    }
    args.extend(["-m", message]);
    git::text(&repo.dir, &IDENTITY, &args)
        .ok_or_else(|| error("restore_failed", "git could not keep the picture"))
}

fn set_ref(repo: &Repo, name: &str, value: &str) -> Result<(), ErrorBody> {
    git::ok(&repo.dir, &[], &["update-ref", name, value])
        .then_some(())
        .ok_or_else(|| error("restore_failed", "git could not keep the restore point"))
}

/// `host.restore_begin`: checks what the command is about to touch, takes the first picture.
pub(crate) fn begin(cwd: &str, paths: &[String]) -> Result<Begun, ErrorBody> {
    let repo = Repo::open(cwd)?;
    guard::paths(&repo.top, &repo.dir, paths).map_err(refuse)?;
    guard::untracked(&repo.dir).map_err(refuse)?;
    let pic = picture(&repo).ok_or_else(|| {
        error(
            "restore_failed",
            "git could not take a picture of the folder",
        )
    })?;
    let id = new_id();
    let opened = format!(
        "hq restore point\n\nschema 1\nstate open\nhead0 {}\nbranch0 {}\n",
        dash(&pic.head),
        dash(&pic.branch)
    );
    let first = commit(&repo, &pic.tree, None, &opened)?;
    set_ref(&repo, &format!("{REF_PREFIX}{id}"), &first)?;
    prune(&repo);
    Ok(Begun { schema: SCHEMA, id })
}

/// What in the folder `cwd` no restore point holds, or why that cannot be said (`guard::not_kept`).
pub(crate) fn not_kept(cwd: &std::path::Path) -> Result<Vec<PathBuf>, String> {
    let repo = Repo::open(&cwd.to_string_lossy()).map_err(|e| e.message)?;
    guard::not_kept(&repo.top, &repo.dir)
}

/// What a sealed point says about itself.
pub(super) struct Meta {
    pub sealed: bool,
    pub command: String,
    pub head0: Option<String>,
    pub head1: Option<String>,
    pub branch0: Option<String>,
    pub branch1: Option<String>,
    pub changed: u32,
}

fn field(v: &str) -> Option<String> {
    (v != "-").then(|| v.to_string())
}

fn parse_meta(message: &str) -> Meta {
    let mut m = Meta {
        sealed: false,
        command: String::new(),
        head0: None,
        head1: None,
        branch0: None,
        branch1: None,
        changed: 0,
    };
    for line in message.lines() {
        let (k, v) = line.split_once(' ').unwrap_or((line, ""));
        match k {
            "state" => m.sealed = v == "sealed",
            "command" => m.command = v.to_string(),
            "head0" => m.head0 = field(v),
            "head1" => m.head1 = field(v),
            "branch0" => m.branch0 = field(v),
            "branch1" => m.branch1 = field(v),
            "changed" => m.changed = v.parse().unwrap_or(0),
            _ => {}
        }
    }
    m
}

fn dash(v: &Option<String>) -> &str {
    v.as_deref().unwrap_or("-")
}

/// A ref's commit and its two trees (`before`, `after`) when it is sealed.
pub(super) struct Point {
    pub commit: String,
    pub meta: Meta,
    pub before: String,
    pub after: String,
}

pub(super) fn point(repo: &Repo, id: &str) -> Result<Point, ErrorBody> {
    if !valid_id(id) {
        return Err(error("invalid_params", "that is not a restore point id"));
    }
    let name = format!("{REF_PREFIX}{id}");
    let Some(commit) = git::text(&repo.dir, &[], &["rev-parse", "-q", "--verify", &name]) else {
        let done = format!("{DONE_PREFIX}{id}");
        let was = git::ok(&repo.dir, &[], &["rev-parse", "-q", "--verify", &done]);
        return Err(error(
            if was {
                "already_undone"
            } else {
                "unknown_point"
            },
            if was {
                "that restore point was already used"
            } else {
                "this computer has no such restore point in that repository (it may have expired)"
            },
        ));
    };
    let message = git::bytes(&repo.dir, &[], &["cat-file", "commit", &commit], 64 * 1024)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let meta = parse_meta(&message);
    if !meta.sealed {
        return Err(refuse(
            "that restore point was never closed (the command may still be running or the host stopped), so it cannot say what changed",
        ));
    }
    let tree = |rev: &str| git::text(&repo.dir, &[], &["rev-parse", "-q", "--verify", rev]);
    let (Some(after), Some(before)) = (
        tree(&format!("{commit}^{{tree}}")),
        tree(&format!("{commit}^^{{tree}}")),
    ) else {
        return Err(error("restore_failed", "the restore point is damaged"));
    };
    Ok(Point {
        commit,
        meta,
        before,
        after,
    })
}

/// `host.restore_seal`: takes the second picture and keeps both. A command that changed nothing
/// leaves no point.
pub(crate) fn seal(cwd: &str, id: &str, command: &str) -> Result<Sealed, ErrorBody> {
    if !valid_id(id) {
        return Err(error("invalid_params", "that is not a restore point id"));
    }
    let repo = Repo::open(cwd)?;
    let name = format!("{REF_PREFIX}{id}");
    let first = git::text(&repo.dir, &[], &["rev-parse", "-q", "--verify", &name])
        .ok_or_else(|| error("unknown_point", "no such restore point"))?;
    let before = parse_meta(
        &git::bytes(&repo.dir, &[], &["cat-file", "commit", &first], 64 * 1024)
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default(),
    );
    if before.sealed {
        return Err(refuse("that restore point is already closed"));
    }
    let tree0 = git::text(
        &repo.dir,
        &[],
        &["rev-parse", "-q", "--verify", &format!("{first}^{{tree}}")],
    )
    .ok_or_else(|| error("restore_failed", "the restore point is damaged"))?;
    let (head0, branch0) = (before.head0.clone(), before.branch0.clone());
    let after = picture(&repo).ok_or_else(|| {
        error(
            "restore_failed",
            "git could not take a picture of the folder",
        )
    })?;
    let files = changed_paths(&repo, &tree0, &after.tree)?;
    let head_moved = head0 != after.head && head0.is_some();
    if files.is_empty() && !head_moved {
        let _ = git::ok(&repo.dir, &[], &["update-ref", "-d", &name]);
        return Ok(Sealed {
            schema: SCHEMA,
            id: id.to_string(),
            changed: 0,
            head_moved: false,
            kept: false,
            files: Vec::new(),
        });
    }
    let label: String = command
        .chars()
        .filter(|c| !c.is_control())
        .take(80)
        .collect();
    let message = format!(
        "hq restore: {label}\n\nschema 1\nstate sealed\ncommand {label}\nhead0 {}\nhead1 {}\nbranch0 {}\nbranch1 {}\nchanged {}\n",
        dash(&head0),
        dash(&after.head),
        dash(&branch0),
        dash(&after.branch),
        files.len()
    );
    let second = commit(&repo, &after.tree, Some(&first), &message)?;
    set_ref(&repo, &name, &second)?;
    Ok(Sealed {
        schema: SCHEMA,
        id: id.to_string(),
        changed: files.len() as u32,
        head_moved,
        kept: true,
        files: files.into_iter().take(MAX_NAMED).collect(),
    })
}

fn changed_paths(repo: &Repo, a: &str, b: &str) -> Result<Vec<String>, ErrorBody> {
    if a == b {
        return Ok(Vec::new());
    }
    let out = git::bytes(
        &repo.dir,
        &[],
        &[
            "diff-tree",
            "-r",
            "-z",
            "--no-renames",
            "--no-ext-diff",
            "--name-only",
            a,
            b,
        ],
        git::LIST_LIMIT,
    )
    .ok_or_else(|| error("restore_failed", "git could not compare the pictures"))?;
    Ok(out
        .split(|x| *x == 0)
        .filter(|p| !p.is_empty())
        .map(|p| String::from_utf8_lossy(p).into_owned())
        .collect())
}

/// Removes points past their age or past the most kept.
fn prune(repo: &Repo) {
    let Some(out) = git::text(
        &repo.dir,
        &[],
        &[
            "for-each-ref",
            "--format=%(refname) %(committerdate:unix)",
            REF_PREFIX,
        ],
    ) else {
        return;
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64);
    let mut refs: Vec<(String, i64)> = out
        .lines()
        .filter_map(|l| {
            let (name, at) = l.split_once(' ')?;
            Some((name.to_string(), at.parse().ok()?))
        })
        .collect();
    refs.sort_by_key(|(_, at)| std::cmp::Reverse(*at));
    for (i, (name, at)) in refs.iter().enumerate() {
        if i >= KEEP_POINTS || now - at > KEEP_DAYS * 86_400 {
            let _ = git::ok(&repo.dir, &[], &["update-ref", "-d", name]);
        }
    }
    // Used points are kept only as long as an open one.
    if let Some(out) = git::text(
        &repo.dir,
        &[],
        &[
            "for-each-ref",
            "--format=%(refname) %(committerdate:unix)",
            DONE_PREFIX,
        ],
    ) {
        for l in out.lines() {
            if let Some((name, at)) = l.split_once(' ')
                && at
                    .parse::<i64>()
                    .is_ok_and(|at| now - at > KEEP_DAYS * 86_400)
            {
                let _ = git::ok(&repo.dir, &[], &["update-ref", "-d", name]);
            }
        }
    }
}

/// `host.restore_list`: the sealed points in this repository, newest first.
pub(crate) fn list(cwd: &str) -> Result<Vec<Listed>, ErrorBody> {
    let repo = Repo::open(cwd)?;
    let Some(out) = git::text(
        &repo.dir,
        &[],
        &[
            "for-each-ref",
            "--sort=-committerdate",
            "--count=50",
            "--format=%(refname) %(committerdate:unix)",
            REF_PREFIX,
        ],
    ) else {
        return Ok(Vec::new());
    };
    let mut found: Vec<Listed> = Vec::new();
    for l in out.lines() {
        let Some((name, at)) = l.split_once(' ') else {
            continue;
        };
        let Some(id) = name.strip_prefix(REF_PREFIX) else {
            continue;
        };
        let Ok(p) = point(&repo, id) else { continue };
        found.push(Listed {
            id: id.to_string(),
            at: at.parse().unwrap_or(0),
            command: p.meta.command.clone(),
            changed: p.meta.changed,
            head_moved: p.meta.head0 != p.meta.head1,
        });
    }
    // Ids carry the time to the millisecond, so they break a tie of whole seconds.
    found.sort_by(|a, b| (b.at, &b.id).cmp(&(a.at, &a.id)));
    Ok(found)
}

/// The four host methods. An undo is refused on a locked-down host, like every act on the machine.
pub(crate) fn call(
    method: &str,
    params: &Value,
    locked: impl Fn() -> Option<String>,
) -> Result<Value, ErrorBody> {
    let text = |k: &str| params.get(k).and_then(Value::as_str).unwrap_or_default();
    let words = || -> Result<Vec<String>, ErrorBody> {
        match params.get("paths") {
            None | Some(Value::Null) => Ok(Vec::new()),
            Some(v) => serde_json::from_value(v.clone())
                .map_err(|_| error("invalid_params", "paths is a list of words")),
        }
    };
    let encode = |v: Result<Value, serde_json::Error>| {
        v.map_err(|e| error("internal", format!("encoding the answer: {e}")))
    };
    match method {
        "host.restore_begin" => encode(serde_json::to_value(begin(text("cwd"), &words()?)?)),
        "host.restore_seal" => encode(serde_json::to_value(seal(
            text("cwd"),
            text("id"),
            text("command"),
        )?)),
        "host.restore_list" => Ok(json!({ "schema": SCHEMA, "points": list(text("cwd"))? })),
        "host.restore_undo" => {
            if let Some(reason) = locked() {
                return Err(error(
                    "locked_down",
                    format!(
                        "this host is locked down ({reason}); nothing is put back until it is unlocked there"
                    ),
                ));
            }
            encode(serde_json::to_value(undo::undo(text("cwd"), text("id"))?))
        }
        other => Err(error("unknown_method", format!("no method {other:?}"))),
    }
}
