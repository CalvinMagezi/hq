//! Commands for cloud services (`gws`, `az`, `kubectl`, `vercel` and a few more): the strict reads
//! that need no card, and the narrow set of commands the owner may allow for one chat.
//!
//! Both are allowlists of programs, never a deny list alone. A **cloud read** is a probe: a fixed
//! shape that lists or shows something and has no flag that writes, uploads or reads a file. It
//! runs with no card in an attended chat, its output taints the chat as GitHub text does, and
//! running one trips the push tripwire (`docs/security/OWNER_APPROVAL.md`). A **grantable**
//! command is a read verb (`get`, `list`, `show`, `describe`, `search`) of a short list of cloud
//! programs, or `update`/`append` on one named Google Sheet, Doc or Deck, and carries no destructive
//! or sending word, no secret-shaped word and no upload or write-to-a-file flag; the owner may allow
//! exactly its label (the program and the subcommand words before the first flag, plus the file id
//! for a write) for one chat, computer and folder. Everything else asks every time. Neither is ever `Class::Workspace`: they never run unasked in a work folder.

use serde_json::Value;

/// Programs whose commands may be allowed for a chat. Shells, interpreters, runners, network and
/// delete tools, `git` and `gh` are not here and never will be.
const GRANTABLE_PROGRAMS: &[&str] = &[
    "gws", "az", "gcloud", "aws", "vercel", "supabase", "kubectl",
];

/// The last subcommand word of a read a chat may be allowed to run: `get`, `list`, `show`,
/// `describe`, `search`, or `get-...`, `list-...`, `describe-...` as `aws` spells them.
fn read_verb(w: &str) -> bool {
    matches!(w, "get" | "list" | "show" | "describe" | "search")
        || ["get-", "list-", "describe-"]
            .iter()
            .any(|p| w.starts_with(p))
}

/// Words that change something, whole or as a piece of a hyphenated word. A read's subcommand
/// words carry none of them, so a positional named `list` after `add-iam-policy-binding` is no read.
const CHANGING_WORDS: &[&str] = &[
    "create", "add", "set", "update", "insert", "patch", "push", "promote", "put", "post",
    "enable", "disable", "grant", "bind", "binding", "import", "invite", "start", "restart",
    "rollback", "scale", "cancel", "approve", "transfer", "charge", "refund", "pay", "assign",
    "append", "write", "upload", "attach", "replace", "edit", "move", "clone", "init", "link",
    "unlink", "pause", "resume", "rotate", "reset", "revert", "release", "submit", "confirm",
    "capture", "mount", "unmount", "migrate", "invoke", "trigger", "alias", "pin", "unpin",
];

/// The destination key a write needs in `--params`, by the first word of a `gws` command.
fn write_id_key(service: &str) -> Option<&'static str> {
    match service {
        "sheets" => Some("spreadsheetId"),
        "docs" => Some("documentId"),
        "slides" => Some("presentationId"),
        _ => None,
    }
}

/// The only `valueInputOption` a sheet write may be allowed with. `USER_ENTERED` stores formulas,
/// and Google fetches the addresses in one such as `IMPORTDATA`, so text could leave that way.
const LITERAL_VALUES: &str = "RAW";

/// A Google file id: letters, digits, `-` and `_`, as long as real ones.
pub(super) fn file_id(v: &str) -> bool {
    (10..=100).contains(&v.len())
        && v.chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_".contains(c))
}

/// The one value of `name` in a command, when it is given exactly once.
pub(super) fn single_flag<'a>(flags: &[&'a str], name: &str) -> Option<&'a str> {
    let mut found = None;
    let mut i = 0;
    while i < flags.len() {
        let (flag, attached) = flag_parts(flags[i]);
        if flag == name {
            if found.is_some() {
                return None;
            }
            found = Some(flag_value(attached, flags, &mut i)?);
        }
        i += 1;
    }
    found
}

/// The file a `gws sheets|docs|slides ... update|append` writes to, taken from `--params`, or
/// `None` when the command names none, names it twice or names something that is no file id.
pub(super) fn write_destination(path: &[&str], flags: &[&str]) -> Option<String> {
    let key = write_id_key(path.first()?)?;
    let params = single_flag(flags, "--params")?;
    // One mention of the key, so a duplicate cannot be read one way here and another by the CLI.
    if params.matches(&format!("\"{key}\"")).count() != 1 {
        return None;
    }
    let json: Value = serde_json::from_str(params).ok()?;
    let object = json.as_object()?;
    let literal = key != "spreadsheetId"
        || (params.matches("\"valueInputOption\"").count() == 1
            && object.get("valueInputOption")?.as_str()? == LITERAL_VALUES);
    if !literal {
        return None;
    }
    let id = object.get(key)?.as_str()?;
    file_id(id).then(|| id.to_string())
}

/// Words (whole words, split on anything that is not a letter or digit and at a lower-to-upper
/// step) that make a command destructive, sending, or a way to run or sign in to something. A
/// command with one of them anywhere is never allowed for a chat.
const DENIED_WORDS: &[&str] = &[
    "delete",
    "remove",
    "rm",
    "destroy",
    "purge",
    "trash",
    "drop",
    "revoke",
    "reset",
    "wipe",
    "send",
    "share",
    "publish",
    "deploy",
    "merge",
    "exec",
    "run",
    "login",
    "logout",
    "auth",
    "apply",
    // Not on the owner's list, but the same kind of word: stopping, copying out, moving, tunnels
    // and changing where later commands point.
    "terminate",
    "kill",
    "stop",
    "shutdown",
    "attach",
    "proxy",
    "debug",
    "ssh",
    "cp",
    "mv",
    "copy",
    "move",
    "sync",
    "rename",
    "config",
    "configure",
    "cordon",
    "drain",
    // Programs' own ways to show or write secrets and files, or to open a listener.
    "env",
    "pull",
    "download",
    "export",
    "dump",
    "listen",
    "forward",
    "tunnel",
    "serve",
];

/// A word that mentions something secret anywhere inside it.
const SECRET_PARTS: &[&str] = &[
    "secret",
    "decrypt",
    "token",
    "key",
    "credential",
    "password",
    "passwd",
];

/// Flags that upload, write to a file or read one, by prefix. `-o` and `-f` are the short forms.
const FILE_FLAG_PREFIXES: &[&str] = &[
    "--upload",
    "--output",
    "--out",
    "--file",
    "--from-file",
    "--data",
    "--body",
    "--input",
    "--endpoint",
    "--kubeconfig",
    "--profile",
];

const MAX_WORDS: usize = 24;
const MAX_WORD_CHARS: usize = 300;
const MAX_PATH_WORDS: usize = 6;

fn pieces(w: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut prev_lower = false;
    for c in w.chars() {
        if !c.is_ascii_alphanumeric() {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
            prev_lower = false;
            continue;
        }
        if c.is_ascii_uppercase() && prev_lower && !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
        prev_lower = c.is_ascii_lowercase();
        cur.push(c.to_ascii_lowercase());
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn mentions_secret(w: &str) -> bool {
    let lower = w.to_ascii_lowercase();
    SECRET_PARTS.iter().any(|p| lower.contains(p))
}

fn denied_word(w: &str) -> bool {
    pieces(w).iter().any(|p| DENIED_WORDS.contains(&p.as_str()))
}

fn file_flag(w: &str) -> bool {
    if let Some(long) = w.strip_prefix("--") {
        long.is_empty() || FILE_FLAG_PREFIXES.iter().any(|p| w.starts_with(p))
    } else {
        w.starts_with("-o") || w.starts_with("-f")
    }
}

/// A word that points at a file or another address: `@file`, `~`, an absolute path, a URL, `..`.
fn points_elsewhere(w: &str) -> bool {
    w.starts_with(['@', '~', '/']) || w.contains("://") || w.split('/').any(|c| c == "..")
}

/// A subcommand word as the programs spell them: lowercase, digits, `-` and `_`.
fn subcommand_word(w: &str) -> bool {
    w.len() <= 40
        && w.starts_with(|c: char| c.is_ascii_lowercase())
        && w.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_".contains(c))
}

/// The words before the first flag, and the rest.
pub(super) fn split_path<'a, 'b>(rest: &'b [&'a str]) -> (&'b [&'a str], &'b [&'a str]) {
    let at = rest
        .iter()
        .position(|w| w.starts_with('-'))
        .unwrap_or(rest.len());
    rest.split_at(at)
}

/// The label an owner's allow is keyed on, or `None` when this command can never be allowed.
pub fn grant_label(argv: &[&str]) -> Option<String> {
    let prog = *argv.first()?;
    if !GRANTABLE_PROGRAMS.contains(&prog) || argv.len() > MAX_WORDS {
        return None;
    }
    let bad_word = |w: &&str| {
        w.chars().count() > MAX_WORD_CHARS
            || w.chars().any(char::is_control)
            || denied_word(w)
            || mentions_secret(w)
            || points_elsewhere(w)
    };
    if argv[1..].iter().any(|w| bad_word(w) || file_flag(w)) {
        return None;
    }
    let (path, _) = split_path(&argv[1..]);
    if path.is_empty() || path.len() > MAX_PATH_WORDS || !path.iter().all(|w| subcommand_word(w)) {
        return None;
    }
    let verb = *path.last()?;
    let (_, flags) = split_path(&argv[1..]);
    // What may be allowed is a list: reads, and the two writes below. Everything else asks.
    if read_verb(verb)
        && !path.iter().any(|w| {
            pieces(w)
                .iter()
                .any(|p| CHANGING_WORDS.contains(&p.as_str()))
        })
    {
        return Some(format!("{prog} {}", path.join(" ")));
    }
    // A write to one Google file: the label holds its id, so an allow covers that file only.
    if prog == "gws" && path.len() >= 2 && matches!(verb, "update" | "append") {
        let id = write_destination(path, flags)?;
        return Some(format!("{prog} {} {id}", path.join(" ")));
    }
    None
}

/// Whether this is one of the strict cloud reads that run with no card.
pub fn read(argv: &[&str]) -> bool {
    let Some((prog, rest)) = argv.split_first() else {
        return false;
    };
    match *prog {
        "gws" => gws_read(rest),
        "az" => az_read(rest),
        "kubectl" => kubectl_read(rest),
        "vercel" => matches!(
            rest,
            ["ls"] | ["list"] | ["projects", "ls" | "list"] | ["domains", "ls"]
        ),
        _ => false,
    }
}

/// A flag word as `(flag, attached value)`: `--format=json` is `("--format", Some("json"))`.
fn flag_parts(w: &str) -> (&str, Option<&str>) {
    match w.split_once('=') {
        Some((f, v)) if f.starts_with("--") => (f, Some(v)),
        _ => (w, None),
    }
}

/// The value of a flag that takes one: attached, or the next word (never another flag).
fn flag_value<'a>(attached: Option<&'a str>, rest: &[&'a str], i: &mut usize) -> Option<&'a str> {
    if attached.is_some() {
        return attached;
    }
    *i += 1;
    rest.get(*i).copied().filter(|v| !v.starts_with('-'))
}

fn plain_value(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 90
        && v.chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// `gws <service> [resource ...] get|list [--params <json>] [--format <name>] [--page-all]`.
fn gws_read(rest: &[&str]) -> bool {
    let (path, flags) = split_path(rest);
    let Some(verb) = path.last() else {
        return false;
    };
    let path_ok = (2..=MAX_PATH_WORDS).contains(&path.len())
        && path
            .iter()
            .all(|w| subcommand_word(w) && !denied_word(w) && !mentions_secret(w));
    if !path_ok || !matches!(*verb, "get" | "list") {
        return false;
    }
    let mut i = 0;
    while i < flags.len() {
        let (flag, attached) = flag_parts(flags[i]);
        let ok = match flag {
            "--page-all" => attached.is_none(),
            "--format" => flag_value(attached, flags, &mut i)
                .is_some_and(|v| matches!(v, "json" | "table" | "csv" | "yaml")),
            "--params" => flag_value(attached, flags, &mut i).is_some_and(|v| {
                v.len() <= 2000
                    && !v.chars().any(char::is_control)
                    && serde_json::from_str::<Value>(v).is_ok_and(|j| j.is_object())
            }),
            _ => false,
        };
        if !ok {
            return false;
        }
        i += 1;
    }
    true
}

/// Words an `az` read may not carry anywhere.
const AZ_DENIED_PARTS: &[&str] = &[
    "config",
    "settings",
    "key",
    "secret",
    "token",
    "connection",
    "credential",
    "password",
    "profile",
];

/// `az group|resource|account|vm|webapp show|list` with a few plain flags.
fn az_read(rest: &[&str]) -> bool {
    if rest.iter().any(|w| {
        let lower = w.to_ascii_lowercase();
        AZ_DENIED_PARTS.iter().any(|p| lower.contains(p))
    }) {
        return false;
    }
    let (path, flags) = split_path(rest);
    if !matches!(
        path,
        [
            "group" | "resource" | "account" | "vm" | "webapp",
            "show" | "list"
        ]
    ) {
        return false;
    }
    let mut i = 0;
    while i < flags.len() {
        let (flag, attached) = flag_parts(flags[i]);
        let ok = match flag {
            "--only-show-errors" | "--all" | "--show-details" => attached.is_none(),
            "--name" | "-n" | "--resource-group" | "-g" | "--subscription" | "--resource-type"
            | "--namespace" => flag_value(attached, flags, &mut i).is_some_and(plain_value),
            "--output" | "-o" => flag_value(attached, flags, &mut i).is_some_and(|v| {
                matches!(v, "json" | "jsonc" | "table" | "tsv" | "yaml" | "yamlc")
            }),
            "--query" => flag_value(attached, flags, &mut i).is_some_and(|v| {
                !v.is_empty()
                    && v.chars().count() <= 200
                    && !v.chars().any(char::is_control)
                    && !points_elsewhere(v)
            }),
            _ => false,
        };
        if !ok {
            return false;
        }
        i += 1;
    }
    true
}

/// Resource types `kubectl get` may name. Never secrets or configmaps.
const KUBE_TYPES: &[&str] = &[
    "pods",
    "pod",
    "deployments",
    "deployment",
    "services",
    "service",
    "nodes",
    "node",
    "namespaces",
    "namespace",
    "ingress",
    "ingresses",
    "events",
    "event",
    "jobs",
    "job",
    "cronjobs",
    "cronjob",
    "statefulsets",
    "statefulset",
    "daemonsets",
    "daemonset",
    "replicasets",
    "replicaset",
    "pvc",
    "persistentvolumeclaims",
    "persistentvolumeclaim",
];

fn kube_name(w: &str) -> bool {
    !w.is_empty()
        && w.len() <= 253
        && w.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "-.".contains(c))
}

/// `kubectl get <type[,type]|type/name> [name ...]` with `-n`, `-A`, `-l`, `-o wide|name`.
fn kubectl_read(rest: &[&str]) -> bool {
    let Some((&"get", rest)) = rest.split_first() else {
        return false;
    };
    // Whatever else is said, nothing that names a secret or a configmap, even as part of a word.
    if rest.iter().any(|w| {
        let lower = w.to_ascii_lowercase();
        lower.contains("secret") || lower.contains("configmap")
    }) {
        return false;
    }
    let (mut spec, mut names): (Option<&str>, usize) = (None, 0);
    let mut i = 0;
    while i < rest.len() {
        let w = rest[i];
        if !w.starts_with('-') {
            match spec {
                None => spec = Some(w),
                Some(_) if kube_name(w) && names < 8 => names += 1,
                Some(_) => return false,
            }
            i += 1;
            continue;
        }
        let (flag, attached) = flag_parts(w);
        let ok = match flag {
            "--no-headers" | "--show-labels" | "-A" | "--all-namespaces" => attached.is_none(),
            "-n" | "--namespace" => flag_value(attached, rest, &mut i).is_some_and(kube_name),
            "-l" | "--selector" => flag_value(attached, rest, &mut i).is_some_and(|v| {
                !v.is_empty()
                    && v.len() <= 80
                    && v.chars()
                        .all(|c| c.is_ascii_alphanumeric() || "._-/=,!()".contains(c))
            }),
            "-o" | "--output" => {
                flag_value(attached, rest, &mut i).is_some_and(|v| matches!(v, "wide" | "name"))
            }
            // `-owide`
            _ if flag == "-owide" || flag == "-oname" => true,
            _ => false,
        };
        if !ok {
            return false;
        }
        i += 1;
    }
    let Some(spec) = spec else { return false };
    let parts: Vec<&str> = spec.split(',').collect();
    let slashed = parts.iter().any(|p| p.contains('/'));
    if slashed && (names > 0 || parts.len() > 1) {
        return false;
    }
    if names > 0 && parts.len() > 1 {
        return false;
    }
    parts.iter().all(|p| match p.split_once('/') {
        Some((t, n)) => KUBE_TYPES.contains(&t) && kube_name(n),
        None => KUBE_TYPES.contains(p),
    })
}

#[cfg(test)]
#[path = "cloud_tests.rs"]
mod tests;
