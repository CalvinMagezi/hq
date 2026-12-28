//! Which pane has an agent in it. A person starts `claude` in a shell by hand, so the host cannot
//! know from how the pane was started; the process list can. Each pane's shell is the root of a tree
//! of processes, and a program in that tree that is a known agent names the kind the host should read
//! the pane's screen as (`agent.set_detect`). Reads only names and parent ids: `ps` is asked for the
//! command line, of which only the program and, for a script run by `node`, its path are looked at.

use std::collections::{BTreeMap, HashMap};
use std::process::{Command, Stdio};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proc {
    pub pid: u32,
    pub ppid: u32,
    /// In the terminal's foreground: what the shell is running now, not a helper it keeps.
    pub foreground: bool,
    pub command: String,
}

/// `ps -A -o pid=,ppid=,stat=,command=`: one process per line, the command line last.
pub fn parse_ps(out: &str) -> Vec<Proc> {
    out.lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let pid = parts.next()?.parse().ok()?;
            let ppid = parts.next()?.parse().ok()?;
            let foreground = parts.next()?.contains('+');
            // The command is whatever follows the three columns.
            let mut command = line.trim_start();
            for _ in 0..3 {
                command = command.split_once(char::is_whitespace)?.1.trim_start();
            }
            let command = command.trim_end().to_string();
            Some(Proc {
                pid,
                ppid,
                foreground,
                command,
            })
        })
        .collect()
}

/// The running processes. Empty when `ps` cannot run, which shows no agents rather than an error.
pub fn scan() -> Vec<Proc> {
    Command::new("ps")
        .args(["-A", "-o", "pid=,ppid=,stat=,command="])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| parse_ps(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default()
}

/// Program names that are a coding agent, and the kind each is. The kind is the id the host's
/// rule files use (`agy` is `antigravity`), or, for an agent with no rule file yet, the id the
/// sidebar draws it by. Only names an agent's own installer puts on the path: `antigravity` alone
/// is the editor's launcher, not the terminal agent, so it is not here.
const PROGRAMS: &[(&str, &str)] = &[
    ("claude", "claude"),
    ("claude-code", "claude"),
    ("codex", "codex"),
    ("opencode", "opencode"),
    ("copilot", "copilot"),
    ("github-copilot", "copilot"),
    ("hermes", "hermes"),
    ("pi", "pi"),
    ("agy", "antigravity"),
    ("cursor-agent", "cursor"),
    ("gemini", "gemini"),
    ("aider", "aider"),
    ("kimi", "kimi"),
    ("qwen", "qwen"),
];

/// Packages whose script path says which agent runs under `node`, `bun` or `deno`.
const PACKAGES: &[(&str, &str)] = &[
    ("@anthropic-ai/claude-code", "claude"),
    ("@openai/codex", "codex"),
    ("@github/copilot", "copilot"),
    ("@google/gemini-cli", "gemini"),
    ("opencode-ai", "opencode"),
    ("/cursor-agent/", "cursor"),
];

/// Programs that run a script named in their arguments.
fn runs_scripts(name: &str) -> bool {
    matches!(name, "node" | "bun" | "deno" | "python" | "uv")
        || name
            .strip_prefix("python")
            .is_some_and(|v| !v.is_empty() && v.chars().all(|c| c.is_ascii_digit() || c == '.'))
}

fn by_name(name: &str) -> Option<&'static str> {
    PROGRAMS.iter().find(|(n, _)| *n == name).map(|(_, k)| *k)
}

/// The agent kind a command line is, as the host's rule files name it.
pub fn kind_of(command: &str) -> Option<&'static str> {
    let mut words = command.split_whitespace();
    let program = words.next()?;
    let name = program.rsplit('/').next().unwrap_or(program);
    if let Some(kind) = by_name(name) {
        return Some(kind);
    }
    // The native Claude Code install keeps each version as a file named for it.
    if program.contains("/claude/versions/") {
        return Some("claude");
    }
    // Cursor's installer keeps each version in its own folder, with a bundled node inside.
    if program.contains("/cursor-agent/versions/") {
        return Some("cursor");
    }
    // A script run by an interpreter: look at the script's path, not the rest of the arguments.
    if runs_scripts(name) {
        let script = words.find(|w| !w.starts_with('-'))?;
        if let Some((_, kind)) = PACKAGES.iter().find(|(p, _)| script.contains(p)) {
            return Some(kind);
        }
        let base = script.rsplit('/').next().unwrap_or(script);
        return by_name(base);
    }
    None
}

/// An agent found under a pane's shell: its kind, its own process and the command line it runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub kind: &'static str,
    pub pid: u32,
    pub command: String,
}

/// For each pane, the agent running under its root process, if any. A process is under a root
/// when it is the root or one of its descendants.
pub fn agents_in(procs: &[Proc], roots: &BTreeMap<String, u32>) -> BTreeMap<String, Found> {
    let mut children: HashMap<u32, Vec<&Proc>> = HashMap::new();
    for p in procs {
        children.entry(p.ppid).or_default().push(p);
    }
    let by_pid: HashMap<u32, &Proc> = procs.iter().map(|p| (p.pid, p)).collect();
    let mut found = BTreeMap::new();
    for (pane, root) in roots {
        let mut queue = vec![*root];
        let mut seen = 0usize;
        while let Some(pid) = queue.pop() {
            seen += 1;
            if seen > 500 {
                break;
            }
            if let Some((kind, p)) = by_pid
                .get(&pid)
                .and_then(|p| kind_of(&p.command).map(|k| (k, *p)))
            {
                found.insert(
                    pane.clone(),
                    Found {
                        kind,
                        pid: p.pid,
                        command: p.command.clone(),
                    },
                );
                break;
            }
            queue.extend(children.get(&pid).into_iter().flatten().map(|p| p.pid));
        }
    }
    found
}

/// For each pane, the agent kind running under its root process, if any.
pub fn kinds(procs: &[Proc], roots: &BTreeMap<String, u32>) -> BTreeMap<String, &'static str> {
    agents_in(procs, roots)
        .into_iter()
        .map(|(pane, f)| (pane, f.kind))
        .collect()
}

/// What each pane's shell is running now, by name: the first foreground process under it. Only the program's
/// name, and a script's for an interpreter, never an argument, which may hold a secret.
pub fn programs(procs: &[Proc], roots: &BTreeMap<String, u32>) -> BTreeMap<String, String> {
    roots
        .iter()
        .filter_map(|(pane, shell)| {
            let child = procs
                .iter()
                .filter(|p| p.ppid == *shell && p.foreground)
                .min_by_key(|p| p.pid)?;
            Some((pane.clone(), program_name(&child.command)?))
        })
        .collect()
}

/// A name fit to show: letters, digits, `.`, `_` and `-`. A process may write anything over its own
/// command line, so what is not a plain name is left out.
fn plain_name(word: &str) -> Option<&str> {
    let name = word.rsplit('/').next()?.trim_start_matches('-');
    let plain = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
    (!name.is_empty() && name.len() <= 40 && name.chars().all(plain)).then_some(name)
}

fn program_name(command: &str) -> Option<String> {
    let mut words = command.split_whitespace();
    let name = plain_name(words.next()?)?;
    let script = match runs_scripts(name) {
        true => words.find(|w| !w.starts_with('-')).and_then(plain_name),
        false => None,
    };
    Some(match script {
        Some(script) => format!("{name} {script}"),
        None => name.to_string(),
    })
}

/// The folder a process is in now, which is not where its pane started when the person has `cd`ed
/// since. `/proc` where there is one, `lsof` on a Mac. None when neither can say.
pub fn cwd_of(pid: u32) -> Option<std::path::PathBuf> {
    if let Ok(p) = std::fs::read_link(format!("/proc/{pid}/cwd")) {
        return Some(p);
    }
    let out = Command::new("lsof")
        .args(["-a", "-p", &pid.to_string(), "-d", "cwd", "-Fn"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .find_map(|l| l.strip_prefix('n').map(std::path::PathBuf::from))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shell_says_the_program_it_runs_and_no_argument_of_it() {
        let procs = parse_ps(
            "  10 1 Ss /bin/zsh -l\n  9 10 S /opt/theme/statusd\n  11 10 S+ npm run dev --token=abc\n  20 1 Ss /bin/zsh -l\n  21 20 S+ /usr/bin/python3 -u /srv/app/manage.py runserver\n  30 1 Ss+ /bin/zsh -l\n  31 30 S /opt/theme/statusd\n  40 1 Ss /bin/zsh -l\n  41 40 S+ key=abc:def\n",
        );
        let roots: BTreeMap<String, u32> = [("a", 10), ("b", 20), ("c", 30), ("d", 40)]
            .into_iter()
            .map(|(p, pid)| (p.to_string(), pid))
            .collect();
        let got = programs(&procs, &roots);
        assert_eq!(got.get("a").map(String::as_str), Some("npm"));
        assert_eq!(got.get("b").map(String::as_str), Some("python3 manage.py"));
        assert_eq!(got.get("c"), None);
        assert_eq!(got.get("d"), None);
    }

    #[test]
    fn ps_lines_become_processes() {
        let out = "    1     0 Ss /sbin/launchd\n  412   1 S  /bin/zsh -l\n 5120 412 R+ claude --dangerously-skip-permissions\n";
        let procs = parse_ps(out);
        assert_eq!(procs.len(), 3);
        assert_eq!(
            procs[2],
            Proc {
                pid: 5120,
                ppid: 412,
                foreground: true,
                command: "claude --dangerously-skip-permissions".into()
            }
        );
        assert!(parse_ps("garbage\n\n  x y z\n").is_empty());
    }

    #[test]
    fn the_programs_that_are_agents() {
        for (command, kind) in [
            ("claude", "claude"),
            ("/Users/me/.local/bin/claude --resume", "claude"),
            (
                "/Users/me/.local/share/claude/versions/2.1.337 --x",
                "claude",
            ),
            (
                "node /usr/lib/node_modules/@anthropic-ai/claude-code/cli.js",
                "claude",
            ),
            ("node --no-warnings /opt/bin/codex", "codex"),
            ("bun /x/node_modules/@openai/codex/bin/codex.js", "codex"),
            ("/opt/homebrew/bin/opencode", "opencode"),
        ] {
            assert_eq!(kind_of(command), Some(kind), "{command}");
        }
    }

    /// Every agent HQ knows by name, as `ps` shows it on a Mac. The mark in the sidebar is only as
    /// right as this table: Antigravity once showed Claude's face.
    #[test]
    fn each_agent_is_its_own_kind() {
        for (command, kind) in [
            ("agy", "antigravity"),
            (
                "/Users/me/.local/bin/agy --dangerously-skip-permissions",
                "antigravity",
            ),
            (
                "node /Users/me/.gemini/antigravity-cli/bin/agy",
                "antigravity",
            ),
            ("/Users/me/.local/bin/cursor-agent", "cursor"),
            (
                "/Users/me/.local/share/cursor-agent/versions/2025.11.06/node /Users/me/.local/share/cursor-agent/versions/2025.11.06/index.js",
                "cursor",
            ),
            (
                "node /opt/homebrew/lib/node_modules/@google/gemini-cli/dist/index.js",
                "gemini",
            ),
            ("/opt/homebrew/bin/gemini", "gemini"),
            (
                "node /opt/homebrew/lib/node_modules/@github/copilot/index.js",
                "copilot",
            ),
            ("copilot --allow-all-tools", "copilot"),
            (
                "node /usr/lib/node_modules/opencode-ai/bin/opencode",
                "opencode",
            ),
            (
                "/Library/Frameworks/Python.framework/Versions/3.12/bin/python3.12 /Users/me/.local/bin/aider --model x",
                "aider",
            ),
            ("python3 /Users/me/.local/bin/kimi", "kimi"),
            ("/opt/homebrew/bin/hermes", "hermes"),
            ("pi --continue", "pi"),
            ("qwen", "qwen"),
        ] {
            assert_eq!(kind_of(command), Some(kind), "{command}");
        }
    }

    #[test]
    fn the_antigravity_editor_is_not_the_terminal_agent() {
        for command in [
            "/Applications/Antigravity.app/Contents/MacOS/Electron",
            "/usr/local/bin/antigravity .",
            "/Applications/Antigravity.app/Contents/Resources/app/bin/antigravity",
        ] {
            assert_eq!(kind_of(command), None, "{command}");
        }
    }

    #[test]
    fn programs_that_only_mention_an_agent_are_not() {
        for command in [
            "/bin/zsh -l",
            "vim claude.md",
            "grep claude notes.txt",
            "node server.js --name claude",
            "tail -f /var/log/claude/output.log",
            "python3 manage.py runserver --name aider",
            "vim gemini.txt",
            "node server.js",
            "",
        ] {
            assert_eq!(kind_of(command), None, "{command}");
        }
    }

    #[test]
    fn an_agent_is_found_under_the_shell_that_started_it_and_only_there() {
        let procs = parse_ps(
            "10 1 S+ /bin/zsh -l\n11 10 S+ node /x/launcher.js\n12 11 S+ claude\n20 1 S+ /bin/zsh -l\n21 20 S+ vim a.txt\n30 1 S+ claude\n",
        );
        let roots = BTreeMap::from([("t1".to_string(), 10), ("t2".to_string(), 20)]);
        let got = kinds(&procs, &roots);
        assert_eq!(got.get("t1"), Some(&"claude"));
        assert_eq!(got.get("t2"), None, "a claude elsewhere is not t2's");
    }

    #[test]
    fn a_shell_that_became_the_agent_counts() {
        let procs = parse_ps("10 1 S+ claude\n");
        let roots = BTreeMap::from([("t1".to_string(), 10)]);
        assert_eq!(kinds(&procs, &roots).get("t1"), Some(&"claude"));
    }

    #[test]
    fn the_real_process_list_can_be_read() {
        // `ps` exists on every machine this runs on; the test only needs this process in it.
        let me = std::process::id();
        assert!(scan().iter().any(|p| p.pid == me));
    }
}
