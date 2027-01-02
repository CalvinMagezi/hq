//! Which files `host_file` moves, and when the owner is asked first.
//!
//! Everything here reads words: a path as it was given, and again as the computer resolved it, so a
//! link into a private folder is judged by where it leads.

use serde_json::Value;

use hq_tool_api::util::arg_str;

const MAX_PATH_CHARS: usize = 400;
const MAX_HOST_CHARS: usize = 80;

pub fn action_of(args: &Value) -> String {
    arg_str(args, "action").trim().to_string()
}

pub fn host_of(args: &Value) -> String {
    arg_str(args, "host").trim().to_string()
}

/// The path on the computer.
pub fn path_of(args: &Value) -> String {
    arg_str(args, "path").trim().to_string()
}

/// The vault file a `put` sends.
pub fn file_of(args: &Value) -> String {
    arg_str(args, "file").trim().to_string()
}

pub fn replaces(args: &Value) -> bool {
    args.get("replace").and_then(Value::as_bool) == Some(true)
}

/// Whether this call goes from one computer to another.
pub fn sends(args: &Value) -> bool {
    action_of(args) == "send"
}

/// The computer that is written on.
pub fn dest_host_of(args: &Value) -> String {
    if sends(args) {
        arg_str(args, "to_host").trim().to_string()
    } else {
        host_of(args)
    }
}

/// The path that is written to.
pub fn dest_path_of(args: &Value) -> String {
    if sends(args) {
        arg_str(args, "to_path").trim().to_string()
    } else {
        path_of(args)
    }
}

/// Whether this call writes on a computer. Only then does it carry a marker from governance.
pub fn writes(args: &Value) -> bool {
    action_of(args) == "put" || sends(args)
}

/// Whether what comes back holds what was on the computer: a file, or the names of what was sent.
pub fn output_taints(args: &Value) -> bool {
    action_of(args) == "get" || sends(args)
}

/// Why a `put` or `send` needs the owner's yes, or `None`: a new file in a plain folder of theirs
/// can simply be removed again. Follows "HQ asks because".
pub fn asks(args: &Value) -> Option<&'static str> {
    if !writes(args) {
        return None;
    }
    if replaces(args) {
        return Some("it may replace a file, and the old one cannot be brought back");
    }
    let name = if sends(args) {
        path_of(args)
    } else {
        file_of(args)
    };
    odd_place(&dest_path_of(args)).or_else(|| odd_name(last_of(name.trim_end_matches('/'))))
}

fn last_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn odd_name(name: &str) -> Option<&'static str> {
    if crate::host_run::probe::sensitive_name(name) {
        return Some("the name is one that holds secrets");
    }
    name.starts_with('.')
        .then_some("a hidden file can change how a program behaves")
}

/// Folders outside the home folder that hold ordinary files: scratch space, a plugged-in disk, a
/// phone's shared storage.
const PLAIN_ROOTS: &[&str] = &["/tmp/", "/private/tmp/", "/sdcard/", "/storage/emulated/0/"];
/// Folders whose subfolders are each somebody's or something's own.
const ROOTS_OF_ONE: &[&str] = &["/Users/", "/home/", "/Volumes/", "/media/"];
/// Home folders with one fixed place.
const FIXED_HOMES: &[&str] = &["~/", "/root/", "/data/data/com.termux/files/home/"];

/// The part of a path inside a home folder or a plain root, and whether it is a home, or `None`
/// when it is in neither.
fn inside(path: &str) -> Option<(&str, bool)> {
    if let Some(rest) = FIXED_HOMES.iter().find_map(|r| path.strip_prefix(r)) {
        return Some((rest, true));
    }
    if let Some(rest) = PLAIN_ROOTS.iter().find_map(|r| path.strip_prefix(r)) {
        return Some((rest, false));
    }
    ROOTS_OF_ONE.iter().find_map(|r| {
        let rest = path.strip_prefix(r)?;
        // A home folder named with no slash after it has nothing further inside.
        let (_, inner) = rest.split_once('/').unwrap_or((rest, ""));
        Some((inner, matches!(*r, "/Users/" | "/home/")))
    })
}

/// Why writing at `path` is more than leaving a file in a folder of the owner's, or `None`.
pub fn odd_place(path: &str) -> Option<&'static str> {
    let path = if path == "~" { "~/" } else { path };
    let Some((rest, home)) = inside(path) else {
        return Some("the place is outside your own folders");
    };
    let parts: Vec<&str> = rest.split('/').filter(|p| !p.is_empty()).collect();
    if let Some(why) = parts.iter().find_map(|p| odd_name(p)) {
        return Some(why);
    }
    let first = parts.first().copied().unwrap_or_default();
    if home && matches!(first, "Library" | "Applications") {
        return Some("that folder holds programs and their settings");
    }
    // A program left in a folder the shell searches is run by its name alone.
    parts
        .iter()
        .any(|p| matches!(*p, "bin" | "sbin"))
        .then_some("programs in that folder run by their name")
}

/// Folders of `~/Library` that hold logs and build output, not a program's private data.
const OPEN_LIBRARY: &[&str] = &["Logs", "Developer", "Android"];

/// Why the file at `path` is never brought into the chat, or `None`: keys and logins, a browser's
/// data, messages.
pub fn private_place(path: &str) -> Option<&'static str> {
    if path
        .split('/')
        .any(|p| !p.is_empty() && crate::host_run::probe::sensitive_name(p))
    {
        return Some("it holds keys, logins or secrets, or its name says so");
    }
    let (rest, home) = inside(path)?;
    let mut parts = rest.split('/').filter(|p| !p.is_empty());
    let first = parts.next()?;
    let second = parts.next().unwrap_or_default();
    if home && first.starts_with('.') {
        return Some("a hidden folder in the home folder holds programs' own data and logins");
    }
    (home && first == "Library" && !OPEN_LIBRARY.contains(&second))
        .then_some("that folder holds programs' own data, such as messages and browser logins")
}

/// Why this call may not run at all, or `None`. Checked before a card is made and again in the tool.
pub fn refusal(args: &Value) -> Option<String> {
    if crate::host_update::acting_for_another(args) {
        return Some(
            "Only the owner's own chat can move files to or from a computer, not a helper, a team or a connector."
                .into(),
        );
    }
    let action = action_of(args);
    if !["get", "put", "send"].contains(&action.as_str()) {
        return Some("action is get, put or send.".into());
    }
    let plain_host = |host: &str| {
        !host.is_empty()
            && host.chars().count() <= MAX_HOST_CHARS
            && host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    if !plain_host(&host_of(args)) {
        return Some("Name the computer (host), as host_list shows it.".into());
    }
    let bad = |p: &str| {
        p.chars().count() > MAX_PATH_CHARS
            || p.chars().any(char::is_control)
            || hq_db::tasks::has_hidden_chars(p)
            || p.split('/').any(|c| c == "..")
    };
    let full = |p: &str| (p.starts_with('/') || p == "~" || p.starts_with("~/")) && !bad(p);
    let path = path_of(args);
    if !full(&path) {
        return Some(
            "path is the full path on that computer, or starts with ~/, with no .. in it.".into(),
        );
    }
    if sends(args) {
        let to = dest_host_of(args);
        if !plain_host(&to) || to == host_of(args) {
            return Some("Name the other computer it goes to (to_host).".into());
        }
        if !full(&dest_path_of(args)) {
            return Some(
                "to_path is the full path on that computer, or starts with ~/, with no .. in it."
                    .into(),
            );
        }
    }
    if action != "put" {
        // The owner's switch opens their own files too (`crate::skip_permissions` says what waits).
        if hq_tool_api::skip_permissions::on() {
            return None;
        }
        return private_place(&path).map(refuse_private);
    }
    let file = file_of(args);
    (file.is_empty() || bad(&file))
        .then(|| "file is the vault path of the file to send, such as _media/web/... .".into())
}

pub fn refuse_private(why: &str) -> String {
    format!(
        "That file is not brought into the chat: {why}. If the owner wants it here, they can copy it to an ordinary folder themselves."
    )
}

/// The facts a card shows in place of the raw arguments.
pub fn summary(args: &Value) -> Option<Vec<(&'static str, String)>> {
    if !writes(args) {
        return None;
    }
    let mut rows = if sends(args) {
        vec![
            ("From", format!("{} on {}", path_of(args), host_of(args))),
            ("Computer", dest_host_of(args)),
            ("Goes to", dest_path_of(args)),
        ]
    } else {
        vec![
            ("Computer", host_of(args)),
            ("File", file_of(args)),
            ("Goes to", path_of(args)),
        ]
    };
    if replaces(args) {
        rows.push(("Replaces", "the file that stands there".into()));
    }
    Some(rows)
}

/// What the owner is told the call does, from the arguments alone.
pub fn describe(args: &Value) -> Option<String> {
    if !writes(args) {
        return None;
    }
    let why = asks(args).unwrap_or(
        "this chat has read text from outside your own computers, which someone else could have written",
    );
    let what = if sends(args) {
        format!("{} from {}", path_of(args), host_of(args))
    } else {
        format!("{} from HQ's notes", file_of(args))
    };
    Some(format!(
        "This copies {what} to {} on {}.\n\nHQ asks because {why}.",
        dest_path_of(args),
        dest_host_of(args)
    ))
}
