//! Commands a policy allows only inside the session's folder.
//!
//! A file edit inside the folder is allowed (`edits: folder`), so a command that does no more than
//! an edit there (`mkdir`, `touch`, `cp`, `mv` on paths inside it) asks no more of the owner. The
//! patterns of `allow` name leading words only and cannot look at a path, so these commands are
//! listed apart (`in_folder`) and judged here, with the session's folder in hand. Anything this
//! cannot read with certainty is left to the owner: a path that leaves the folder or cannot be
//! placed (`$HOME`, `~`, a substitution), a flag it does not know, a redirect, or a `cd` earlier
//! in the line that would change where a relative path points.

use super::{Command, Edits, Line, Policy, within};

/// Where a command runs: the session's folder, and the directory it is in when that is known.
#[derive(Debug, Clone, Copy)]
pub struct Place<'a> {
    pub folder: &'a str,
    pub base: Option<&'a str>,
}

/// The commands whose paths are all of their arguments that are not flags.
const KNOWN: &[&str] = &["mkdir", "touch", "cp", "mv"];

/// Flags that change nothing about which paths are touched. Never `-t` or `-T` (a target
/// directory), `-s` or `-l` (links), `-m` (a value that is not a path) or a long flag.
const SAFE_FLAGS: &str = "pvnfiraRuc";

/// Whether `entry` is a command this module knows how to read the paths of.
pub(super) fn validate(entry: &str) -> Result<(), String> {
    if KNOWN.contains(&entry) {
        Ok(())
    } else {
        Err(format!(
            "'{entry}' cannot be limited to the session's folder; the commands that can are {}",
            KNOWN.join(", ")
        ))
    }
}

/// Whether `cmd`, one command of `line` (`text`), is on the policy's `in_folder` list and names
/// only paths inside the folder of `place`.
pub(super) fn allows(
    policy: &Policy,
    cmd: &Command,
    line: &Line,
    text: &str,
    place: Option<Place<'_>>,
) -> bool {
    let Some(place) = place else { return false };
    if !policy.in_folder.iter().any(|c| *c == cmd.words[0])
        || !KNOWN.contains(&cmd.words[0].as_str())
    {
        return false;
    }
    if policy.edits == Edits::Deny || cmd.elevated || cmd.wrapped || line.hidden {
        return false;
    }
    // Output may go anywhere, and a cd moves where a relative path points.
    if text.contains(['>', '<'])
        || line
            .commands
            .iter()
            .any(|c| matches!(c.words[0].as_str(), "cd" | "pushd" | "popd"))
    {
        return false;
    }
    let mut paths = 0;
    for arg in cmd.words[1..].iter().chain(&cmd.rest) {
        if let Some(flags) = arg.strip_prefix('-').filter(|f| !f.is_empty()) {
            if flags.starts_with('-') || !flags.chars().all(|c| SAFE_FLAGS.contains(c)) {
                return false;
            }
            continue;
        }
        if arg.is_empty() || arg.contains(['$', '`', '~', '\n']) {
            return false;
        }
        if !within(arg, place.folder, place.base) {
            return false;
        }
        paths += 1;
    }
    paths > 0
}

#[cfg(test)]
mod tests {
    use super::super::{BUILDER, Decision, resolve};
    use super::*;
    use std::collections::BTreeMap;

    const FOLDER: &str = "/work/app";

    fn builder() -> Policy {
        resolve(BUILDER, &BTreeMap::new()).unwrap().unwrap()
    }

    fn at(p: &Policy, cmd: &str) -> &'static str {
        let place = Place {
            folder: FOLDER,
            base: Some(FOLDER),
        };
        p.decide_in(cmd, Some(place)).as_str()
    }

    #[test]
    fn file_commands_inside_the_folder_ask_nothing_more_than_an_edit_there() {
        let b = builder();
        for ok in [
            "mkdir -p target/out",
            "mkdir /work/app/docs/new",
            "touch notes.txt",
            "cp -r src/a src/b",
            "mv old.txt new.txt",
            "mkdir out && cargo build",
            "cp Cargo.toml /work/app/Cargo.toml.bak",
        ] {
            assert_eq!(at(&b, ok), "allow", "{ok}");
        }
    }

    #[test]
    fn a_path_that_leaves_the_folder_or_cannot_be_placed_goes_to_the_owner() {
        let b = builder();
        for asks in [
            "mkdir /etc/x",
            "touch ../elsewhere",
            "cp secrets.txt /tmp/leak",
            "cp /home/me/.ssh/id_ed25519 key",
            "mv a.txt ~/a.txt",
            "mkdir $HOME/x",
            "mkdir \"$(pwd)/x\"",
            "touch `pwd`/x",
            "mkdir",
            "cp -t /tmp a.txt",
            "cp --target-directory=/tmp a.txt",
            "mkdir -m 755 x",
            "cp -s a.txt b.txt",
            "touch a > /etc/hosts",
            "cd /tmp && touch a",
            "cd .. && mkdir x",
            "sudo mkdir x",
            "nice mkdir x",
        ] {
            assert_eq!(at(&b, asks), "escalate", "{asks}");
        }
    }

    #[test]
    fn without_a_folder_the_command_goes_to_the_owner() {
        let b = builder();
        assert_eq!(b.decide("mkdir out").as_str(), "escalate");
    }

    #[test]
    fn a_deny_still_wins_and_a_policy_without_edits_allows_none_of_it() {
        let mut p = builder();
        p.deny.push("mkdir".into());
        assert_eq!(at(&p, "mkdir out"), "deny");
        let mut p = builder();
        p.edits = Edits::Deny;
        assert_eq!(at(&p, "mkdir out"), "escalate");
        let verifier = resolve("verifier", &BTreeMap::new()).unwrap().unwrap();
        assert_eq!(at(&verifier, "mkdir out"), "deny");
    }

    #[test]
    fn the_rule_names_what_allowed_it_and_the_list_is_checked() {
        let b = builder();
        let place = Place {
            folder: FOLDER,
            base: None,
        };
        match b.decide_in("touch a", Some(place)) {
            Decision::Allow { rule } => assert!(rule.contains("touch"), "{rule}"),
            other => panic!("{other:?}"),
        }
        let bad = BTreeMap::from([(
            "mine".to_string(),
            super::super::PolicyConfig {
                in_folder: vec!["rm".into()],
                ..Default::default()
            },
        )]);
        assert!(resolve("mine", &bad).unwrap_err().contains("'rm'"));
    }

    #[test]
    fn a_narrower_policy_cannot_start_a_worker_that_may_do_more() {
        let b = builder();
        let mut narrow = builder();
        narrow.in_folder.clear();
        assert!(narrow.no_wider_than(&b));
        assert!(
            !b.no_wider_than(&narrow),
            "the worker could mkdir, the lead could not"
        );
    }
}
