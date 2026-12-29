//! One program and its words, as a sentence. A program or a form of it that is not listed is
//! "a program HQ does not know", never a read.

use super::{Act, rank};

pub(super) const CHECK_GITHUB: &str = "check GitHub";

/// Folders whose programs are the ones their name says.
const STANDARD_BINS: &[&str] = &[
    "/bin",
    "/usr/bin",
    "/sbin",
    "/usr/sbin",
    "/usr/local/bin",
    "/opt/homebrew/bin",
];

/// The longest name quoted from a command.
const MAX_NAME: usize = 60;
/// How many names one sentence lists.
const MAX_LISTED: usize = 3;

/// `w` when it can be shown as a name: no spaces and nothing that could pass for HQ's own words.
fn name(w: &str) -> Option<&str> {
    (!w.is_empty()
        && !w.starts_with('-')
        && w.chars().count() <= MAX_NAME
        && w.chars()
            .all(|c| c.is_alphanumeric() || "._-/~@+:=,#".contains(c)))
    .then_some(w)
}

/// A file or folder, by its path, or its last part when the path is long.
fn path(w: &str) -> Option<&str> {
    name(w).or_else(|| w.trim_end_matches('/').rsplit('/').next().and_then(name))
}

fn or<'a>(w: Option<&'a str>, generic: &'a str) -> &'a str {
    w.unwrap_or(generic)
}

/// Up to [`MAX_LISTED`] names, and how many more.
fn listed(words: &[&str], one: &str, many: &str) -> String {
    let shown: Vec<&str> = words
        .iter()
        .take(MAX_LISTED)
        .filter_map(|w| path(w))
        .collect();
    let rest = words.len() - shown.len();
    match (shown.is_empty(), rest) {
        (true, _) if words.len() == 1 => one.to_string(),
        (true, _) => format!("{} {many}", words.len()),
        (false, 0) => shown.join(", "),
        (false, n) => format!("{} and {n} more", shown.join(", ")),
    }
}

/// A file that holds logins or keys, by its name.
fn holds_secrets(w: &str) -> bool {
    let low = w.to_ascii_lowercase();
    low.split('/').any(|part| {
        matches!(
            part,
            ".ssh"
                | ".aws"
                | ".gnupg"
                | ".netrc"
                | ".env"
                | ".npmrc"
                | ".pypirc"
                | ".kube"
                | ".docker"
                | "keychains"
                | "id_rsa"
                | "id_ed25519"
                | "credentials"
                | "credentials.json"
                | "hosts.yml"
        ) || part.starts_with(".env.")
            || part.ends_with(".pem")
            || part.ends_with(".key")
    })
}

fn act(rank: u8, headline: &str, sentence: impl Into<String>) -> Act {
    Act {
        headline: headline.to_string(),
        sentence: sentence.into(),
        rank,
        sure: true,
    }
}

fn unsure(rank: u8, headline: &str, sentence: impl Into<String>) -> Act {
    Act {
        sure: false,
        ..act(rank, headline, sentence)
    }
}

fn look(headline: &str, sentence: impl Into<String>) -> Act {
    act(rank::LOOK, headline, sentence)
}

pub(super) fn writes_file(target: &str) -> Act {
    act(
        rank::CHANGE,
        "write a file",
        format!("Writes to {}.", or(path(target), "a file")),
    )
}

pub(super) fn unnamed() -> Act {
    unsure(
        rank::RUN_CODE,
        "run a script",
        "Runs a program the line does not name.",
    )
}

pub(super) fn hidden_code() -> Act {
    unsure(
        rank::RUN_CODE,
        "run a script",
        "Runs more code that is not written out here.",
    )
}

fn unknown(program: &str) -> Act {
    let sentence = match name(program) {
        Some(p) => format!("Runs {p}, a program HQ does not know."),
        None => "Runs a program HQ does not know.".into(),
    };
    unsure(rank::RUN_CODE, "run a program", sentence)
}

/// The acts of one command.
pub(super) fn read(argv: &[&str]) -> Vec<Act> {
    let Some((program, rest)) = argv.split_first() else {
        return Vec::new();
    };
    let program = match program.rsplit_once('/') {
        None => *program,
        Some((dir, file)) if STANDARD_BINS.contains(&dir) => file,
        // A program somewhere else may be anything, whatever it is called.
        Some(_) => {
            return vec![unsure(
                rank::RUN_CODE,
                "run a program",
                format!("Runs the program at {}.", or(path(program), "a full path")),
            )];
        }
    };
    if matches!(rest, ["--version" | "-V" | "--help"]) {
        return vec![look(
            "check a program",
            match name(program) {
                Some(p) => format!("Checks which {p} is installed."),
                None => "Checks which version of a program is installed.".into(),
            },
        )];
    }
    match program {
        "sudo" | "doas" | "su" => admin(rest),
        "env" if rest.is_empty() => vec![secrets_shown()],
        "printenv" => vec![secrets_shown()],
        "env" => vec![unknown(program)],
        "security" | "pass" | "op" | "gpg" | "ssh-add" => vec![act(
            rank::SECRETS,
            "use your saved logins",
            "Reads or uses saved passwords or keys.",
        )],
        "git" => git(rest),
        "gh" => gh(rest),
        "curl" | "wget" => web(program, rest),
        "ssh" => vec![unsure(
            rank::OTHER_MACHINE,
            "use another computer",
            "Connects to another computer.",
        )],
        "scp" | "rsync" | "sftp" | "ftp" | "nc" | "telnet" => vec![unsure(
            rank::OTHER_MACHINE,
            "use another computer",
            "Copies or sends data between this computer and another.",
        )],
        "rm" | "rmdir" | "unlink" | "shred" | "trash" => delete(rest),
        "dd" => vec![act(
            rank::DELETE,
            "overwrite data",
            "Writes raw data, which can overwrite files or disks.",
        )],
        "xargs" | "nohup" | "time" | "timeout" | "nice" | "watch" => vec![unsure(
            rank::RUN_CODE,
            "run a script",
            "Runs another command, chosen while it runs.",
        )],
        "find" => find(rest),
        "brew" | "apt" | "apt-get" | "pip" | "pip3" | "pipx" | "gem" => packages(rest),
        "npm" | "pnpm" | "yarn" | "bun" | "cargo" | "go" | "uv" => project(program, rest),
        "make" | "just" => vec![unsure(
            rank::RUN_CODE,
            "run a project script",
            match rest.first().and_then(|t| name(t)) {
                Some(t) => format!("Runs the project's \"{t}\" task."),
                None => "Runs the project's own tasks.".into(),
            },
        )],
        "npx" | "bunx" | "uvx" => vec![unsure(
            rank::INSTALL,
            "download and run a program",
            match rest.iter().find_map(|w| name(w)) {
                Some(p) => format!("Downloads {p} if needed and runs it."),
                None => "Downloads a program and runs it.".into(),
            },
        )],
        "python" | "python3" | "node" | "ruby" | "perl" | "deno" | "php" => interpreter(rest),
        "sh" | "bash" | "zsh" | "dash" | "fish" => vec![unsure(
            rank::RUN_CODE,
            "run a script",
            match rest.first().and_then(|w| path(w)) {
                Some(s) => format!("Runs the script {s}."),
                None => "Runs a script.".into(),
            },
        )],
        "osascript" => vec![unsure(
            rank::RUN_CODE,
            "control your apps",
            "Controls apps on the computer with a script.",
        )],
        "open" | "xdg-open" => vec![act(
            rank::OPEN,
            "open something",
            format!(
                "Opens {} on the computer's screen.",
                or(rest.iter().find_map(|w| path(w)), "something")
            ),
        )],
        "kill" | "pkill" | "killall" => vec![act(
            rank::CHANGE,
            "stop a program",
            "Stops a running program.",
        )],
        "launchctl" | "systemctl" | "service" => services(rest),
        "crontab" => vec![match rest {
            ["-l"] => look(
                "check scheduled jobs",
                "Lists the computer's scheduled jobs.",
            ),
            _ => act(
                rank::CHANGE,
                "change scheduled jobs",
                "Changes the computer's scheduled jobs.",
            ),
        }],
        "defaults" => vec![match rest.first() {
            Some(&"read") => look("check settings", "Reads app settings."),
            _ => act(rank::CHANGE, "change settings", "Changes app settings."),
        }],
        "docker" | "podman" | "kubectl" => containers(rest),
        _ => files(program, rest),
    }
}

fn secrets_shown() -> Act {
    act(
        rank::SECRETS,
        "show environment settings",
        "Shows the computer's environment settings, which can include keys.",
    )
}

fn admin(rest: &[&str]) -> Vec<Act> {
    let mut acts = vec![act(
        rank::ADMIN,
        "run something as administrator",
        "Runs with administrator rights, so it can change anything on the computer.",
    )];
    match rest.first() {
        Some(w) if !w.starts_with('-') => acts.extend(read(rest)),
        _ => acts[0].sure = false,
    }
    acts
}

fn delete(rest: &[&str]) -> Vec<Act> {
    let all = rest.iter().any(|w| {
        *w == "--recursive"
            || (w.starts_with('-') && !w.starts_with("--") && w.contains(['r', 'R']))
    });
    let targets: Vec<&str> = rest
        .iter()
        .copied()
        .filter(|w| !w.starts_with('-'))
        .collect();
    let what = if targets.is_empty() {
        "files".to_string()
    } else {
        listed(&targets, "a file", "files")
    };
    let inside = if all { " and everything inside" } else { "" };
    vec![act(
        rank::DELETE,
        "delete files",
        format!("Deletes {what}{inside}."),
    )]
}

fn find(rest: &[&str]) -> Vec<Act> {
    let has = |x: &str| rest.contains(&x);
    if has("-delete") {
        return vec![act(
            rank::DELETE,
            "delete files",
            "Finds files and deletes them.",
        )];
    }
    if rest
        .iter()
        .any(|w| matches!(*w, "-exec" | "-execdir" | "-ok" | "-okdir"))
    {
        return vec![unsure(
            rank::RUN_CODE,
            "run a script",
            "Finds files and runs a command on each.",
        )];
    }
    if rest
        .iter()
        .any(|w| w.starts_with("-fprint") || *w == "-fls")
    {
        return vec![act(
            rank::CHANGE,
            "write a file",
            "Finds files and writes the list to a file.",
        )];
    }
    vec![look("search files", "Looks for files by name.")]
}

/// The programs that read, move and write files.
fn files(program: &str, rest: &[&str]) -> Vec<Act> {
    let args: Vec<&str> = rest
        .iter()
        .copied()
        .filter(|w| !w.starts_with('-'))
        .collect();
    let flag = |short: char, long: &str| {
        rest.iter().any(|w| {
            *w == long
                || w.starts_with(&format!("{long}="))
                || (w.starts_with('-') && !w.starts_with("--") && w.contains(short))
        })
    };
    let secret = args.iter().copied().find(|w| holds_secrets(w));
    let read_of = |headline: &str, sentence: String| match secret {
        Some(s) => act(
            rank::SECRETS,
            "read logins or keys",
            format!(
                "Reads {}, which can hold passwords or keys.",
                or(path(s), "a file")
            ),
        ),
        None => look(headline, sentence),
    };
    let what = |one: &str, many: &str| {
        if args.is_empty() {
            one.to_string()
        } else {
            listed(&args, one, many)
        }
    };
    let one = match program {
        "less" if flag('o', "--log-file") || flag('O', "--LOG-FILE") => writes_file(""),
        "cat" | "head" | "tail" | "less" | "more" | "nl" => {
            if args.is_empty() {
                look("read text", "Reads what the step before prints.")
            } else {
                // A count such as `head -n 20` is not a file.
                let files: Vec<&str> = args
                    .iter()
                    .copied()
                    .filter(|w| !w.bytes().all(|b| b.is_ascii_digit()))
                    .collect();
                if files.is_empty() {
                    look("read text", "Reads what the step before prints.")
                } else {
                    let headline = if files.len() == 1 {
                        "read a file"
                    } else {
                        "read files"
                    };
                    read_of(
                        headline,
                        format!("Reads {}.", listed(&files, "a file", "files")),
                    )
                }
            }
        }
        "ls" | "tree" if program == "tree" && flag('o', "--output") => writes_file(""),
        "ls" | "tree" => read_of(
            "list files",
            format!("Lists {}.", what("the folder", "folders")),
        ),
        "grep" | "egrep" | "fgrep" | "rg" => {
            if rest
                .iter()
                .any(|w| w.starts_with("--pre") || w.starts_with("--hostname-bin"))
            {
                unsure(
                    rank::RUN_CODE,
                    "run a script",
                    "Searches files and runs another program on them.",
                )
            } else {
                read_of("search files", "Searches text in files.".into())
            }
        }
        "wc" => read_of("count text", "Counts lines and words.".into()),
        "sort"
            if flag('o', "--output")
                || rest.iter().any(|w| w.starts_with("--compress-program")) =>
        {
            unsure(
                rank::CHANGE,
                "write a file",
                "Sorts text and writes it to a file.",
            )
        }
        "uniq" if args.len() > 1 => writes_file(args[args.len() - 1]),
        "sort" | "uniq" | "cut" | "tr" | "column" | "jq" | "diff" | "cmp" | "comm" => {
            read_of("read text", "Reads and arranges text.".into())
        }
        "sed" if flag('i', "--in-place") => act(
            rank::CHANGE,
            "change files",
            format!("Edits {}.", or(args.last().and_then(|w| path(w)), "files")),
        ),
        "sed"
            if matches!(rest, ["-n", script, files @ ..]
            if script.chars().all(|c| c.is_ascii_digit() || ",$p;".contains(c))
                && files.iter().all(|f| !f.starts_with('-'))) =>
        {
            read_of("read a file", "Reads part of a file.".into())
        }
        "pwd" | "cd" => look("check the folder", "Shows which folder it is in."),
        "date" if args.iter().all(|w| w.starts_with('+')) && !flag('s', "--set") => {
            look("check the time", "Reads the date and time.")
        }
        "which" | "type" | "command"
            if program != "command" || matches!(rest.first(), Some(&("-v" | "-V"))) =>
        {
            look("check a program", "Checks where a program is installed.")
        }
        "stat" | "du" | "df" | "basename" | "dirname" | "realpath" | "readlink" => {
            read_of("check files", "Reads sizes, names or disk space.".into())
        }
        "file" if !flag('C', "--compile") => {
            read_of("check files", "Checks what kind of file it is.".into())
        }
        "uname" | "sw_vers" | "arch" | "uptime" | "whoami" | "id" | "ps" | "lsof" => {
            look("check the computer", "Reads facts about the computer.")
        }
        "hostname" if args.is_empty() => look("check the computer", "Reads the computer's name."),
        "mkdir" => act(
            rank::CHANGE,
            "make a folder",
            format!("Makes the folder {}.", what("a folder", "folders")),
        ),
        "touch" => act(
            rank::CHANGE,
            "create a file",
            format!("Creates or re-dates {}.", what("a file", "files")),
        ),
        "mv" => act(
            rank::DELETE,
            "move files",
            format!(
                "Moves or renames {}. This can overwrite files.",
                what("files", "files")
            ),
        ),
        "cp" if secret.is_some() => act(
            rank::SECRETS,
            "copy logins or keys",
            "Copies a file that can hold passwords or keys.",
        ),
        "cp" => act(
            rank::CHANGE,
            "copy files",
            format!(
                "Copies {}. This can overwrite files.",
                what("files", "files")
            ),
        ),
        "ln" => act(
            rank::CHANGE,
            "make a link",
            "Makes a link to a file or folder.",
        ),
        "tee" => writes_file(args.first().copied().unwrap_or_default()),
        "chmod" | "chown" | "chgrp" => act(
            rank::CHANGE,
            "change file permissions",
            "Changes who can open or run files.",
        ),
        _ => unknown(program),
    };
    vec![one]
}

fn packages(rest: &[&str]) -> Vec<Act> {
    let words = || rest.iter().copied().filter(|w| !w.starts_with('-'));
    let target = words().nth(1).and_then(name);
    // A flag first may take the next word as its value, so what is asked for is not known.
    let first = words()
        .next()
        .filter(|_| !rest.first().is_some_and(|w| w.starts_with('-')));
    vec![match first {
        Some("list" | "ls" | "info" | "show" | "search" | "outdated" | "deps" | "freeze") => look(
            "check installed software",
            "Lists or checks installed software.",
        ),
        Some("install" | "add" | "reinstall" | "upgrade" | "update") => act(
            rank::INSTALL,
            "install software",
            format!("Installs or updates {}.", or(target, "software")),
        ),
        Some("uninstall" | "remove" | "purge") => act(
            rank::DELETE,
            "remove software",
            format!("Removes {}.", or(target, "software")),
        ),
        _ => unsure(
            rank::INSTALL,
            "change installed software",
            "Manages installed software.",
        ),
    }]
}

/// Package and build tools: looks, installs, and running the project's own code.
fn project(program: &str, rest: &[&str]) -> Vec<Act> {
    let words: Vec<&str> = rest
        .iter()
        .copied()
        .filter(|w| !w.starts_with(['-', '+']))
        .collect();
    let flag_first = rest
        .iter()
        .find(|w| !w.starts_with('+'))
        .is_some_and(|w| w.starts_with('-'));
    let sub = words
        .first()
        .copied()
        .filter(|_| !flag_first)
        .unwrap_or_default();
    let next = words.get(1).and_then(|w| name(w));
    let runs = |headline: &str, sentence: String| act(rank::RUN_CODE, headline, sentence);
    vec![match sub {
        "list" | "ls" | "view" | "info" | "outdated" | "why" | "metadata" | "tree" | "pm" => {
            if sub == "pm" && words.get(1) != Some(&"ls") {
                unsure(
                    rank::INSTALL,
                    "change installed software",
                    "Manages the project's packages.",
                )
            } else {
                look(
                    "check the project's packages",
                    "Lists or checks the project's packages.",
                )
            }
        }
        "install" | "add" | "ci" | "i" | "update" | "upgrade" | "get" | "sync" => act(
            rank::INSTALL,
            "install software",
            "Downloads and installs packages, which can run their own setup code.",
        ),
        "remove" | "uninstall" | "rm" => act(
            rank::CHANGE,
            "remove packages",
            "Removes packages from the project.",
        ),
        "test" | "nextest" => runs(
            "run the tests",
            "Runs the project's tests (its own code).".into(),
        ),
        "build" | "check" | "clippy" => runs(
            "build the project",
            "Builds or checks the project (its own code).".into(),
        ),
        "fmt" => act(
            rank::CHANGE,
            "tidy the code",
            "Reformats the project's code files.",
        ),
        "run" | "exec" | "x" => runs(
            "run a project script",
            match next {
                Some(s) => format!("Runs the project's \"{s}\" script (its own code)."),
                None => "Runs the project's own code.".into(),
            },
        ),
        "publish" => act(
            rank::SEND,
            "publish a package",
            "Publishes a package where others can download it.",
        ),
        _ => unsure(
            rank::RUN_CODE,
            "run a program",
            format!("Runs {program} with options HQ does not know."),
        ),
    }]
}

fn interpreter(rest: &[&str]) -> Vec<Act> {
    let inline = rest
        .iter()
        .any(|w| matches!(*w, "-c" | "-e" | "-p" | "--eval" | "-r"));
    let sentence = match rest
        .iter()
        .find(|w| !w.starts_with('-'))
        .and_then(|w| path(w))
    {
        Some(script) if !inline => format!("Runs the program {script}."),
        _ => "Runs code written into the command.".into(),
    };
    vec![unsure(rank::RUN_CODE, "run a script", sentence)]
}

fn services(rest: &[&str]) -> Vec<Act> {
    vec![match rest.iter().find(|w| !w.starts_with('-')) {
        Some(&("list" | "print" | "status" | "show" | "is-active" | "list-units")) => {
            look("check background services", "Checks background services.")
        }
        _ => act(
            rank::CHANGE,
            "change background services",
            "Starts, stops or changes background services.",
        ),
    }]
}

fn containers(rest: &[&str]) -> Vec<Act> {
    vec![match rest.iter().find(|w| !w.starts_with('-')) {
        Some(&("ps" | "images" | "logs" | "inspect" | "get" | "describe" | "version")) => {
            look("check containers", "Checks containers and their logs.")
        }
        Some(&("rm" | "rmi" | "prune" | "delete")) => act(
            rank::DELETE,
            "delete containers",
            "Deletes containers or what belongs to them.",
        ),
        _ => unsure(
            rank::RUN_CODE,
            "run containers",
            "Starts or changes containers.",
        ),
    }]
}

/// The host of a URL or an `ssh` address, when it is plain.
fn host_of(url: &str) -> Option<&str> {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let host = rest.split(['/', '?', '#']).next()?;
    let host = host.rsplit('@').next()?;
    let host = host.split(':').next()?;
    (host.contains('.') || host == "localhost")
        .then(|| name(host))
        .flatten()
}

fn web(program: &str, rest: &[&str]) -> Vec<Act> {
    let site = or(
        rest.iter()
            .find(|w| w.starts_with("http://") || w.starts_with("https://"))
            .and_then(|u| host_of(u)),
        "a web address",
    );
    let sends = rest.iter().enumerate().any(|(i, w)| {
        let method = match *w {
            "--request" | "--method" => rest.get(i + 1).copied(),
            w if w.starts_with("--request=") || w.starts_with("--method=") => {
                w.split_once('=').map(|(_, m)| m)
            }
            // `-X POST`, `-XPOST` and `-sXPOST`.
            w if w.starts_with('-') && !w.starts_with("--") && w.contains('X') => w
                .split_once('X')
                .map(|(_, m)| m)
                .filter(|m| !m.is_empty())
                .or_else(|| rest.get(i + 1).copied()),
            _ => None,
        };
        method.is_some_and(|m| !matches!(m, "GET" | "HEAD"))
            || [
                "--data",
                "--form",
                "--json",
                "--upload-file",
                "--post-",
                "--body-",
            ]
            .iter()
            .any(|p| w.starts_with(p))
            || (w.starts_with('-')
                && !w.starts_with("--")
                && program == "curl"
                && w.contains(['d', 'F', 'T']))
    });
    let mut acts = vec![if sends {
        act(
            rank::SEND,
            "send data to the web",
            format!("Sends data to {site}."),
        )
    } else {
        act(
            rank::FETCH,
            "download from the web",
            format!("Downloads from {site}."),
        )
    }];
    let saves = program == "wget"
        || rest.iter().any(|w| {
            matches!(*w, "--output" | "--remote-name")
                || (w.starts_with('-') && !w.starts_with("--") && w.contains(['o', 'O']))
        });
    if saves {
        acts.push(act(
            rank::CHANGE,
            "save a file",
            "Saves what it downloads as a file.",
        ));
    }
    if rest
        .iter()
        .any(|w| *w == "-K" || *w == "--config" || w.starts_with('@'))
    {
        acts[0].sure = false;
    }
    acts
}

fn git(rest: &[&str]) -> Vec<Act> {
    let mut rest = rest;
    let mut sure = true;
    loop {
        match rest {
            ["--no-pager", tail @ ..] => rest = tail,
            ["-C", _, tail @ ..] => rest = tail,
            // Settings given here can name programs for git to run.
            ["-c", _, tail @ ..] => {
                sure = false;
                rest = tail;
            }
            [flag, tail @ ..] if flag.starts_with('-') => {
                sure = false;
                rest = tail;
            }
            _ => break,
        }
    }
    let Some((sub, rest)) = rest.split_first() else {
        return vec![unknown("git")];
    };
    if rest.iter().any(|w| {
        [
            "--ext-diff",
            "--open-files-in-pager",
            "--output",
            "--exec",
            "--upload-pack",
            "--receive-pack",
            "--config",
            "--template",
        ]
        .iter()
        .any(|p| w.starts_with(p))
    }) || (*sub == "grep"
        && rest
            .iter()
            .any(|w| w.starts_with('-') && !w.starts_with("--") && w.contains('O')))
    {
        sure = false;
    }
    let mut acts = git_sub(sub, rest);
    for a in &mut acts {
        a.sure &= sure;
    }
    acts
}

fn git_sub(sub: &str, rest: &[&str]) -> Vec<Act> {
    let has = |x: &str| rest.contains(&x);
    let args: Vec<&str> = rest
        .iter()
        .copied()
        .filter(|w| !w.starts_with('-'))
        .collect();
    let first = args.first().copied();
    let named = |i: usize| args.get(i).and_then(|w| name(w));
    let history = |sentence: &str| look("check a project's history", sentence);
    let change = |headline: &str, sentence: String| act(rank::CHANGE, headline, sentence);
    let lose = |headline: &str, sentence: &str| act(rank::DELETE, headline, sentence);
    let one = match sub {
        "status" => history("Checks which files in the project have changed."),
        "log" | "shortlog" | "reflog" if !has("expire") && !has("delete") => {
            history("Reads the project's history of changes.")
        }
        "diff" => history("Reads what changed in the files."),
        "show" | "blame" | "cat-file" => history("Reads a saved change or file from the history."),
        "rev-parse" | "rev-list" | "ls-files" | "ls-tree" | "describe" | "grep" | "merge-base" => {
            history("Reads facts about the project.")
        }
        "ls-remote" => history("Reads which branches the online copy has."),
        "branch" | "tag" => {
            let (kind, delete, edit, create) = if sub == "tag" {
                ("tag", "delete a tag", "change tags", "create a tag")
            } else {
                (
                    "branch",
                    "delete a branch",
                    "change branches",
                    "create a branch",
                )
            };
            if rest.iter().any(|w| matches!(*w, "-d" | "-D" | "--delete")) {
                lose(
                    delete,
                    &format!("Deletes the {kind} {}.", or(named(0), "named")),
                )
            } else if rest.iter().any(|w| {
                matches!(
                    *w,
                    "-u" | "--unset-upstream" | "--edit-description" | "-c" | "-C" | "--copy"
                ) || w.starts_with("--set-upstream")
            }) {
                change(edit, format!("Changes the settings of a {kind}."))
            } else if rest
                .iter()
                .any(|w| matches!(*w, "-m" | "-M" | "-f" | "--force"))
            {
                change(edit, format!("Renames or moves a {kind}."))
            } else if args.is_empty()
                || rest.iter().any(|w| {
                    matches!(*w, "--list" | "-l" | "--show-current")
                        || w.starts_with("--contains")
                        || w.starts_with("--merged")
                        || w.starts_with("--no-merged")
                })
            {
                history(&format!("Lists the project's {kind}es."))
            } else {
                change(
                    create,
                    format!("Creates the {kind} {}.", or(named(0), "named")),
                )
            }
        }
        "remote" => match first {
            None | Some("show" | "get-url") => history("Reads where the online copy lives."),
            _ => change(
                "change a project's links",
                "Changes where the project sends and fetches.".into(),
            ),
        },
        "stash" => match first {
            Some("list" | "show") => history("Reads changes that were set aside."),
            Some("drop" | "clear") => {
                lose("discard changes", "Throws away changes set aside earlier.")
            }
            _ => change(
                "set changes aside",
                "Sets unsaved changes aside, or brings them back.".into(),
            ),
        },
        "config" => {
            if has("--get") || has("--list") || has("-l") || (args.len() == 1 && rest.len() == 1) {
                history("Reads git's settings.")
            } else {
                change("change git settings", "Changes git's settings.".into())
            }
        }
        "fetch" => act(
            rank::FETCH,
            "fetch updates",
            "Gets new history from the online copy. Your files stay as they are.",
        ),
        "pull" => act(
            rank::FETCH,
            "update a project",
            "Brings the latest changes from the online copy into the folder.",
        ),
        "clone" => {
            let repo = first.and_then(repo_of);
            let into = args.get(1).and_then(|w| path(w));
            act(
                rank::FETCH,
                "download a project",
                format!(
                    "Downloads a copy of {} into {}.",
                    or(repo, "a project"),
                    or(into, "a new folder")
                ),
            )
        }
        "init" => change("start a project", "Starts a new git project.".into()),
        "add" => change(
            "prepare a commit",
            "Marks files to go into the next saved change (commit).".into(),
        ),
        "commit" => change(
            "save a commit",
            "Saves a change (commit) in the project on this computer.".into(),
        ),
        "push" => {
            let force = rest.iter().any(|w| {
                matches!(*w, "-f" | "--force" | "--mirror" | "--delete" | "-d")
                    || w.starts_with("--force-with-lease")
                    || w.starts_with('+')
                    || w.starts_with(':')
            });
            let to = match (named(0), named(1)) {
                (Some(remote), Some(branch)) => format!("{branch} on {remote}"),
                _ => "the online copy".into(),
            };
            if force {
                act(
                    rank::DELETE,
                    "force a push",
                    format!("Pushes to {to} in a way that can overwrite or delete what is there."),
                )
            } else {
                act(
                    rank::SEND,
                    "push commits",
                    format!("Sends your saved changes to {to}."),
                )
            }
        }
        "switch" | "checkout" => {
            if has("--") || has(".") || has("-f") || has("--force") || has("--discard-changes") {
                lose("discard changes", "Throws away unsaved changes to files.")
            } else if sub == "checkout" && !has("-b") {
                // `checkout` takes a branch or a file, and the words alone do not say which.
                change(
                    "switch branches",
                    format!(
                        "Checks out {}. If that is a file, unsaved edits to it are lost.",
                        or(named(0), "something")
                    ),
                )
            } else {
                change(
                    "switch branches",
                    format!("Switches the folder to {}.", or(named(0), "another branch")),
                )
            }
        }
        "restore" if has("--staged") && !has("--worktree") => change(
            "prepare a commit",
            "Takes files out of the next commit. The files stay as they are.".into(),
        ),
        "restore" => lose("discard changes", "Throws away unsaved changes to files."),
        "reset" if has("--hard") => lose(
            "discard changes",
            "Throws away unsaved changes and moves the branch back.",
        ),
        "reset" => change(
            "undo a commit",
            "Moves the branch or unmarks files. Files are kept.".into(),
        ),
        "clean" if has("-n") || has("--dry-run") => history("Lists files git does not track."),
        "clean" => lose("delete files", "Deletes files that git does not track."),
        "rebase" => lose("rewrite history", "Rewrites the branch's saved changes."),
        "merge" => change(
            "merge a branch",
            format!(
                "Merges {} into the current branch.",
                or(named(0), "another branch")
            ),
        ),
        "cherry-pick" | "revert" => change(
            "save a commit",
            "Copies or undoes an earlier saved change.".into(),
        ),
        "rm" => lose("delete files", "Deletes files from the project."),
        "mv" => change(
            "move files",
            "Moves or renames files in the project.".into(),
        ),
        "worktree" => match first {
            Some("list") => history("Lists the project's working folders."),
            Some("remove" | "prune") => lose(
                "delete a folder",
                "Removes a working folder of the project.",
            ),
            _ => change(
                "make a folder",
                "Makes another working folder for the project.".into(),
            ),
        },
        _ => unknown("git"),
    };
    vec![one]
}

/// `owner/repository` from a clone address.
fn repo_of(url: &str) -> Option<&str> {
    let path = url
        .strip_prefix("https://github.com/")
        .or_else(|| url.strip_prefix("git@github.com:"))
        .unwrap_or(url);
    name(path.trim_end_matches('/').trim_end_matches(".git"))
}

/// The words of a `gh` call that are not flags or their values, and the repository named.
fn gh_words<'a>(rest: &[&'a str]) -> (Vec<&'a str>, Option<&'a str>) {
    const TAKES_VALUE: &[&str] = &[
        "-R",
        "--repo",
        "--json",
        "-q",
        "--jq",
        "-t",
        "--template",
        "-L",
        "--limit",
        "-s",
        "--state",
        "-S",
        "--search",
        "-b",
        "--branch",
        "-B",
        "--base",
        "-H",
        "--head",
        "-a",
        "--author",
        "--assignee",
        "-l",
        "--label",
        "-w",
        "--workflow",
        "--title",
        "--body",
        "--body-file",
        "--job",
    ];
    let mut words = Vec::new();
    let mut repo = None;
    let mut i = 0;
    while i < rest.len() {
        let w = rest[i];
        if let Some(r) = w.strip_prefix("--repo=") {
            repo = name(r);
        } else if w.starts_with('-') {
            // `--web` and friends take none. `-w` is `--web` on a view and a workflow on a list.
            if TAKES_VALUE.contains(&w) && !(w == "-w" && words.last() == Some(&"view")) {
                if matches!(w, "-R" | "--repo") {
                    repo = rest.get(i + 1).and_then(|r| name(r));
                }
                i += 1;
            }
        } else {
            words.push(w);
        }
        i += 1;
    }
    (words, repo)
}

fn gh(rest: &[&str]) -> Vec<Act> {
    if rest.first() == Some(&"api") {
        return gh_api(&rest[1..]);
    }
    let (words, repo) = gh_words(rest);
    let noun = words.first().copied().unwrap_or_default();
    let verb = words.get(1).copied().unwrap_or_default();
    let number = words
        .get(2)
        .filter(|w| !w.is_empty() && w.bytes().all(|b| b.is_ascii_digit()));
    let of = repo.map(|r| format!(" of {r}")).unwrap_or_default();
    let thing = match noun {
        "pr" => "pull request",
        "issue" => "issue",
        "run" => "test run",
        "release" => "release",
        "repo" => "repository",
        "workflow" => "workflow",
        "secret" => "secret",
        _ => "",
    };
    let which = match number {
        Some(n) => format!("{thing} {n}"),
        None => format!("a {thing}"),
    };
    if noun == "auth" {
        let shows_token = rest.contains(&"--show-token") || verb == "token";
        return vec![if shows_token {
            act(
                rank::SECRETS,
                "show your GitHub key",
                "Shows the key that signs in to GitHub as you.",
            )
        } else if verb == "status" {
            look(CHECK_GITHUB, "Checks which GitHub account is signed in.")
        } else {
            act(
                rank::SECRETS,
                "change your GitHub sign-in",
                "Changes how this computer signs in to GitHub.",
            )
        }];
    }
    if noun == "search" {
        return vec![look(CHECK_GITHUB, "Searches GitHub.")];
    }
    if thing.is_empty() {
        return vec![unsure(
            rank::SEND,
            "use GitHub as you",
            "Does something on GitHub, as you, that HQ does not know.",
        )];
    }
    let web = rest.contains(&"--web") || (verb == "view" && rest.contains(&"-w"));
    let one = match verb {
        "view" | "status" | "checks" | "diff" | "list" | "watch" if web => act(
            rank::OPEN,
            "open a GitHub page",
            "Opens a GitHub page in the computer's browser.",
        ),
        "list" => look(CHECK_GITHUB, format!("Lists the {thing}s{of} on GitHub.")),
        "view" | "status" | "watch" => look(CHECK_GITHUB, format!("Reads {which}{of} on GitHub.")),
        "checks" => look(
            CHECK_GITHUB,
            format!("Reads the test results of {which}{of} on GitHub."),
        ),
        "diff" => look(
            CHECK_GITHUB,
            format!("Reads the changes in {which}{of} on GitHub."),
        ),
        "merge" => act(
            rank::SEND,
            "merge a pull request",
            format!("Merges {which}{of} on GitHub."),
        ),
        "delete" => act(
            rank::DELETE,
            "delete something on GitHub",
            format!("Deletes {which}{of} on GitHub."),
        ),
        "create" => act(
            rank::SEND,
            "create something on GitHub",
            format!("Creates a {thing}{of} on GitHub, as you."),
        ),
        "comment" | "review" => act(
            rank::SEND,
            "comment on GitHub",
            format!("Writes on {which}{of} on GitHub, as you."),
        ),
        "close" | "reopen" | "edit" | "ready" | "run" | "rerun" | "cancel" | "set" | "enable"
        | "disable" | "archive" | "rename" => act(
            rank::SEND,
            "change something on GitHub",
            format!("Changes {which}{of} on GitHub, as you."),
        ),
        "checkout" | "clone" | "download" => act(
            rank::FETCH,
            "download from GitHub",
            format!("Downloads {which}{of} from GitHub into the folder."),
        ),
        _ => unsure(
            rank::SEND,
            "use GitHub as you",
            "Does something on GitHub, as you, that HQ does not know.",
        ),
    };
    vec![one]
}

fn gh_api(rest: &[&str]) -> Vec<Act> {
    let mut method: Option<&str> = None;
    let mut fields = false;
    let mut endpoint = None;
    let mut sure = true;
    let mut i = 0;
    while i < rest.len() {
        let w = rest[i];
        match w {
            "-X" | "--method" => {
                method = rest.get(i + 1).copied();
                i += 1;
            }
            "-f" | "-F" | "--raw-field" | "--field" => {
                fields = true;
                i += 1;
            }
            "--input" => {
                fields = true;
                i += 1;
            }
            "-H" | "--header" | "-q" | "--jq" | "-t" | "--template" | "-p" | "--preview"
            | "--cache" => i += 1,
            "--paginate" | "--slurp" | "--silent" | "-i" | "--include" | "--verbose" => {}
            "--hostname" => {
                sure = false;
                i += 1;
            }
            w if w.starts_with("--method=") => method = w.strip_prefix("--method="),
            w if w.starts_with("-X") => method = w.strip_prefix("-X"),
            w if w.starts_with("-f")
                || w.starts_with("-F")
                || w.starts_with("--field=")
                || w.starts_with("--raw-field=")
                || w.starts_with("--input=") =>
            {
                fields = true;
            }
            w if w.starts_with("--jq=")
                || w.starts_with("--header=")
                || w.starts_with("--template=") => {}
            w if w.starts_with('-') => sure = false,
            w => {
                if endpoint.is_some() {
                    sure = false;
                }
                endpoint.get_or_insert(w);
            }
        }
        i += 1;
    }
    let endpoint = endpoint.unwrap_or_default().trim_start_matches('/');
    // A whole address may name another site.
    sure &= !endpoint.contains("://");
    let parts: Vec<&str> = endpoint
        .split('?')
        .next()
        .unwrap_or_default()
        .split('/')
        .collect();
    let repo = match parts.as_slice() {
        ["repos", owner, repo, ..] => match (name(owner), name(repo)) {
            (Some(o), Some(r)) => Some(format!("{o}/{r}")),
            _ => None,
        },
        _ => None,
    };
    let of = repo.map(|r| format!(" of {r}")).unwrap_or_default();
    let kind = parts.iter().rev().find_map(|p| {
        Some(match *p {
            "pulls" => "pull requests",
            "issues" => "issues",
            "comments" => "comments",
            "reviews" => "reviews",
            "commits" => "saved changes",
            "check-runs" | "check-suites" => "test results",
            "statuses" | "status" => "status reports",
            "deployments" => "deployments",
            "releases" => "releases",
            "runs" | "jobs" => "test runs",
            "branches" => "branches",
            "contents" => "files",
            _ => return None,
        })
    });
    let reading = match method {
        Some(m) => m.eq_ignore_ascii_case("GET"),
        None => !fields,
    };
    let one = if endpoint == "graphql" {
        unsure(
            rank::SEND,
            "use GitHub as you",
            "Sends a GraphQL request to GitHub, which can read or change things.",
        )
    } else if reading {
        look(
            CHECK_GITHUB,
            format!("Reads {}{of} on GitHub.", kind.unwrap_or("information")),
        )
    } else if method.is_some_and(|m| m.eq_ignore_ascii_case("DELETE")) {
        act(
            rank::DELETE,
            "delete something on GitHub",
            format!("Deletes {}{of} on GitHub.", kind.unwrap_or("something")),
        )
    } else {
        act(
            rank::SEND,
            "change something on GitHub",
            format!(
                "Changes {}{of} on GitHub, as you.",
                kind.unwrap_or("something")
            ),
        )
    };
    vec![Act {
        sure: sure && one.sure,
        ..one
    }]
}
