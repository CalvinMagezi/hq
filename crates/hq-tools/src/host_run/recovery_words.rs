//! Kibiina commands that would put a recovery phrase, a passphrase or a hub's secret line into a
//! command's output, or take one as input. `host_run` hands output to the model and keeps it in the
//! chat, and those words open everything the circle holds, so they are not run for anyone: the
//! owner types them in a terminal of their own. No card helps, so none is raised. A line typed with
//! `host_terminal` is read the same way, since its screen comes back to the chat too.

use super::everyday::{commands, shell_line};

/// Kibiina's options that are followed by a value, so the value is not read as the command.
const TAKES_A_VALUE: &[&str] = &[
    "--home",
    "--folder",
    "--label",
    "--store-hint",
    "--card",
    "--from",
    "--out",
    "--pin",
    "--hub",
    "--role",
    "--kinds",
    "--file",
    "--every",
    "--dir",
    "--address",
    "--owner",
    "--expect",
    "--listen",
    "--app",
    "--key",
    "--version",
];

/// Programs that only start the one named after them.
const WRAPPERS: &[&str] = &[
    "env",
    "nohup",
    "nice",
    "timeout",
    "time",
    "command",
    "sudo",
    "stdbuf",
    "caffeinate",
    "xargs",
];

/// Why `argv` is not run, when it is one of those commands.
pub(crate) fn refusal<S: AsRef<str>>(argv: &[S]) -> Option<String> {
    let argv: Vec<&str> = argv.iter().map(AsRef::as_ref).collect();
    let lines = match shell_line(&argv) {
        Some(line) => commands(line),
        None => vec![argv],
    };
    lines.iter().find_map(|words| of_one(words))
}

fn bare(word: &str) -> &str {
    let word = word.trim_matches(['"', '\'']);
    word.rsplit('/').next().unwrap_or(word)
}

/// The words after `kibiina`, when that is the program this command runs.
fn kibiina_args<'a, 'b>(words: &'b [&'a str]) -> Option<&'b [&'a str]> {
    let at = words.iter().position(|w| bare(w) == "kibiina")?;
    let only_starters = words[..at].iter().all(|w| {
        w.starts_with('-') || w.contains('=') || w.parse::<u32>().is_ok() || {
            WRAPPERS.contains(&bare(w))
        }
    });
    only_starters.then(|| &words[at + 1..])
}

fn of_one(words: &[&str]) -> Option<String> {
    let rest = kibiina_args(words)?;
    let mut said = Vec::new();
    let mut flags = Vec::new();
    let mut at = 0;
    while at < rest.len() && rest[at] != "--" {
        let word = rest[at].trim_matches(['"', '\'']);
        if word.starts_with('-') {
            flags.push(word);
            at += usize::from(TAKES_A_VALUE.contains(&word));
        } else {
            said.push(word);
        }
        at += 1;
    }
    let why = match said.as_slice() {
        ["init" | "setup" | "new-words", ..] => "prints the recovery words",
        ["restore" | "restore-test", ..] => "takes the recovery words",
        ["app", "key", "new" | "change" | "lock", ..] => "asks for a passphrase or prints a key",
        ["link", ..] => "takes the hub's secret line",
        ["hub", ..] if flags.contains(&"--show-line") || !flags.contains(&"--no-line") => {
            "prints the hub's secret line (to run a hub from here, add --no-line)"
        }
        _ => return None,
    };
    Some(format!(
        "Nothing was run: `kibiina {}` {why}, and a command's output comes into this chat, where those words must never be. Ask the owner to run it in a terminal on that computer themselves.",
        said.first().copied().unwrap_or_default()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_that_carry_the_words_are_not_run() {
        for argv in [
            vec!["kibiina", "init", "farm"],
            vec!["/usr/local/bin/kibiina", "setup"],
            vec!["kibiina", "--home", "/srv/k", "new-words"],
            vec!["kibiina", "restore", "--show"],
            vec!["kibiina", "restore-test"],
            vec!["kibiina", "app", "key", "new", "publisher.key"],
            vec!["kibiina", "link", "some-line"],
            vec!["kibiina", "hub", "--lan"],
            vec!["kibiina", "hub", "--show-line", "--no-line"],
            vec!["timeout", "60", "kibiina", "init", "farm"],
            vec!["sh", "-c", "cd /tmp && kibiina init farm"],
            vec!["bash", "-lc", "K=1 ~/bin/kibiina setup"],
        ] {
            assert!(refusal(&argv).is_some(), "{argv:?}");
        }
    }

    #[test]
    fn everyday_kibiina_work_and_talk_about_it_are_left_alone() {
        for argv in [
            vec!["kibiina", "status"],
            vec!["kibiina", "sync"],
            vec!["kibiina", "doctor", "--hub"],
            vec!["kibiina", "--folder", "setup", "sync"],
            vec!["kibiina", "db", "restore", "kennel", "copy.db"],
            vec!["kibiina", "db", "keep", "kennel", "--sqlite", "app.db"],
            vec!["kibiina", "app", "serve", "--app", "site"],
            vec!["kibiina", "add", "note", "init"],
            vec!["kibiina", "hub", "--no-line", "--every", "60"],
            vec!["grep", "-rn", "kibiina init", "docs"],
            vec!["echo", "kibiina", "init"],
            vec!["git", "commit", "-m", "explain kibiina setup"],
        ] {
            assert_eq!(refusal(&argv), None, "{argv:?}");
        }
    }
}
