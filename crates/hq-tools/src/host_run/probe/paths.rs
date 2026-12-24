//! Where a look may point when it names a folder or a file in full.
//!
//! A look inside the folder it runs in needs no card, so the same look naming that folder in full
//! (`ls /home/alice/project`, `git -C /home/alice/project status`) needs none either. A path in
//! full is judged by its words here and checked again against the computer's real paths before
//! anything is read (`confined`), which also knows where the home folder really is.

use serde_json::{Value, json};

use super::{inside_path, plain, plain_cwd, sensitive_name};

/// A folder a look may run in: a project-shaped folder, or one under `/root`, the home folder of a
/// computer that runs as root.
pub fn look_folder(dir: &str) -> bool {
    plain_cwd(dir) || (dir.split('/').nth(1) == Some("root") && below_home(dir).is_some())
}

/// The parts of `path` below a home folder, when it is written in full and lies in one that a look
/// may read: nothing hidden at the top of the home folder (where logins and histories sit) but the
/// owner's notes, no
/// `Library` (mail, keychains, app data), no `..` and nothing secret-shaped.
pub fn below_home(path: &str) -> Option<Vec<&str>> {
    let rest = path.strip_prefix('/')?;
    let parts: Vec<&str> = rest.split('/').filter(|c| !c.is_empty()).collect();
    let skip = match parts.first() {
        Some(&"root") => 1,
        Some(&("home" | "Users")) if parts.len() >= 2 => 2,
        _ => return None,
    };
    let fine = parts.iter().all(|c| *c != ".." && !sensitive_name(c))
        && readable_below_home(&parts[skip..]);
    fine.then(|| parts[skip..].to_vec())
}

/// The same rule for the parts below the home folder once links are followed. The owner's own notes
/// are the one hidden folder a look may read: the vault's `Notebooks`, never what lies beside it
/// (HQ's database and settings).
pub fn readable_below_home(parts: &[&str]) -> bool {
    let parts = match parts {
        [".vault", "Notebooks", notes @ ..] => notes,
        _ => parts,
    };
    // A Mac's disk ignores case, so the home `Library` is matched however it is spelled.
    !parts
        .first()
        .is_some_and(|top| top.starts_with('.') || top.eq_ignore_ascii_case("library"))
        && parts.iter().all(|c| *c != "Library" && !sensitive_name(c))
}

/// A file or folder written in full that a look may name.
pub fn full_path(w: &str) -> bool {
    plain(w) && below_home(w).is_some()
}

/// What a file-reading look may name: a path inside its folder, or one written in full.
pub fn target(w: &str) -> bool {
    inside_path(w) || full_path(w)
}

/// Programs that print what is in the file named, so they never take a file that sits directly in
/// the home folder: only one in a folder below it.
pub fn prints_a_file(program: &str) -> bool {
    matches!(program, "cat" | "head" | "tail" | "wc" | "sed" | "diff")
}

/// `git -C <folder> …` as the same command run in that folder, so it is judged, confined and run
/// like any other git look. Anything else comes back as it was.
pub fn in_folder(args: &Value) -> Value {
    rewritten(args).unwrap_or_else(|| args.clone())
}

fn rewritten(args: &Value) -> Option<Value> {
    let argv = args.get("argv")?.as_array()?;
    let [program, flag, folder, rest @ ..] = argv.as_slice() else {
        return None;
    };
    if program.as_str() != Some("git") || flag.as_str() != Some("-C") || rest.is_empty() {
        return None;
    }
    let folder = folder.as_str()?;
    let folder = if folder.starts_with('/') && plain(folder) {
        folder.to_string()
    } else if inside_path(folder) {
        let cwd = args.get("cwd").and_then(Value::as_str)?;
        format!("{}/{folder}", cwd.trim_end_matches('/'))
    } else {
        return None;
    };
    let mut out = args.clone();
    out["cwd"] = json!(folder);
    out["argv"] = Value::Array(
        std::iter::once(program.clone())
            .chain(rest.iter().cloned())
            .collect(),
    );
    Some(out)
}
