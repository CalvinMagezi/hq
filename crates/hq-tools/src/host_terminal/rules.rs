//! What `host_terminal` refuses, what needs the owner's yes, and what an allow never covers.
//!
//! HQ types into the owner's own shell, and what runs there may be another shell again (an ssh
//! session, an `adb shell`, a board's console), so no list of safe commands can be drawn up. The
//! rule is the other way round: typing asks, one yes can cover typing in one terminal for eight
//! hours, and a line that deletes, sends something out, gets more rights or cannot be taken back
//! asks again every time. That last list reads words. It is a help to an owner who allowed ordinary
//! typing, not a wall: a line can be written so that it does not show what it does.

use hq_core::command_policy::{self, Losing};
use hq_core::redact::looks_like_credential;
use serde_json::Value;

use hq_tool_api::util::{arg_str, arg_str_list};

/// The name an allow is stored and shown under ("Allow typing here for 8 hours").
pub const KIND: &str = "typing";

const MAX_TEXT_CHARS: usize = 2000;
const MAX_KEYS: usize = 20;
const MAX_NAME_CHARS: usize = 20;
const MAX_PATH_CHARS: usize = 400;
const MAX_HOST_CHARS: usize = 80;
pub const MAX_WAIT_SECS: u64 = 60;

/// Keys that only stop something: the way out of a command must never wait for a card.
const STOP_KEYS: &[&str] = &["ctrl+c", "esc", "escape"];
/// Named keys, besides `ctrl+<letter>`.
const NAMED_KEYS: &[&str] = &[
    "enter",
    "return",
    "esc",
    "escape",
    "tab",
    "shift+tab",
    "backspace",
    "delete",
    "space",
    "up",
    "down",
    "left",
    "right",
    "home",
    "end",
    "pageup",
    "pagedown",
];
/// Letters that answer a question on the screen. Any other letter is typed with `type`, where the
/// owner sees a whole line and not one key of it.
const ANSWER_KEYS: &[&str] = &["y", "n", "q"];

pub fn action_of(args: &Value) -> String {
    arg_str(args, "action").trim().to_string()
}

pub fn host_of(args: &Value) -> String {
    arg_str(args, "host").trim().to_string()
}

/// The terminal's short name, `main` when none is given.
pub fn terminal_of(args: &Value) -> String {
    let named = arg_str(args, "terminal");
    let named = named.trim();
    let short = named
        .strip_prefix(hq_host::TERMINAL_PREFIX)
        .unwrap_or(named);
    if short.is_empty() { "main" } else { short }.to_string()
}

/// The line `type` sends. A final line break is the Enter HQ presses anyway.
pub fn text_of(args: &Value) -> String {
    arg_str(args, "text")
        .replace("\r\n", "\n")
        .trim_end_matches('\n')
        .to_string()
}

pub fn keys_of(args: &Value) -> Vec<String> {
    arg_str_list(args, "keys")
        .iter()
        .map(|k| k.trim().to_ascii_lowercase())
        .collect()
}

/// Whether the call types something, so it needs the owner's yes or an allow. Opening, reading,
/// listing and closing do nothing by themselves, and neither do the keys that stop a command.
pub fn needs_yes(args: &Value) -> bool {
    match action_of(args).as_str() {
        "type" => true,
        "keys" => keys_of(args)
            .iter()
            .any(|k| !STOP_KEYS.contains(&k.as_str())),
        _ => false,
    }
}

/// Whether what comes back holds text the computer printed.
pub fn output_taints(args: &Value) -> bool {
    matches!(action_of(args).as_str(), "type" | "keys" | "read")
}

/// Whether the owner may allow this call's kind for a while instead of answering each one.
pub fn grantable(args: &Value) -> bool {
    needs_yes(args) && asks_every_time(args).is_none()
}

/// The computer and the terminal an allow for this call would cover, or `None` when it asks every
/// time or asks nobody.
pub fn allow_place(args: &Value) -> Option<(String, String)> {
    grantable(args).then(|| (host_of(args), terminal_of(args)))
}

/// Why this call may not be asked about at all, or `None`. Checked before a card is made and again
/// in the tool.
pub fn refusal(args: &Value) -> Option<String> {
    if crate::host_update::acting_for_another(args) {
        return Some(
            "Only the owner's own chat can use a terminal on a computer, not a helper, a team or a connector."
                .into(),
        );
    }
    let action = action_of(args);
    if !["open", "type", "keys", "read", "list", "close"].contains(&action.as_str()) {
        return Some("action is open, type, keys, read, list or close.".into());
    }
    let host = host_of(args);
    let plain_host = host.chars().count() <= MAX_HOST_CHARS
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    if !plain_host || (host.is_empty() && action != "list") {
        return Some("Name the computer (host), as host_list shows it.".into());
    }
    let name = terminal_of(args);
    if name.chars().count() > MAX_NAME_CHARS
        || !name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return Some(format!(
            "terminal is a short name of your own for it, at most {MAX_NAME_CHARS} lowercase letters, digits and dashes, such as phone."
        ));
    }
    match action.as_str() {
        "open" => refused_folder(&arg_str(args, "cwd")),
        "type" => refused_text(&text_of(args)),
        "keys" => refused_keys(&keys_of(args)),
        _ => None,
    }
}

fn refused_folder(cwd: &str) -> Option<String> {
    let bad = !cwd.is_empty()
        && (!cwd.starts_with('/')
            || cwd.chars().count() > MAX_PATH_CHARS
            || cwd.chars().any(char::is_control)
            || hq_db::tasks::has_hidden_chars(cwd));
    bad.then(|| {
        "cwd is the full path of a folder on that computer. Leave it out for the home folder."
            .into()
    })
}

fn refused_text(text: &str) -> Option<String> {
    if text.trim().is_empty() {
        return Some(
            "text is the line to type; Enter is pressed after it. To press Enter alone use action keys with [\"enter\"]."
                .into(),
        );
    }
    if text.chars().count() > MAX_TEXT_CHARS {
        return Some(format!(
            "That is longer than {MAX_TEXT_CHARS} characters, too long to read on a card. Put a long script in a file and run the file."
        ));
    }
    // A tab completes a word, so what runs would not be what the card shows.
    if text
        .split('\n')
        .any(|l| l.chars().any(char::is_control) || hq_db::tasks::has_hidden_chars(l))
    {
        return Some(
            "The text has a control or invisible character in it. The owner cannot see what they would approve."
                .into(),
        );
    }
    if text.split_whitespace().any(looks_like_credential) {
        return Some(
            "Part of the text looks like a password or token. Never type a secret: the computer's own logins are used. When a secret has to reach the computer, ask for it with secret_request, or ask the owner to type it into this terminal in the desktop app."
                .into(),
        );
    }
    if let Some(why) = crate::host_run::recovery_words::refusal(&["sh", "-c", text]) {
        return Some(why);
    }
    let words = tokens(text);
    let has = |pair: [&str; 2]| words.windows(2).any(|w| w == pair);
    if words.iter().any(|w| w == "gh") && has(["pr", "merge"]) {
        return Some(
            "Merge pull requests with pr_merge: its card shows what GitHub reports for each one, which a line of text cannot."
                .into(),
        );
    }
    None
}

fn refused_keys(keys: &[String]) -> Option<String> {
    let known = |k: &String| {
        NAMED_KEYS.contains(&k.as_str())
            || ANSWER_KEYS.contains(&k.as_str())
            || k.len() == 1 && k.chars().all(|c| c.is_ascii_digit())
            || k.strip_prefix("ctrl+")
                .is_some_and(|l| l.len() == 1 && l.chars().all(|c| c.is_ascii_lowercase()))
    };
    if keys.is_empty() || keys.len() > MAX_KEYS || !keys.iter().all(known) {
        return Some(format!(
            "keys is 1 to {MAX_KEYS} of: enter, esc, tab, space, backspace, delete, the arrows, home, end, pageup, pagedown, ctrl+<letter>, a digit, y, n or q. Type anything else with action type."
        ));
    }
    None
}

/// The words of a line wherever they stand: in quotes, after a pipe, as an argument of another
/// program. Lowercase, a path cut to its last part.
fn tokens(text: &str) -> Vec<String> {
    text.split(|c: char| c.is_whitespace() || "'\"`;|&(){}<>$,".contains(c))
        .filter(|w| !w.is_empty())
        .map(|w| w.rsplit('/').next().unwrap_or(w).to_ascii_lowercase())
        .collect()
}

/// Words that ask every time wherever they stand in a line, so `adb shell rm` and `ssh air 'rm x'`
/// ask like `rm`. The reason follows "HQ asks because".
const EVERY_TIME: &[(&[&str], &str)] = &[
    (
        &[
            "rm",
            "rmdir",
            "unlink",
            "shred",
            "dd",
            "wipefs",
            "fdisk",
            "sfdisk",
            "parted",
            "diskutil",
            "mkfs",
            "format",
            "uninstall",
            "wipe",
            "wipe-data",
            "erase",
            "erase-flash",
            "erase-region",
        ],
        "it can delete or erase something",
    ),
    (
        &["sudo", "su", "doas", "pkexec"],
        "it asks for more rights than you normally have",
    ),
    (
        &["reboot", "shutdown", "poweroff", "halt"],
        "it can switch something off or restart it",
    ),
    (
        &[
            "burn-efuse",
            "burn-key",
            "burn-bit",
            "espefuse",
            "espefuse.py",
            "write-protect-efuse",
            "read-protect-efuse",
        ],
        "it can change a chip in a way that can never be undone",
    ),
    (
        &[
            "scp", "sftp", "ftp", "nc", "ncat", "netcat", "socat", "telnet",
        ],
        "it can send something to another computer",
    ),
    (
        &["mail", "mailx", "sendmail", "osascript", "isms", "sendto"],
        "it can send a message to someone",
    ),
    (&["publish"], "it can make something public"),
];

/// Parts of a line that ask every time, in lowercase.
const EVERY_TIME_PARTS: &[(&str, &str)] = &[
    ("factory_reset", "it can erase a phone"),
    ("master_clear", "it can erase a phone"),
    ("pm clear", "it can erase an app's data"),
    ("smsto:", "it can send a message to someone"),
    ("sms:", "it can send a message to someone"),
    ("tel:", "it can call someone"),
    ("action.call", "it can call someone"),
    ("action.send", "it can send a message to someone"),
    ("/dev/block", "it can write over a disk"),
    ("of=/dev/", "it can write over a disk"),
];

/// `gh <thing> <verb>` that only reads.
const GH_READS: &[&str] = &["view", "list", "status", "diff", "checks"];

/// Programs that run whatever is piped into them.
const RUNS_INPUT: &[&str] = &[
    "sh", "bash", "zsh", "dash", "ksh", "fish", "python", "python3", "perl", "ruby", "node",
];

/// Why this call asks however the owner allowed typing, or `None`. Follows "HQ asks because".
pub fn asks_every_time(args: &Value) -> Option<&'static str> {
    if action_of(args) != "type" {
        return None;
    }
    let text = text_of(args).replace("\\\n", "");
    // `!!` and `!git` run a line from the history; a final backslash waits for the next call.
    if text.lines().any(|l| l.trim_start().starts_with('!')) || text.ends_with('\\') {
        return Some("HQ cannot tell from the words what it would run");
    }
    // Quotes and backslashes inside a word do not hide it: `r\m` and `"r"m` are `rm`.
    let bare: String = text
        .chars()
        .filter(|c| !"\\'\"".contains(*c))
        .collect::<String>();
    let words: Vec<String> = tokens(&text).into_iter().chain(tokens(&bare)).collect();
    // `esptool.py erase_flash` and `esptool erase-flash` are the same command.
    let is = |w: &str, listed: &str| w.replace('_', "-") == listed || w == listed;
    for (listed, why) in EVERY_TIME {
        if words.iter().any(|w| {
            listed.iter().any(|l| is(w, l)) || w.starts_with("mkfs.") && listed.contains(&"mkfs")
        }) {
            return Some(why);
        }
    }
    let lower = bare.to_ascii_lowercase();
    if let Some((_, why)) = EVERY_TIME_PARTS.iter().find(|(p, _)| lower.contains(p)) {
        return Some(why);
    }
    let pair = |a: &str, b: &str| words.windows(2).any(|w| w[0] == a && w[1] == b);
    if words.iter().any(|w| w == "fastboot")
        && words
            .iter()
            .any(|w| matches!(w.as_str(), "oem" | "flashing" | "unlock" | "-w"))
    {
        return Some("it can unlock or erase a phone");
    }
    if words.iter().any(|w| w == "git") && words.iter().any(|w| w == "push") {
        return Some("it can send your work to a server");
    }
    if let Some(at) = words.iter().position(|w| w == "gh")
        && !words[at..]
            .iter()
            .take(4)
            .any(|w| GH_READS.contains(&w.as_str()))
    {
        return Some("it can change something on GitHub as you");
    }
    if pair("security", "find-generic-password") || pair("security", "find-internet-password") {
        return Some("it can read your saved passwords");
    }
    let names_a_secret = |w: &str| {
        w.split(['/', '=', ':', '@'])
            .filter(|c| !matches!(*c, ".git" | ".config"))
            .any(|c| !c.is_empty() && crate::host_run::probe::sensitive_name(c))
    };
    if bare.split_whitespace().any(names_a_secret) {
        return Some("it names a file or folder that holds secrets");
    }
    let piped_into_a_shell = bare.split('|').skip(1).any(|part| {
        let first = tokens(part).into_iter().next().unwrap_or_default();
        RUNS_INPUT.contains(&first.as_str())
    });
    if piped_into_a_shell {
        return Some("part of what it runs is not in the words");
    }
    // The readers the helper policies use, for what the words alone do not show.
    if command_policy::runs_elevated(&text) {
        return Some("HQ cannot tell from the words what it would run");
    }
    if command_policy::sends_data_out(&text) {
        return Some("it connects to another computer or sends something out");
    }
    match command_policy::losing(&text) {
        Losing::Verb(_) => Some("it can delete, overwrite or stop something"),
        Losing::Unreadable => Some("part of what it runs is not in the words"),
        Losing::No => None,
    }
}

/// The facts a card shows in place of the raw arguments. The text is whole, never cut.
pub fn summary(args: &Value) -> Option<Vec<(&'static str, String)>> {
    let what = match action_of(args).as_str() {
        "type" => ("Types", text_of(args)),
        "keys" => ("Presses", keys_of(args).join(", ")),
        _ => return None,
    };
    Some(vec![
        ("Computer", host_of(args)),
        ("Terminal", terminal_of(args)),
        what,
    ])
}

/// What the owner is told the call does, from the arguments alone.
pub fn describe(args: &Value) -> Option<String> {
    if !needs_yes(args) {
        return None;
    }
    let (host, name) = (host_of(args), terminal_of(args));
    let what = match action_of(args).as_str() {
        "type" => format!(
            "This types the text below into the terminal {name} on {host} and presses Enter:\n\n{}",
            text_of(args)
                .lines()
                .map(|l| format!("    {l}"))
                .collect::<Vec<_>>()
                .join("\n")
        ),
        _ => format!(
            "This presses {} in the terminal {name} on {host}.",
            keys_of(args).join(", ")
        ),
    };
    let why = match asks_every_time(args) {
        Some(why) => format!("HQ asks because {why}. A line like this asks every time."),
        None => "You can allow typing in this terminal for eight hours instead of approving each \
                 line. A line that deletes, sends something out, asks for more rights or cannot be \
                 undone still asks, as far as HQ can tell from its words, and so does everything \
                 while this chat has just read a web page, a mail or another outside text."
            .to_string(),
    };
    Some(format!(
        "{what}\n\n{why}\n\nThe terminal is your own shell on that computer: it has your logins and \
         no sandbox, and what is already running in it (a phone's shell, another computer) is what \
         receives the text. You can watch it, or take it over, in the desktop app."
    ))
}
