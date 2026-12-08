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
    pub command: String,
}

/// `ps -A -o pid=,ppid=,command=`: one process per line, the command line last.
pub fn parse_ps(out: &str) -> Vec<Proc> {
    out.lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let pid = parts.next()?.parse().ok()?;
            let ppid = parts.next()?.parse().ok()?;
            // The command is whatever follows the two numbers.
            let (_, after_pid) = line.trim_start().split_once(char::is_whitespace)?;
            let (_, command) = after_pid.trim_start().split_once(char::is_whitespace)?;
            let command = command.trim().to_string();
            Some(Proc { pid, ppid, command })
        })
        .collect()
}

/// The running processes. Empty when `ps` cannot run, which shows no agents rather than an error.
pub fn scan() -> Vec<Proc> {
    Command::new("ps")
        .args(["-A", "-o", "pid=,ppid=,command="])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| parse_ps(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default()
}

/// The agent kind a command line is, as the host's rule files name it.
pub fn kind_of(command: &str) -> Option<&'static str> {
    let mut words = command.split_whitespace();
    let program = words.next()?;
    let name = program.rsplit('/').next().unwrap_or(program);
    let by_name = |n: &str| match n {
        "claude" | "claude-code" => Some("claude"),
        "codex" => Some("codex"),
        "opencode" => Some("opencode"),
        "copilot" => Some("copilot"),
        "hermes" => Some("hermes"),
        "pi" => Some("pi"),
        "agy" => Some("antigravity"),
        _ => None,
    };
    if let Some(kind) = by_name(name) {
        return Some(kind);
    }
    // The native Claude Code install keeps each version as a file named for it.
    if program.contains("/claude/versions/") {
        return Some("claude");
    }
    // A script run by node or bun: look at the script's path, not the rest of the arguments.
    if matches!(name, "node" | "bun" | "deno") {
        let script = words.find(|w| !w.starts_with('-'))?;
        if script.contains("@anthropic-ai/claude-code") {
            return Some("claude");
        }
        if script.contains("@openai/codex") {
            return Some("codex");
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
    fn ps_lines_become_processes() {
        let out = "    1     0 /sbin/launchd\n  412   1 /bin/zsh -l\n 5120 412 claude --dangerously-skip-permissions\n";
        let procs = parse_ps(out);
        assert_eq!(procs.len(), 3);
        assert_eq!(
            procs[2],
            Proc {
                pid: 5120,
                ppid: 412,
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

    #[test]
    fn programs_that_only_mention_an_agent_are_not() {
        for command in [
            "/bin/zsh -l",
            "vim claude.md",
            "grep claude notes.txt",
            "node server.js --name claude",
            "tail -f /var/log/claude/output.log",
            "",
        ] {
            assert_eq!(kind_of(command), None, "{command}");
        }
    }

    #[test]
    fn an_agent_is_found_under_the_shell_that_started_it_and_only_there() {
        let procs = parse_ps(
            "10 1 /bin/zsh -l\n11 10 node /x/launcher.js\n12 11 claude\n20 1 /bin/zsh -l\n21 20 vim a.txt\n30 1 claude\n",
        );
        let roots = BTreeMap::from([("t1".to_string(), 10), ("t2".to_string(), 20)]);
        let got = kinds(&procs, &roots);
        assert_eq!(got.get("t1"), Some(&"claude"));
        assert_eq!(got.get("t2"), None, "a claude elsewhere is not t2's");
    }

    #[test]
    fn a_shell_that_became_the_agent_counts() {
        let procs = parse_ps("10 1 claude\n");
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
