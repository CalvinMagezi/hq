//! "Versions on this Mac": which build each piece that runs here is on, against this app's build,
//! in plain lines. The app, each `hq` copy, the terminal host, the helper host and the MCP
//! connections other tools hold open can each be on a different build; this is where the window
//! says which are, and what moves them (docs/DESKTOP.md, "Everything in step").

use super::channel::{Build, release_number};
use super::files::{self, Runner};
use serde::Serialize;
use serde_json::Value;
use std::ffi::OsString;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mark {
    /// On this app's build.
    Same,
    /// On an older build that nothing has moved: `note` says what will.
    Behind,
    /// On an older build on purpose, until something the owner is doing ends (terminals open,
    /// a tool holding an MCP connection). Not a fault.
    Waiting,
    /// Not running, or not answering.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Line {
    pub what: String,
    pub build: String,
    pub mark: Mark,
    pub note: String,
    /// A button the window can offer for this line (`restart_terminal_host`), when there is one.
    pub action: Option<String>,
    /// How many terminals a restart of this host would end.
    pub open: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Versions {
    /// This app's build, `main.1003`.
    pub app: String,
    pub lines: Vec<Line>,
    /// Every line that runs is on this build.
    pub in_step: bool,
    /// Lines that need something done (a copy the next Update replaces, a host not answering).
    pub behind: usize,
    /// Lines that wait on purpose and catch up by themselves.
    pub waiting: usize,
}

/// What the lines are measured from. Each host is `(name, its host.status, if it answered)`.
pub struct Probe<'a> {
    pub run: &'a dyn Runner,
    pub home: &'a Path,
    pub configured: Option<&'a Path>,
    pub build: &'a Build,
    pub hosts: Vec<(&'static str, Option<Value>)>,
    pub now: i64,
}

impl Line {
    fn new(
        what: impl Into<String>,
        build: impl Into<String>,
        mark: Mark,
        note: impl Into<String>,
    ) -> Self {
        Self {
            what: what.into(),
            build: build.into(),
            mark,
            note: note.into(),
            action: None,
            open: None,
        }
    }
}

fn sha7(sha: &str) -> &str {
    sha.get(..7).unwrap_or(sha)
}

/// The label for what a `--version` line says, `main.1003` or its first word.
fn label_of(out: &str) -> String {
    out.split(|c: char| c.is_whitespace() || c == '(' || c == ')')
        .find_map(|w| release_number(w).map(|n| format!("main.{n}")))
        .unwrap_or_else(|| out.trim().chars().take(40).collect())
}

fn is_this_build(out: &str, b: &Build) -> bool {
    match (&b.version, &b.git_sha) {
        (Some(v), Some(s)) => out.contains(v.as_str()) && out.contains(sha7(s)),
        _ => false,
    }
}

pub fn collect(p: &Probe) -> Versions {
    let mut lines = vec![Line::new("App", p.build.label(), Mark::Same, "")];
    let mut newest_hq: Option<i64> = None;
    for (path, _) in files::hq_targets(p.home, p.configured) {
        let name = path
            .strip_prefix(p.home)
            .map(|r| format!("~/{}", r.display()))
            .unwrap_or_else(|_| path.display().to_string());
        let out = p
            .run
            .run(&path, &[OsString::from("--version")])
            .unwrap_or_default();
        let same = is_this_build(&out, p.build);
        if let Ok(m) = std::fs::metadata(&path).and_then(|m| m.modified()) {
            let t = m
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as i64);
            newest_hq = Some(newest_hq.map_or(t, |n| n.max(t)));
        }
        lines.push(Line::new(
            format!("hq at {name}"),
            if out.is_empty() {
                "does not answer".to_string()
            } else {
                label_of(&out)
            },
            if out.is_empty() {
                Mark::Unknown
            } else if same {
                Mark::Same
            } else {
                Mark::Behind
            },
            if same || out.is_empty() {
                ""
            } else {
                "The next Update replaces this copy."
            },
        ));
    }
    for (name, status) in &p.hosts {
        lines.push(host_line(name, status.as_ref(), p.build));
    }
    if let Some(mcp) = mcp_line(p, newest_hq) {
        lines.push(mcp);
    }
    let count = |m: Mark| lines.iter().filter(|l| l.mark == m).count();
    let (behind, waiting) = (count(Mark::Behind), count(Mark::Waiting));
    Versions {
        app: p.build.label(),
        in_step: behind == 0 && waiting == 0,
        behind,
        waiting,
        lines,
    }
}

/// Whether a terminal host's `host.status` shows it on the same build as this app.
pub fn host_mark(status: &Value, b: &Build) -> Mark {
    let sha = status["build_sha"].as_str().unwrap_or("");
    let same = match &b.git_sha {
        Some(mine) if !sha.is_empty() => sha7(mine) == sha7(sha),
        _ => status["binary_stale"].as_bool() != Some(true),
    };
    if same { Mark::Same } else { Mark::Waiting }
}

fn host_line(name: &str, status: Option<&Value>, b: &Build) -> Line {
    let Some(s) = status else {
        return Line::new(
            name,
            "not running",
            Mark::Unknown,
            "It starts on the new build when needed.",
        );
    };
    let sha = s["build_sha"].as_str().unwrap_or("");
    let label = s["host_version"]
        .as_str()
        .and_then(release_number)
        .map_or_else(|| sha7(sha).to_string(), |n| format!("main.{n}"));
    let same = host_mark(s, b) == Mark::Same;
    let open = s["agents"].as_u64().unwrap_or(0);
    if same {
        return Line::new(name, label, Mark::Same, "");
    }
    if s["reload"].as_bool() == Some(true) {
        return Line::new(
            name,
            label,
            Mark::Waiting,
            "It moves to the new build by itself within a minute, and what is open keeps running.",
        );
    }
    if open == 0 {
        return Line::new(
            name,
            label,
            Mark::Waiting,
            "Nothing is open in it, so it moves to the new build by itself within a minute.",
        );
    }
    let what = if open == 1 {
        "1 terminal is".to_string()
    } else {
        format!("{open} terminals are")
    };
    let mut l = Line::new(
        name,
        label,
        Mark::Waiting,
        format!(
            "{what} open in it. No action needed: it moves to the new build by itself when the last one closes. \
             Moving it now brings them back and resumes each agent."
        ),
    );
    l.action = Some("restart_terminal_host".into());
    l.open = Some(open);
    l
}

/// `1-02:03:04`, `02:03:04` or `03:04` (what `ps` prints for elapsed time) in seconds.
pub fn etime_secs(s: &str) -> Option<i64> {
    let (days, rest) = match s.split_once('-') {
        Some((d, r)) => (d.parse::<i64>().ok()?, r),
        None => (0, s),
    };
    let mut secs = 0;
    for part in rest.split(':') {
        secs = secs * 60 + part.parse::<i64>().ok()?;
    }
    Some(days * 86_400 + secs)
}

/// `hq mcp-serve` processes other tools (Claude Code, Cursor) hold open. They run the file they
/// were started from, so after an update every one that began before the swap is on the old
/// build until its tool reconnects. Nothing here ends one: that would cut a live session's tools.
fn mcp_line(p: &Probe, newest_hq: Option<i64>) -> Option<Line> {
    let ps = p
        .run
        .run(
            Path::new("/bin/ps"),
            &[
                OsString::from("-axo"),
                OsString::from("pid=,ppid=,etime=,command="),
            ],
        )
        .ok()?;
    let rows: Vec<(i64, i64, i64, String)> = ps
        .lines()
        .filter_map(|l| {
            let mut rest = l.trim_start();
            let mut field = || {
                let end = rest.find(char::is_whitespace)?;
                let (f, r) = rest.split_at(end);
                rest = r.trim_start();
                Some(f)
            };
            let pid = field()?.parse().ok()?;
            let ppid = field()?.parse().ok()?;
            let age = etime_secs(field()?)?;
            Some((pid, ppid, age, rest.to_string()))
        })
        .collect();
    let is_mcp = |c: &str| {
        let mut w = c.split_whitespace();
        w.next()
            .is_some_and(|x| x == "hq" || x.ends_with("/hq") || x.ends_with("/hq-bridge"))
            && w.any(|a| a == "mcp-serve")
    };
    let mcp: Vec<_> = rows.iter().filter(|r| is_mcp(&r.3)).collect();
    if mcp.is_empty() {
        return None;
    }
    let swapped = newest_hq?;
    let old: Vec<_> = mcp.iter().filter(|r| p.now - r.2 < swapped).collect();
    if old.is_empty() {
        return Some(Line::new(
            "MCP connections",
            format!("{} open", mcp.len()),
            Mark::Same,
            "",
        ));
    }
    let mut who: Vec<String> = old
        .iter()
        .filter_map(|r| rows.iter().find(|q| q.0 == r.1))
        .map(|q| app_name(&q.3))
        .collect();
    who.sort();
    who.dedup();
    Some(Line::new(
        "MCP connections",
        format!("{} of {} on the old build", old.len(), mcp.len()),
        Mark::Waiting,
        format!(
            "Held by {}. No action needed: they take the new build the next time you restart those tools.",
            if who.is_empty() {
                "other tools".to_string()
            } else {
                who.join(", ")
            }
        ),
    ))
}

fn app_name(command: &str) -> String {
    if let Some(i) = command.find(".app/") {
        let head = &command[..i];
        return head.rsplit('/').next().unwrap_or(head).to_string();
    }
    let first = command.split_whitespace().next().unwrap_or(command);
    first.rsplit('/').next().unwrap_or(first).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct Fake(Mutex<Vec<(String, String)>>);
    impl Runner for Fake {
        fn run(&self, program: &Path, _: &[OsString]) -> Result<String, String> {
            let p = program.display().to_string();
            self.0
                .lock()
                .unwrap()
                .iter()
                .find(|(k, _)| p.ends_with(k.as_str()))
                .map(|(_, v)| v.clone())
                .ok_or_else(|| format!("{p}: not found"))
        }
    }

    fn build() -> Build {
        Build::new(
            Some("0.9.1-main.1024"),
            Some("cc7386f698086fcaeb3bbc3a90a6396bd06858c9"),
        )
    }

    #[test]
    fn etime_formats() {
        assert_eq!(etime_secs("03:04"), Some(184));
        assert_eq!(etime_secs("02:03:04"), Some(7384));
        assert_eq!(etime_secs("1-00:00:10"), Some(86_410));
        assert_eq!(etime_secs("x"), None);
    }

    #[test]
    fn a_host_behind_with_terminals_open_says_why_it_waits() {
        let s = serde_json::json!({"host_version":"0.9.1-main.1020","build_sha":"ea4acbfa1111","agents":3,"binary_stale":true});
        let l = host_line("Terminal host", Some(&s), &build());
        assert_eq!(l.mark, Mark::Waiting);
        assert_eq!(l.build, "main.1020");
        assert!(l.note.contains("3 terminals are open") && l.note.contains("last one closes"));
        assert_eq!(l.action.as_deref(), Some("restart_terminal_host"));
        assert_eq!(l.open, Some(3));
        let idle = serde_json::json!({"host_version":"0.9.1-main.1020","build_sha":"ea4acbfa","agents":0,"binary_stale":true});
        assert!(
            host_line("Terminal host", Some(&idle), &build())
                .note
                .contains("within a minute")
        );
        // One that can reload moves by itself with its terminals, so there is nothing to press.
        let reloads = serde_json::json!({"host_version":"0.9.1-main.1020","build_sha":"ea4acbfa","agents":3,"binary_stale":true,"reload":true});
        let l = host_line("Terminal host", Some(&reloads), &build());
        assert!(l.note.contains("keeps running"), "{}", l.note);
        assert_eq!(l.action, None);
        let same = serde_json::json!({"host_version":"0.9.1-main.1024","build_sha":"cc7386f6","agents":2,"binary_stale":false});
        assert_eq!(
            host_line("Terminal host", Some(&same), &build()).mark,
            Mark::Same
        );
        assert_eq!(
            host_line("Terminal host", None, &build()).mark,
            Mark::Unknown
        );
    }

    #[test]
    fn mcp_connections_older_than_the_swap_are_named_by_their_tool() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        std::fs::create_dir_all(home.join("bin")).unwrap();
        std::fs::write(home.join("bin/hq"), b"x").unwrap();
        let now = chrono::Utc::now().timestamp();
        let ps = "  10     1 05:00:00 /Applications/Claude.app/Contents/MacOS/claude --x\n  11    10 05:00:00 /home/example/bin/hq mcp-serve\n  12    10 00:01 /home/example/bin/hq mcp-serve\n";
        let run = Fake(Mutex::new(vec![
            ("bin/hq".into(), "hq 0.9.1-main.1024 (cc7386f)".into()),
            ("/bin/ps".into(), ps.into()),
        ]));
        let v = collect(&Probe {
            run: &run,
            home,
            configured: None,
            build: &build(),
            hosts: vec![],
            now: now + 5,
        });
        let m = v
            .lines
            .iter()
            .find(|l| l.what == "MCP connections")
            .unwrap();
        assert_eq!(m.mark, Mark::Waiting);
        assert_eq!(m.build, "1 of 2 on the old build");
        assert!(m.note.contains("Claude"));
        assert!(!v.in_step);
        assert_eq!((v.behind, v.waiting), (0, 1));
        let hq = v
            .lines
            .iter()
            .find(|l| l.what.starts_with("hq at"))
            .unwrap();
        assert_eq!((hq.mark, hq.build.as_str()), (Mark::Same, "main.1024"));
    }

    #[test]
    fn an_old_hq_copy_is_behind() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("bin")).unwrap();
        std::fs::write(dir.path().join("bin/hq"), b"x").unwrap();
        let run = Fake(Mutex::new(vec![(
            "bin/hq".into(),
            "hq 0.9.1-main.1013 (9f1f3a4)".into(),
        )]));
        let v = collect(&Probe {
            run: &run,
            home: dir.path(),
            configured: None,
            build: &build(),
            hosts: vec![],
            now: 0,
        });
        assert_eq!(v.lines[1].mark, Mark::Behind);
        assert_eq!(v.lines[1].build, "main.1013");
    }
}
