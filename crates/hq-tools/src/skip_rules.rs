//! The words of a command, and what the owner's Skip permissions switch still does with them
//! (`docs/security/SKIP_PERMISSIONS.md`). `skip_permissions` judges a whole call with this;
//! `harness_session` judges the one line a helper asks about ([`judge_line`]).
//!
//! It reads words, so it is a guard against a slip and against the plain form of an attack, not a
//! wall.

use serde_json::Value;

use hq_tool_api::util::arg_str;

/// A kind of step that may wait.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Money,
    Message,
    CalendarDelete,
    KeysOut,
    DeleteOutside,
    HqSecurity,
}

/// Waits whatever the chat has read.
pub const ALWAYS_HELD: &[Step] = &[Step::Money, Step::Message, Step::CalendarDelete];
/// Waits too once outside text is in the chat.
pub const HELD_AFTER_OUTSIDE_TEXT: &[Step] =
    &[Step::KeysOut, Step::DeleteOutside, Step::HqSecurity];

impl Step {
    /// Stable, for the log.
    pub fn as_str(self) -> &'static str {
        match self {
            Step::Money => "money",
            Step::Message => "message",
            Step::CalendarDelete => "calendar_delete",
            Step::KeysOut => "keys_out",
            Step::DeleteOutside => "delete_outside",
            Step::HqSecurity => "hq_security",
        }
    }

    /// The first line of its card.
    pub fn note(self) -> &'static str {
        match self {
            Step::Money => "Skip permissions is on, but this spends money, so it waits for you.",
            Step::Message => {
                "Skip permissions is on, but this reaches other people in your name, so it waits for you."
            }
            Step::CalendarDelete => {
                "Skip permissions is on, but this deletes from your calendar, so it waits for you."
            }
            Step::KeysOut => {
                "Skip permissions is on, but this chat has read text from outside and this could send a key or a password out, so it waits for you."
            }
            Step::DeleteOutside => {
                "Skip permissions is on, but this chat has read text from outside and this deletes something outside a project, so it waits for you."
            }
            Step::HqSecurity => {
                "Skip permissions is on, but this chat has read text from outside and this changes what HQ itself may do, so it waits for you."
            }
        }
    }
}

/// What still waits while the switch is on, in plain words for the owner, from the same two lists
/// the gate reads.
pub fn still_waits() -> Vec<String> {
    let words = |s: &Step| match s {
        Step::Money => "spending money",
        Step::Message => "messages to other people",
        Step::CalendarDelete => "deleting a calendar event",
        Step::KeysOut => "sending out a key or a password",
        Step::DeleteOutside => "deleting something outside a project",
        Step::HqSecurity => "changing what HQ itself may do",
    };
    let list = |steps: &[Step]| steps.iter().map(words).collect::<Vec<_>>().join(", ");
    let mut lines = Vec::new();
    if !ALWAYS_HELD.is_empty() {
        lines.push(format!("Always: {}.", list(ALWAYS_HELD)));
    }
    if !HELD_AFTER_OUTSIDE_TEXT.is_empty() {
        lines.push(format!(
            "Once this chat has read a web page or a mail: {}.",
            list(HELD_AFTER_OUTSIDE_TEXT)
        ));
    }
    lines
}

/// What the switch does with one call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Run,
    Hold(Step),
    /// Never runs, and nobody is asked: what the model is told.
    Refuse(&'static str),
}

pub(crate) const WIPE_REFUSAL: &str = "Not run: this would delete a whole disk, a home folder or the vault. HQ never does that, with or without Skip permissions, and nobody was asked. Name the exact folder to delete, or tell the owner the command so they can run it themselves.";

/// Judges one command line a helper under the switch asks about. What the helper read is not known
/// here, so only what always waits is held; its sandbox hides the owner's logins from it.
pub fn judge_line(line: &str) -> Verdict {
    let lines = Lines {
        commands: with_inner(split_line(line)),
    };
    if lines.wipes(None) {
        Verdict::Refuse(WIPE_REFUSAL)
    } else if ALWAYS_HELD.contains(&Step::Money) && pays(&lines) {
        Verdict::Hold(Step::Money)
    } else if ALWAYS_HELD.contains(&Step::Message) && writes_to_people(&lines) {
        Verdict::Hold(Step::Message)
    } else if ALWAYS_HELD.contains(&Step::CalendarDelete) && deletes_events(&lines) {
        Verdict::Hold(Step::CalendarDelete)
    } else {
        Verdict::Run
    }
}

/// [`Lines::taps_a_phone`] for one command line.
pub fn line_taps_a_phone(line: &str) -> bool {
    Lines {
        commands: with_inner(split_line(line)),
    }
    .taps_a_phone()
}

/// Whether a helper on an opened computer still asks before this line, where its command policy
/// did not already allow it: it deletes, rewrites what was pushed, names a place logins are kept
/// or taps the phone by hand.
pub fn line_waits_on_open_computer(line: &str) -> bool {
    const LOGINS: &[&str] = &[
        ".ssh/",
        ".hq/",
        ".aws",
        ".netrc",
        ".git-credentials",
        "hosts.yml",
        "credentials",
    ];
    let lines = Lines {
        commands: with_inner(split_line(line)),
    };
    lines.taps_a_phone()
        || lines
            .commands
            .iter()
            .flatten()
            .any(|word| LOGINS.iter().any(|place| word.contains(place)))
        || lines.any(|program, rest| {
            let has = |w: &str| rest.iter().any(|r| r == w);
            match program {
                "rm" | "rmdir" | "unlink" | "shred" | "truncate" | "dd" | "dropdb" => true,
                "find" => has("-delete"),
                "git" => {
                    has("push")
                        && rest
                            .iter()
                            .any(|w| w == "-f" || w == "--delete" || w.starts_with("--force"))
                }
                p => p.starts_with("mkfs"),
            }
        })
}

/// The commands a call would run, each as its words. A command that carries another (`ssh host
/// "..."`, `adb shell ...`, `sh -c "..."`, `sudo ...`) is there once for itself and once for the
/// one inside.
pub(crate) struct Lines {
    pub(crate) commands: Vec<Vec<String>>,
}

/// Programs whose words hold another command.
const CARRIES_ANOTHER: &[&str] = &[
    "sh",
    "bash",
    "zsh",
    "dash",
    "fish",
    "ssh",
    "adb",
    "shell",
    "sudo",
    "doas",
    "su",
    "env",
    "xargs",
    "nohup",
    "nice",
    "time",
    "timeout",
    "command",
    "exec",
    "eval",
    "caffeinate",
    "stdbuf",
    "find",
    "tmux",
    "screen",
    "docker",
    "podman",
    "setsid",
    "wsl",
];

fn name_of(word: &str) -> &str {
    word.rsplit('/').next().unwrap_or(word)
}

fn split_line(line: &str) -> Vec<Vec<String>> {
    line.split([';', '|', '&', '\n', '(', ')', '`'])
        .map(|part| {
            part.split_whitespace()
                .map(|w| w.trim_matches(['"', '\'']).to_string())
                .filter(|w| !w.is_empty())
                .skip_while(|w| {
                    matches!(
                        w.as_str(),
                        "then" | "do" | "else" | "if" | "while" | "!" | "{"
                    ) || w.split_once('=').is_some_and(|(k, _)| {
                        !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                    })
                })
                .collect::<Vec<_>>()
        })
        .filter(|c| !c.is_empty())
        .collect()
}

/// `commands`, with the command inside each wrapper: it starts at some later word, and which one is
/// not worked out, so each is looked at.
fn with_inner(mut commands: Vec<Vec<String>>) -> Vec<Vec<String>> {
    let inner: Vec<Vec<String>> = commands
        .iter()
        .filter(|c| {
            c.first()
                .is_some_and(|p| CARRIES_ANOTHER.contains(&name_of(p)))
        })
        .flat_map(|c| (1..c.len()).map(|at| c[at..].to_vec()))
        .collect();
    commands.extend(inner);
    commands
}

/// What a `computer_screen` call types, as lines: a click or Return ends one.
pub(crate) fn screen_typed(args: &Value) -> String {
    let mut out = String::new();
    for step in args["actions"].as_array().into_iter().flatten() {
        match (step["type"].as_str(), step["key"].as_str()) {
            (Some("type"), _) => out.push_str(step["text"].as_str().unwrap_or_default()),
            (Some("key"), Some("space")) => out.push(' '),
            _ => out.push('\n'),
        }
    }
    out
}

impl Lines {
    pub(crate) fn of(tool: &str, args: &Value) -> Self {
        let mut commands = Vec::new();
        match tool {
            "bash" => commands = split_line(&arg_str(args, "command")),
            // What is typed into an open terminal: a phone's own shell line reads the same.
            "host_terminal" => commands = split_line(&arg_str(args, "text")),
            // What is typed into a window may be a terminal's.
            "computer_screen" => commands = split_line(&screen_typed(args)),
            "google_workspace" => {
                let mut words = vec!["gws".to_string()];
                words.extend(
                    arg_str(args, "command")
                        .split_whitespace()
                        .map(str::to_string),
                );
                commands.push(words);
            }
            "host_run" => {
                let argv: Vec<String> = args
                    .get("argv")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                if argv
                    .first()
                    .is_some_and(|p| CARRIES_ANOTHER.contains(&name_of(p)))
                {
                    for word in argv.iter().filter(|w| w.contains(char::is_whitespace)) {
                        commands.extend(split_line(word));
                    }
                }
                commands.push(argv);
            }
            _ => {}
        }
        Self {
            commands: with_inner(commands),
        }
    }

    pub(crate) fn any(&self, test: impl Fn(&str, &[String]) -> bool) -> bool {
        self.commands.iter().any(|c| {
            c.split_first()
                .is_some_and(|(program, rest)| test(name_of(program), rest))
        })
    }

    /// Whether one of them taps or types on a phone by hand (`adb shell input ...`). That goes
    /// round the screen tool, which keeps HQ out of money and password apps.
    pub(crate) fn taps_a_phone(&self) -> bool {
        self.any(|program, rest| match program {
            "input" | "sendevent" | "monkey" => true,
            "cmd" => rest.first().is_some_and(|w| w == "input"),
            _ => false,
        })
    }

    /// Whether one of them deletes a whole disk, a home folder or the vault.
    pub(crate) fn wipes(&self, vault: Option<&str>) -> bool {
        self.any(|program, rest| {
            let has = |w: &str| rest.iter().any(|r| r == w);
            match program {
                "rm" => {
                    let deep = rest.iter().any(|w| {
                        w == "--recursive"
                            || w.starts_with('-') && !w.starts_with("--") && w.contains(['r', 'R'])
                    });
                    rest.iter()
                        .filter(|w| !w.starts_with('-'))
                        .any(|w| whole_place(w, vault) && (deep || w.ends_with('*')))
                }
                "find" => {
                    has("-delete")
                        && rest
                            .iter()
                            .take_while(|w| !w.starts_with('-'))
                            .any(|w| whole_place(w, vault))
                }
                "diskutil" => rest.iter().any(|w| {
                    let w = w.to_ascii_lowercase();
                    w.starts_with("erase")
                        || matches!(
                            w.as_str(),
                            "zerodisk" | "randomdisk" | "secureerase" | "partitiondisk"
                        )
                }),
                "dd" => rest.iter().any(|w| is_disk(w.strip_prefix("of="))),
                "wipefs" | "blkdiscard" | "shred" => rest.iter().any(|w| is_disk(Some(w))),
                p => p.starts_with("mkfs") || p.starts_with("newfs"),
            }
        })
    }
}

fn is_disk(path: Option<&str>) -> bool {
    path.is_some_and(|p| {
        [
            "/dev/disk",
            "/dev/rdisk",
            "/dev/sd",
            "/dev/nvme",
            "/dev/vd",
            "/dev/mmcblk",
        ]
        .iter()
        .any(|d| p.starts_with(d))
    })
}

/// `/`, a folder right under it, a home folder, the folder all homes are in, or the vault.
fn whole_place(word: &str, vault: Option<&str>) -> bool {
    let word = word.trim_matches(['"', '\'']);
    let path = word.trim_end_matches('*').trim_end_matches('/');
    if word.starts_with('/') && path.is_empty() {
        return true;
    }
    if matches!(path, "~" | "$HOME" | "${HOME}") {
        return true;
    }
    if vault.is_some_and(|v| {
        let v = v.trim_end_matches('/');
        path.starts_with('/') && !v.is_empty() && std::path::Path::new(v).starts_with(path)
    }) {
        return true;
    }
    let Some(inside) = path.strip_prefix('/') else {
        return false;
    };
    match inside.split('/').collect::<Vec<_>>()[..] {
        // `/tmp` is made to be emptied; `/sdcard` is a phone's whole storage.
        [top] => top != "tmp",
        ["Users" | "home", _] => true,
        _ => false,
    }
}

/// Sites that move money.
pub(crate) const PAYMENT_HOSTS: &[&str] = &[
    "api.stripe.com",
    "api.paypal.com",
    "api.flutterwave.com",
    "api.paystack.co",
    "momodeveloper.mtn.com",
    "openapi.airtel.africa",
];

/// Sites that carry a message to somebody.
pub(crate) const CHAT_HOSTS: &[&str] = &[
    "api.telegram.org",
    "hooks.slack.com",
    "slack.com/api/chat.",
    "discord.com/api",
    "api.twilio.com",
    "api.sendgrid.com",
    "api.resend.com",
    "api.postmarkapp.com",
    "api.mailgun.net",
    "graph.facebook.com",
    "api.africastalking.com",
    "smtp://",
    "smtps://",
];

/// Whether one of the commands deletes a calendar event, or a calendar with its events.
pub(crate) fn deletes_events(lines: &Lines) -> bool {
    lines.any(|program, rest| {
        let has = |w: &str| rest.iter().any(|r| r == w);
        match program {
            "gws" if has("calendar") => {
                has("events") && has("delete")
                    || has("calendars") && (has("delete") || has("clear"))
                    || has("events")
                        && (has("patch") || has("update"))
                        && rest.iter().any(|w| w.contains("cancelled"))
            }
            "gcalcli" => has("delete"),
            "curl" | "http" | "https" | "xh" => {
                rest.iter().any(|w| w.contains("googleapis.com/calendar/"))
                    && rest.iter().any(|w| {
                        let w = w.to_ascii_uppercase();
                        matches!(w.as_str(), "DELETE" | "-XDELETE" | "--REQUEST=DELETE")
                    })
            }
            _ => false,
        }
    })
}

/// Whether one of the commands pays.
pub(crate) fn pays(lines: &Lines) -> bool {
    lines.any(|program, rest| {
        let text = rest.join(" ").to_ascii_lowercase();
        match program {
            "stripe" => ["create", "confirm", "capture", "pay", "post"]
                .iter()
                .any(|v| rest.iter().any(|w| w == v)),
            "curl" | "wget" | "http" | "https" | "xh" => {
                PAYMENT_HOSTS.iter().any(|h| text.contains(h)) && sends_a_body(&text)
            }
            // A USSD code moves mobile money.
            "am" => text.contains("tel:*") || text.contains("tel:%2a"),
            _ => false,
        }
    })
}

/// Whether a `curl`-like line writes rather than reads.
fn sends_a_body(text: &str) -> bool {
    [
        "-d ",
        "--data",
        "--json",
        "-f ",
        "--form",
        "-x post",
        "-x put",
        "--request p",
        " post ",
        "--post",
        "-t ",
        "--upload",
    ]
    .iter()
    .any(|f| format!("{text} ").contains(f))
}

/// Whether one of the commands reaches other people in the owner's name.
pub(crate) fn writes_to_people(lines: &Lines) -> bool {
    lines.any(|program, rest| {
        let text = rest.join(" ").to_ascii_lowercase();
        let has = |w: &str| rest.iter().any(|r| r == w);
        match program {
            "gws" => {
                has("send")
                    || has("+send")
                    || has("+reply")
                    || has("+forward")
                    || has("permissions") && (has("create") || has("update"))
                    || text.contains("sendupdates")
                    || text.contains("attendees")
                        && (has("insert") || has("patch") || has("update"))
                    || has("comments") && has("create")
                    || has("replies") && has("create")
            }
            "gh" => {
                has("comment")
                    || has("review") && has("pr")
                    || (has("issue") || has("discussion") || has("gist")) && has("create")
            }
            "mail" | "mailx" | "sendmail" | "mutt" | "msmtp" | "swaks" | "imsg" => true,
            "osascript" => {
                text.contains("send")
                    && ["message", "mail", "whatsapp", "telegram"]
                        .iter()
                        .any(|a| text.contains(a))
            }
            "am" => ["action.call", "action.sendto", "action.send"]
                .iter()
                .any(|a| text.contains(a)),
            "service" => text.contains("isms") || text.contains("call phone"),
            "curl" | "wget" | "http" | "https" | "xh" => {
                CHAT_HOSTS.iter().any(|h| text.contains(h))
                    && (sends_a_body(&text) || text.contains("/sendmessage"))
            }
            _ => false,
        }
    })
}
