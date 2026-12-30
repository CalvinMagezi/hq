//! What still waits while the owner's Skip permissions switch is on
//! (`docs/security/SKIP_PERMISSIONS.md`), decided from the call alone.
//!
//! The switch is for the owner's own work: every command, on every computer and phone HQ can reach,
//! runs as written. Two short lists are left, and [`judge`] is the only place that reads them:
//!
//! - [`ALWAYS_HELD`]: money, messages to other people in the owner's name, and deleting a calendar
//!   event.
//! - [`HELD_AFTER_OUTSIDE_TEXT`]: once the chat has read a stranger's page or mail, also sending
//!   keys out, deletes outside a project and changes to HQ's own security.
//!
//! One thing is refused in every case and never asked about: wiping a whole disk, a home folder or
//! the vault ([`Verdict::Refuse`]).
//!
//! This reads words, so it is a guard against a slip and against the plain form of an attack, not a
//! wall: a script written to a file first hides what it does. The switch is the owner's decision to
//! accept that, and the docs say so.

use hq_core::redact::looks_like_credential;
use serde_json::Value;

use hq_tool_api::connected;
use hq_tool_api::util::arg_str;

pub use crate::skip_rules::{ALWAYS_HELD, HELD_AFTER_OUTSIDE_TEXT, Step, Verdict, still_waits};
use crate::skip_rules::{
    CHAT_HOSTS, Lines, PAYMENT_HOSTS, WIPE_REFUSAL, deletes_events, pays, screen_typed,
    writes_to_people,
};
use crate::{github_user, google, lockbox};

/// Judges one call the switch covers. `outside_text`: the chat has read something a stranger could
/// have written. `vault`: the vault's folder on this device.
pub fn judge(
    tool: &str,
    remote_mcp: bool,
    args: &Value,
    outside_text: bool,
    vault: Option<&str>,
) -> Verdict {
    let lines = Lines::of(tool, args);
    if lines.wipes(vault) {
        return Verdict::Refuse(WIPE_REFUSAL);
    }
    let held = |step: &Step| match step {
        Step::Money => spends(tool, remote_mcp, args, &lines),
        Step::Message => messages(tool, remote_mcp, args, &lines),
        Step::CalendarDelete => deletes_from_calendar(tool, remote_mcp, args, &lines),
        Step::KeysOut => sends_keys(tool, remote_mcp, args, &lines),
        Step::DeleteOutside => deletes_outside(tool, args, &lines),
        Step::HqSecurity => changes_hq(tool, args, &lines),
    };
    let after: &[Step] = if outside_text {
        HELD_AFTER_OUTSIDE_TEXT
    } else {
        &[]
    };
    match ALWAYS_HELD.iter().chain(after).copied().find(held) {
        Some(step) => Verdict::Hold(step),
        None => Verdict::Run,
    }
}

/// Judges a call that already waits on a card, for the moment the owner turns the switch on: only
/// one that would run now stops waiting. `tainted`: the chat had read outside text when it asked.
/// Every step of a `run_steps` card has to pass.
pub fn passes_now(tool: &str, args: &Value, tainted: bool, vault: Option<&str>) -> bool {
    let steps = if tool == crate::run_steps::TOOL {
        crate::run_steps::parse(args).unwrap_or_default()
    } else {
        vec![crate::run_steps::Step {
            tool: tool.to_string(),
            args: args.clone(),
        }]
    };
    !steps.is_empty()
        && steps.iter().all(|crate::run_steps::Step { tool, args }| {
            // A connected app's call names that app's tool; a card does not say which it was.
            let app = args.get("tool").is_some_and(Value::is_string);
            judge(tool, app, args, tainted, vault) == Verdict::Run
        })
}

/// The words of a tool name: `send_message`, `send-message` and `sendMessage` alike.
fn name_words(name: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut lower = false;
    for c in name.chars() {
        if !c.is_ascii_alphanumeric() || (c.is_ascii_uppercase() && lower) {
            out.push(String::new());
        }
        if c.is_ascii_alphanumeric() {
            out.last_mut()
                .expect("never empty")
                .push(c.to_ascii_lowercase());
        }
        lower = c.is_ascii_lowercase();
    }
    out.retain(|w| !w.is_empty());
    out
}

/// Whether a tool this call to a connected app runs has one of `words` in its name, and does more
/// than read or draft. A tool that runs another is judged by the one inside.
fn app_tool(remote_mcp: bool, args: &Value, words: &[&str]) -> bool {
    remote_mcp
        && connected::tools_run(args).into_iter().any(|tool| {
            !connected::reads_or_drafts_name(tool)
                && name_words(tool).iter().any(|w| words.contains(&w.as_str()))
        })
}

/// Whether a call to a connected app that does more than read carries a send switch or a send time,
/// so a draft or a saved post goes out to people.
fn app_sends(remote_mcp: bool, args: &Value) -> bool {
    remote_mcp
        && connected::sends_now(args)
        && !connected::tools_run(args)
            .into_iter()
            .all(connected::only_reads_name)
}

const PAYS: &[&str] = &[
    "pay",
    "payment",
    "payments",
    "payout",
    "buy",
    "purchase",
    "order",
    "checkout",
    "charge",
    "transfer",
    "withdraw",
    "donate",
    "refund",
    "invoice",
    "subscribe",
];
const REACHES_PEOPLE: &[&str] = &[
    "send",
    "reply",
    "forward",
    "post",
    "comment",
    "invite",
    "share",
    "message",
    "tweet",
    "email",
    "sms",
    "call",
    "respond",
    "notify",
    "sendsms",
    "sendmail",
    "sendmessage",
    "sendemail",
    "sendbulk",
];

/// Whether a request sent with a key from the Lockbox changes something at one of `hosts`, or at an
/// address (or with a GraphQL change) that has one of `words` in it.
fn key_reaches(tool: &str, args: &Value, hosts: &[&str], words: &[&str]) -> bool {
    if tool != lockbox::CALL_TOOL {
        return false;
    }
    lockbox::change(args).is_some_and(|c| {
        hosts
            .iter()
            .any(|h| c.place.to_ascii_lowercase().contains(h))
            || name_words(&c.path)
                .iter()
                .chain(&name_words(&c.document))
                .any(|w| words.contains(&w.as_str()) || words.contains(&w.trim_end_matches('s')))
    })
}

/// Whether a browser call holds a step its caller marked `sensitive`: a payment, or a deletion on a
/// website. Which of the two is not in the call, so both wait. An upload and a saved login do not.
fn sensitive_step(args: &Value) -> bool {
    let one = |s: &Value| {
        s["sensitive"] == true && !matches!(s["kind"].as_str(), Some("upload" | "fill_secret"))
    };
    args.get("step").is_some_and(one)
        || args
            .get("steps")
            .and_then(Value::as_array)
            .is_some_and(|s| s.iter().any(one))
}

/// Whether a click or a key on a screen does this: the model's mark, or the name of the button it
/// presses. A click on a place has only the mark to go on.
fn screen_step(tool: &str, args: &Value, effect: &str) -> bool {
    tool == crate::computer_screen::TOOL
        && args["actions"].as_array().is_some_and(|a| {
            a.iter()
                .any(|s| crate::computer_screen::effect_of(s) == Some(effect))
        })
}

fn spends(tool: &str, remote_mcp: bool, args: &Value, lines: &Lines) -> bool {
    app_tool(remote_mcp, args, PAYS)
        || key_reaches(tool, args, PAYMENT_HOSTS, PAYS)
        || tool == crate::browser::TOOL && sensitive_step(args)
        || screen_step(tool, args, "pay")
        || pays(lines)
}

fn messages(tool: &str, remote_mcp: bool, args: &Value, lines: &Lines) -> bool {
    app_tool(remote_mcp, args, REACHES_PEOPLE)
        || app_sends(remote_mcp, args)
        || key_reaches(tool, args, CHAT_HOSTS, REACHES_PEOPLE)
        || tool == google::TOOL && google::reaches_people(args)
        || tool == google::save::TOOL && google::save::needs_owner(args)
        || tool == github_user::api_tool::TOOL && github_user::api_tool::reaches_people(args)
        || crate::device_actions::reaches_someone(tool)
        || screen_step(tool, args, "send")
        || writes_to_people(lines)
}

/// Whether this takes an event off a calendar: the phone's, Google's, a connected app's, one
/// reached with a saved key, or one a command names.
fn deletes_from_calendar(tool: &str, remote_mcp: bool, args: &Value, lines: &Lines) -> bool {
    tool == crate::calendar::DELETE_TOOL_NAME
        || tool == google::TOOL && google::deletes_from_calendar(args)
        || app_deletes_event(remote_mcp, args)
        || tool == lockbox::CALL_TOOL
            && lockbox::change(args).is_some_and(|c| {
                let place = c.place.to_ascii_lowercase();
                c.deletes
                    && (place.contains("calendar")
                        || place.contains("graph.microsoft.com") && place.contains("/events"))
            })
        || deletes_events(lines)
}

/// Whether a tool this call to a connected app runs removes an event, by its name.
fn app_deletes_event(remote_mcp: bool, args: &Value) -> bool {
    const REMOVES: &[&str] = &["delete", "remove", "cancel", "trash", "clear"];
    const EVENTS: &[&str] = &[
        "event",
        "events",
        "calendar",
        "calendars",
        "appointment",
        "appointments",
    ];
    remote_mcp
        && connected::tools_run(args).into_iter().any(|tool| {
            let words = name_words(tool);
            let has = |list: &[&str]| words.iter().any(|w| list.contains(&w.as_str()));
            !connected::reads_or_drafts_name(tool) && has(REMOVES) && has(EVENTS)
        })
}

/// Programs that can carry something off the computer.
const CARRIES_OUT: &[&str] = &[
    "curl", "wget", "http", "https", "xh", "nc", "ncat", "netcat", "socat", "scp", "sftp", "rsync",
    "rclone", "ftp", "ssh", "telnet", "gh", "gws", "aws", "gcloud", "gsutil", "az", "dig",
    "nslookup", "host", "ping", "git",
];

/// Whether a git command only works on this computer: it talks to no server and starts no other
/// program, so a file it names goes nowhere.
fn git_stays_here(rest: &[String]) -> bool {
    const LOCAL: &[&str] = &[
        "add",
        "blame",
        "branch",
        "cat-file",
        "check-ignore",
        "checkout",
        "commit",
        "diff",
        "grep",
        "log",
        "ls-files",
        "ls-tree",
        "merge-base",
        "mv",
        "restore",
        "rev-list",
        "rev-parse",
        "rm",
        "show",
        "stash",
        "status",
        "switch",
        "tag",
    ];
    let runs_another = rest.iter().any(|w| {
        w == "-c"
            || w.starts_with("-O")
            || [
                "--open-files",
                "--ext-diff",
                "--textconv",
                "--exec",
                "--config",
            ]
            .iter()
            .any(|f| w.starts_with(f))
    });
    let mut words = rest.iter();
    let sub = loop {
        match words.next().map(String::as_str) {
            Some("-C") => {
                words.next();
            }
            Some(w) if w.starts_with('-') => {}
            other => break other,
        }
    };
    !runs_another && sub.is_some_and(|s| LOCAL.contains(&s))
}

/// Whether a word names a login or a file of secrets.
fn names_a_key(word: &str) -> bool {
    const PLACES: &[&str] = &[
        ".ssh/",
        ".aws",
        ".gnupg",
        ".netrc",
        ".git-credentials",
        ".kube",
        "gcloud",
        "keychain",
        ".hq/",
        "hosts.yml",
        ".docker/config",
        "credentials",
        "login data",
        "cookies",
    ];
    let low = word.to_ascii_lowercase();
    PLACES.iter().any(|p| low.contains(p)) || crate::host_run::everyday::names_a_secret(word)
}

fn sends_keys(tool: &str, remote_mcp: bool, args: &Value, lines: &Lines) -> bool {
    if remote_mcp
        || matches!(
            tool,
            "web_fetch"
                | "web_search"
                | "browser"
                | "github_write"
                | lockbox::CALL_TOOL
                | google::TOOL
                | google::save::TOOL
                | github_user::api_tool::TOOL
        )
    {
        return looks_like_credential(&args.to_string());
    }
    if tool == crate::host_file::TOOL && arg_str(args, "action") == "get" {
        // What comes into the chat goes to the model.
        return crate::host_file::private_place(&arg_str(args, "path")).is_some();
    }
    let goes_out = lines.any(|program, rest| {
        CARRIES_OUT.contains(&program) && !(program == "git" && git_stays_here(rest))
    });
    let has_key = lines
        .commands
        .iter()
        .flatten()
        .any(|w| names_a_key(w) || looks_like_credential(w));
    let prints_a_login = lines.any(|program, rest| {
        let has = |w: &str| rest.iter().any(|r| r == w);
        match program {
            "security" => rest
                .iter()
                .any(|w| w.starts_with("find-") || w.starts_with("dump-")),
            "gh" => has("auth") && has("token"),
            "gcloud" => has("print-access-token") || has("print-identity-token"),
            _ => false,
        }
    });
    // Typed into a window, which may be a stranger's page.
    let typed = tool == crate::computer_screen::TOOL && looks_like_credential(&screen_typed(args));
    goes_out && has_key || prints_a_login || typed
}

/// Programs that bring in a stranger's words: a page, a mail, somebody's comment.
const FETCHES: &[&str] = &[
    "curl", "wget", "http", "https", "xh", "gh", "glab", "gws", "lynx", "w3m", "links", "elinks",
    "yt-dlp", "mail", "mutt", "neomutt", "himalaya", "nc", "ncat", "netcat", "socat",
];

/// Whether what a command prints counts as text from outside while the switch is on. A build, a
/// look at a phone or a line over SSH is the owner's own machine talking, and HQ does those all
/// day: counted as a stranger's words, every chat would be on the longer list within a minute.
pub fn command_reads_outside(tool: &str, args: &Value) -> bool {
    Lines::of(tool, args).any(|program, _| FETCHES.contains(&program))
}

/// The folder a command's plain names are in: the one `cd` in it, or the call's own folder. On
/// another computer that is its home. `None` when more than one `cd` makes it unclear.
fn folder_of(tool: &str, args: &Value, lines: &Lines) -> Option<String> {
    let elsewhere = lines.any(|p, _| matches!(p, "ssh" | "adb"));
    let base = match tool {
        _ if elsewhere => "~".to_string(),
        // The shell on HQ's own computer starts in the session's own workspace.
        "bash" => "~/workspace/session/here".to_string(),
        _ => arg_str(args, "cwd"),
    };
    let mut cds: Vec<&String> = lines
        .commands
        .iter()
        .filter(|c| c[0] == "cd")
        .filter_map(|c| c.get(1))
        .collect();
    cds.dedup();
    match cds[..] {
        [] => Some(base),
        [to] => from(to, &base),
        _ => None,
    }
}

/// `word` as a whole path, seen from the folder `here`. `None` when it climbs or holds a variable.
fn from(word: &str, here: &str) -> Option<String> {
    let word = word.trim_matches(['"', '\'']);
    if word.contains('$') || word.split('/').any(|p| p == "..") {
        return None;
    }
    let whole = if word.starts_with(['/', '~']) {
        word.to_string()
    } else {
        format!("{here}/{word}")
    };
    // `~` is some home folder; which one makes no difference to where a project may be.
    Some(match whole.strip_prefix('~') {
        Some(rest) => format!("/home/alice{rest}"),
        None => whole,
    })
}

/// Whether `word` is something inside a project or in scratch space, never a whole project.
fn in_a_project(word: &str, here: &str) -> bool {
    const SCRATCH: &[&str] = &["/tmp/", "/private/tmp/", "/var/tmp/", "/data/local/tmp/"];
    let Some(path) = from(word, here) else {
        return false;
    };
    let path = path.trim_end_matches('/');
    SCRATCH.iter().any(|s| path.starts_with(s))
        || path
            .rsplit_once('/')
            .is_some_and(|(parent, _)| crate::host_run::is_work_folder(parent, &[]))
}

fn deletes_outside(tool: &str, args: &Value, lines: &Lines) -> bool {
    if tool == lockbox::CALL_TOOL {
        return lockbox::change(args)
            .is_some_and(|c| c.deletes || name_words(&c.document).iter().any(|w| w == "delete"));
    }
    if tool == google::TOOL {
        return google::deletes_for_good(args);
    }
    if tool == github_user::api_tool::TOOL {
        return github_user::api_tool::deletes_for_good(args);
    }
    if tool == crate::phone_adb::TOOL {
        return arg_str(args, "action") == "uninstall";
    }
    if tool == crate::host_file::TOOL {
        // The file that stood there cannot be brought back.
        return args["replace"] == true && !in_a_project(&arg_str(args, "path"), "~");
    }
    if screen_step(tool, args, "delete") {
        return true;
    }
    if tool == "vault_bulk" {
        return arg_str(args, "action").contains("trash")
            || arg_str(args, "action").contains("delete");
    }
    let here = folder_of(tool, args, lines);
    let stays = |word: &String| here.as_deref().is_some_and(|h| in_a_project(word, h));
    lines.any(|program, rest| {
        let has = |w: &str| rest.iter().any(|r| r == w);
        match program {
            "rm" | "rmdir" | "unlink" | "shred" | "truncate" | "srm" => {
                !rest.iter().filter(|w| !w.starts_with('-')).all(stays)
            }
            "find" => has("-delete") && !rest.iter().take_while(|w| !w.starts_with('-')).all(stays),
            "rsync" => rest.iter().any(|w| w.starts_with("--delete")),
            "pm" => has("clear") || has("uninstall"),
            "adb" => has("uninstall"),
            "fastboot" => has("-w") || has("erase") || has("flashing"),
            "aws" | "gsutil" | "gcloud" | "az" | "kubectl" | "gws" | "vercel" | "supabase" => {
                has("rm") || has("rb") || has("delete") || has("remove") || has("destroy")
            }
            "gh" => has("delete"),
            "dropdb" => true,
            "psql" | "mysql" | "sqlite3" => {
                let text = rest.join(" ").to_ascii_lowercase();
                ["drop ", "delete from", "truncate "]
                    .iter()
                    .any(|v| text.contains(v))
            }
            _ => false,
        }
    })
}

fn changes_hq(tool: &str, args: &Value, lines: &Lines) -> bool {
    use hq_tool_api::traits::{self, Trait};
    // Plans and reminders the owner sees and can end change nothing about what HQ may do.
    const PLANS: &[&str] = &[
        "watch_create",
        "routine",
        "job_card",
        "charter",
        "task_lifecycle_set",
    ];
    // What a chat may set about HQ itself, and what every later chat loads.
    if traits::has(tool, Trait::ZoneC) && !PLANS.contains(&tool)
        || matches!(tool, "desktop_mod" | "helper_setup")
        // Who may read the owner's circle is never decided by a setting.
        || tool == crate::kibiina_circle::TOOL && crate::kibiina_circle::changes_circle(args)
        // Moving a host forward to its own signed release changes nothing about what HQ may do.
        || tool == crate::host_update::TOOL
            && crate::host_update::changes_computer(args)
            && !crate::host_update::needs_no_card(args, true)
        || tool == crate::harness_session::unsandboxed::SPAWN_TOOL
            && crate::harness_session::unsandboxed::requested(args)
    {
        return true;
    }
    let hqs = |w: &str| {
        let w = w.trim_matches(['"', '\'']);
        w.contains("/.hq") || w.starts_with(".hq") || w.contains("authorized_keys")
    };
    if tool == crate::host_file::TOOL {
        return arg_str(args, "action") == "put" && hqs(&arg_str(args, "path"));
    }
    lines.any(|program, rest| {
        let has = |w: &str| rest.iter().any(|r| r == w);
        let hq_place = rest.iter().any(|w| hqs(w));
        let looks = matches!(program, "ls" | "stat" | "file" | "du");
        hq_place && !looks
            || matches!(program, "hq" | "hq-bridge")
                && !matches!(
                    rest.first().map(String::as_str),
                    None | Some("--version" | "--help" | "doctor" | "status")
                )
            || program == "launchctl"
                && (has("load") || has("bootstrap") || has("bootout") || has("unload"))
            || program == "crontab" && !has("-l")
            || matches!(
                program,
                "csrutil" | "spctl" | "tccutil" | "visudo" | "ssh-copy-id"
            )
    })
}

#[cfg(test)]
mod tests;
