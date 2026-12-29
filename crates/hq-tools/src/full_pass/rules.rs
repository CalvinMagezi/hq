//! What a full pass still asks about, judged from the words of a command or of a typed line, with
//! the lists the Skip permissions switch uses ([`crate::skip_permissions::judge`]) as they read
//! after outside text, plus merging code and tapping a phone by hand. Reading words is a guard
//! against a slip and the plain form of an attack, not a wall: a script written to a file first
//! hides what it does. `docs/security/FULL_PASS.md` says so.

use serde_json::{Value, json};

use crate::skip_permissions::{Verdict, judge};
use crate::skip_rules::{Lines, Step};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Check {
    Run,
    /// Waits for one yes; the words finish "this waits for you because it ...".
    Ask(&'static str),
    /// Never runs, and nobody is asked.
    Refuse(&'static str),
}

pub(super) fn command(cwd: &str, argv: &[String]) -> Check {
    check("host_run", &json!({ "cwd": cwd, "argv": argv }))
}

pub(super) fn line(typed: &str) -> Check {
    check("host_terminal", &json!({ "text": typed }))
}

fn check(tool: &str, args: &Value) -> Check {
    match judge(tool, false, args, true, None) {
        Verdict::Refuse(why) => Check::Refuse(why),
        Verdict::Hold(step) => Check::Ask(match step {
            Step::Money => "spends money",
            Step::Message => "reaches other people in your name",
            Step::CalendarDelete => "deletes a calendar event",
            Step::KeysOut => "could send a key or a login off the computer",
            Step::DeleteOutside => "deletes something outside a project",
            Step::HqSecurity => "touches HQ's own files or what starts by itself",
        }),
        Verdict::Run => {
            let lines = Lines::of(tool, args);
            if lines.taps_a_phone() {
                Check::Ask("taps a phone by command, which could press a button meant for you")
            } else if merges(&lines) {
                Check::Ask("merges code into a main branch")
            } else {
                Check::Run
            }
        }
    }
}

/// A pull request merged, or a push straight to a main branch.
fn merges(lines: &Lines) -> bool {
    lines.any(|program, rest| {
        let words: Vec<&str> = rest.iter().map(String::as_str).collect();
        match program {
            "gh" => match words.as_slice() {
                ["pr", "merge", ..] => true,
                ["api", rest @ ..] => rest.iter().any(|w| {
                    let w = w.to_ascii_lowercase();
                    w.ends_with("/merge")
                        || w.ends_with("/merges")
                        || w.contains("mergepullrequest")
                        || w.contains("automerge")
                }),
                _ => false,
            },
            "git" => {
                let Some(at) = words.iter().position(|w| *w == "push") else {
                    return false;
                };
                words[at + 1..].iter().any(|w| {
                    let to = w.rsplit(':').next().unwrap_or(w);
                    let to = to.trim_start_matches('+').trim_start_matches("refs/heads/");
                    matches!(to, "main" | "master")
                })
            }
            _ => false,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| w.to_string()).collect()
    }

    #[test]
    fn ordinary_work_runs() {
        for words in [
            &["cargo", "test"][..],
            &["bash"],
            &["bash", "-lc", "cd app && npm run build"],
            &["rm", "-rf", "dist"],
            &["git", "push", "origin", "feature/x"],
            &["adb", "devices"],
            &["gh", "pr", "create", "--fill"],
            &["gh", "api", "repos/o/r/pulls/3"],
            &["sudo", "apt-get", "install", "-y", "ripgrep"],
        ] {
            assert_eq!(
                command("/home/alice/code/app", &argv(words)),
                Check::Run,
                "{words:?}"
            );
        }
        for typed in ["", "y", "cargo build", "git status"] {
            assert_eq!(line(typed), Check::Run, "{typed}");
        }
    }

    #[test]
    fn what_cannot_be_taken_back_or_reaches_others_waits() {
        for words in [
            &["gh", "pr", "merge", "12", "--squash"][..],
            &["gh", "api", "-X", "PUT", "repos/o/r/pulls/3/merge"],
            &["git", "push", "origin", "HEAD:main"],
            &["git", "-C", "app", "push", "origin", "master"],
            &["bash", "-lc", "gh pr merge 3"],
            &["adb", "shell", "input", "tap", "1", "2"],
            &["cat", "~/.hq/config.yaml"],
            &["rm", "-rf", "/var/lib/thing"],
            &["gws", "calendar", "events", "delete"],
        ] {
            let got = command("/home/alice/code/app", &argv(words));
            assert!(matches!(got, Check::Ask(_)), "{words:?}: {got:?}");
        }
        assert!(matches!(line("gh pr merge 3"), Check::Ask(_)));
    }

    #[test]
    fn wiping_a_disk_is_never_run() {
        let got = command("~", &argv(&["rm", "-rf", "/"]));
        assert!(matches!(got, Check::Refuse(_)), "{got:?}");
    }
}
