//! The looks one of HQ's own turns (a watch, a routine, a Drive or follow-up turn) may run with
//! nobody to ask.
//!
//! Narrower than what needs no card in a chat the owner is in, because no one sees the call as it
//! is made: facts about the computer, and files and git history inside a work folder. Nothing here
//! reaches the network or uses a login: `gh` stays with the owner, and so does running a program to
//! ask for its version or help.

use serde_json::Value;

use super::{ProbeKind, is_work_folder, local_look, probe, read_only_probe, words};

/// The fixed programs that only report on the computer itself.
const FACTS: &[&str] = &[
    "pwd", "whoami", "hostname", "date", "df", "uptime", "arch", "sw_vers", "id", "uname", "which",
];

/// Whether `args` is a look such a turn may run. The folder, and every path written in full, must
/// lie in a work folder (`work_roots` adds the owner's own to the usual places).
pub fn background_look(args: &Value, work_roots: &[String]) -> bool {
    let args = probe::in_folder(args);
    let Some(argv) = words(&args) else {
        return false;
    };
    let inside = |dir: &str| is_work_folder(dir, work_roots);
    if local_look(&args) {
        let cwd = args.get("cwd").and_then(Value::as_str).unwrap_or_default();
        return inside(cwd)
            && argv
                .iter()
                .skip(1)
                .all(|w| !w.starts_with('/') || inside(w));
    }
    read_only_probe(&args) == Some(ProbeKind::Static)
        && argv.first().is_some_and(|p| FACTS.contains(&p.as_str()))
}

#[cfg(test)]
mod tests {
    use super::background_look;
    use serde_json::json;

    fn call(argv: &[&str], cwd: &str) -> serde_json::Value {
        json!({ "argv": argv, "cwd": cwd })
    }

    #[test]
    fn looks_inside_work_folders_and_facts_about_the_computer() {
        let work = "/Users/alice/Developer/app";
        for argv in [
            &["ls"][..],
            &["git", "status"],
            &["git", "-C", "/Users/alice/Developer/other", "branch"],
            &["cat", "src/main.rs"],
            &["head", "-n", "5", "/Users/alice/Developer/app/README.md"],
            &["df", "-h"],
            &["uptime"],
            &["which", "cargo"],
        ] {
            assert!(background_look(&call(argv, work), &[]), "{argv:?}");
        }
        let own = vec!["/Users/alice/work".to_string()];
        assert!(background_look(
            &call(&["ls"], "/Users/alice/work/app"),
            &own
        ));
    }

    #[test]
    fn elsewhere_the_network_and_other_programs_stay_with_the_owner() {
        let work = "/Users/alice/Developer/app";
        for (argv, cwd) in [
            (&["ls"][..], "/Users/alice/Downloads"),
            (&["ls", "/Users/alice/Documents"], work),
            (&["git", "-C", "/Users/alice/notes", "log"], work),
            (&["gh", "pr", "view", "3"], work),
            (&["widgetctl", "--version"], work),
            (&["cargo", "--version"], work),
            (&["cat", "../secrets"], work),
            (&["cargo", "test"], work),
        ] {
            assert!(!background_look(&call(argv, cwd), &[]), "{argv:?} in {cwd}");
        }
    }
}
