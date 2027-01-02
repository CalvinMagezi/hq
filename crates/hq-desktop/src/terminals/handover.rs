//! Moving the terminal host onto a new build without losing what was going on in it.
//!
//! A shell cannot move from one process to another, so a new host means new shells. What can be
//! kept is the place and the conversation: the host remembers each pane's shell and folder across a
//! clean stop, and an agent that was running in a pane is started again with the agent's own
//! resume command, typed into the shell the way the person would.
//!
//! The order matters, and every step is written so that a crash in the middle leaves the next
//! start able to finish:
//!
//! 1. Look at each pane: which agent runs in it and in which folder it really is (not the folder
//!    the pane started in). Save that as `resume.json` before anything is ended.
//! 2. Ask the host to end (it keeps a list of its shells for the next start) and wait until it has.
//! 3. Start the new host, bring every remembered shell back, type each resume command, and delete
//!    `resume.json`.
//!
//! While this runs, [`Gate`] holds back every other caller that wants a host, so a window that
//! reopens a pane in the middle waits for the new host instead of starting one too early or
//! failing with "no such file".

use super::procs::{self, Found};
use super::session::Sessions;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const PLAN_FILE: &str = "resume.json";
/// How long the old host gets to end before the move is given up (nothing has been lost then).
const STOP_TIMEOUT: Duration = Duration::from_secs(20);
/// How long a brought-back shell gets before a command is typed into it. Typed early is not lost:
/// the terminal holds it until the shell reads it.
const SHELL_SETTLE: Duration = Duration::from_millis(600);
/// A plan older than this is stale: the agents it names were lost, and typing into whatever runs
/// now would be a guess.
const PLAN_FRESH_SECS: u64 = 15 * 60;

/// One agent to bring back: the pane it ran in and the line that continues its conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Resume {
    pub pane: String,
    pub kind: String,
    /// Where the agent really was.
    pub cwd: PathBuf,
    /// What is typed into the shell, without the final Enter.
    pub line: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct Plan {
    saved_at: u64,
    resume: Vec<Resume>,
}

/// What a move did, for the line the window shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Moved {
    /// Shells that were open in the old host.
    pub ended: usize,
    /// Shells brought back.
    pub restored: usize,
    /// Panes whose agent was started again.
    pub resumed: Vec<String>,
    /// What could not be done, one plain line each.
    pub failed: Vec<String>,
}

impl Moved {
    /// What happened, one plain line each, for the note shown after an update.
    pub fn summary(&self) -> Vec<String> {
        let shells = match self.restored {
            0 => return Vec::new(),
            1 => "1 terminal".to_string(),
            n => format!("{n} terminals"),
        };
        // Nothing ended: the host took the new build with its shells running.
        let how = if self.ended == 0 {
            "kept running"
        } else {
            "back"
        };
        let mut out = vec![format!(
            "terminal host moved to the new build, {shells} {how}"
        )];
        if !self.resumed.is_empty() {
            out.push(format!(
                "{} resumed where {} left off",
                match self.resumed.len() {
                    1 => "1 agent".to_string(),
                    n => format!("{n} agents"),
                },
                if self.resumed.len() == 1 {
                    "it"
                } else {
                    "they"
                }
            ));
        }
        out
    }
}

/// Holds callers back while the host is being moved.
#[derive(Default)]
pub struct Gate {
    moving: Mutex<bool>,
    done: Condvar,
}

pub struct GateGuard(Arc<Gate>);

impl Gate {
    /// Marks a move as running until the guard is dropped.
    pub fn begin(self: &Arc<Self>) -> GateGuard {
        *self.moving.lock().unwrap_or_else(|e| e.into_inner()) = true;
        GateGuard(self.clone())
    }

    /// Waits for a move in progress to end; returns at once when none runs.
    pub fn wait(&self) {
        let mut moving = self.moving.lock().unwrap_or_else(|e| e.into_inner());
        let until = Instant::now() + STOP_TIMEOUT * 3;
        while *moving {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            moving = self
                .done
                .wait_timeout(moving, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }
}

impl Drop for GateGuard {
    fn drop(&mut self) {
        *self.0.moving.lock().unwrap_or_else(|e| e.into_inner()) = false;
        self.0.done.notify_all();
    }
}

/// Words safe to type into a shell as an option's value.
fn plain_word(w: &str) -> bool {
    !w.is_empty()
        && w.len() < 64
        && w.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':' | '/' | '[' | ']')
        })
}

/// The line that continues an agent's conversation, or none for a program whose resume option is
/// not known here. `original` is the command line it was running with: the flags that decide how
/// much it may do are kept, and the ones that name a session are replaced. With `shared_folder`
/// (several panes of the same agent in one folder) "most recent" would give them all the same
/// conversation, so the agent's own picker is asked for instead.
pub fn resume_command(kind: &str, original: &str, shared_folder: bool) -> Option<String> {
    let args: Vec<&str> = original.split_whitespace().skip(1).collect();
    match kind {
        "claude" => {
            let mut out = vec!["claude".to_string()];
            let mut i = 0;
            while i < args.len() {
                match args[i] {
                    "--dangerously-skip-permissions" | "--allow-dangerously-skip-permissions" => {
                        out.push(args[i].into());
                    }
                    "--model" | "--permission-mode" => {
                        if let Some(v) = args.get(i + 1).filter(|v| plain_word(v)) {
                            out.push(args[i].into());
                            out.push((*v).into());
                            i += 1;
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
            out.push(
                if shared_folder {
                    "--resume"
                } else {
                    "--continue"
                }
                .into(),
            );
            Some(out.join(" "))
        }
        "codex" => Some(
            if shared_folder {
                "codex resume"
            } else {
                "codex resume --last"
            }
            .into(),
        ),
        "opencode" => Some("opencode --continue".into()),
        _ => None,
    }
}

/// `'` quoted for a POSIX shell, or none for a path with a control character in it.
fn quoted(path: &Path) -> Option<String> {
    let s = path.to_str()?;
    if s.chars().any(char::is_control) {
        return None;
    }
    Some(format!("'{}'", s.replace('\'', "'\\''")))
}

/// What to type for each pane that had an agent. `folders` is where each pane started; `cwd_of`
/// says where a process is now.
pub fn plan_for(
    found: &BTreeMap<String, Found>,
    folders: &BTreeMap<String, PathBuf>,
    cwd_of: impl Fn(u32) -> Option<PathBuf>,
) -> Vec<Resume> {
    let here: BTreeMap<&String, PathBuf> = found
        .iter()
        .filter_map(|(pane, f)| {
            cwd_of(f.pid)
                .or_else(|| folders.get(pane).cloned())
                .map(|c| (pane, c))
        })
        .collect();
    let mut out = Vec::new();
    for (pane, f) in found {
        let Some(cwd) = here.get(pane) else { continue };
        let shared = found
            .iter()
            .filter(|(other, o)| *other != pane && o.kind == f.kind && here.get(other) == Some(cwd))
            .count()
            > 0;
        let Some(command) = resume_command(f.kind, &f.command, shared) else {
            continue;
        };
        let line = if folders.get(pane) == Some(cwd) {
            command
        } else {
            let Some(dir) = quoted(cwd) else { continue };
            format!("cd {dir} && {command}")
        };
        out.push(Resume {
            pane: pane.clone(),
            kind: f.kind.to_string(),
            cwd: cwd.clone(),
            line,
        });
    }
    out
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub fn plan_path(desktop_dir: &Path) -> PathBuf {
    desktop_dir.join(PLAN_FILE)
}

fn save_plan(desktop_dir: &Path, resume: &[Resume]) -> Result<(), String> {
    let body = serde_json::to_vec(&Plan {
        saved_at: now_secs(),
        resume: resume.to_vec(),
    })
    .map_err(|e| e.to_string())?;
    write_private(&plan_path(desktop_dir), &body)
        .map_err(|e| format!("could not save what to resume: {e}"))
}

#[cfg(unix)]
fn write_private(path: &Path, body: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    f.write_all(body)
}

#[cfg(not(unix))]
fn write_private(path: &Path, body: &[u8]) -> std::io::Result<()> {
    std::fs::write(path, body)
}

/// The saved plan, when there is a fresh one.
pub fn load_plan(desktop_dir: &Path) -> Option<Vec<Resume>> {
    let plan: Plan = serde_json::from_slice(&std::fs::read(plan_path(desktop_dir)).ok()?).ok()?;
    (now_secs().saturating_sub(plan.saved_at) <= PLAN_FRESH_SECS).then_some(plan.resume)
}

pub fn clear_plan(desktop_dir: &Path) {
    let _ = std::fs::remove_file(plan_path(desktop_dir));
}

/// Looks at every pane of the host `sessions` talks to and says what would be resumed.
pub fn snapshot(sessions: &Sessions, folders: &BTreeMap<String, PathBuf>) -> (usize, Vec<Resume>) {
    let status = sessions.status();
    let roots: BTreeMap<String, u32> = status
        .agents
        .iter()
        .filter_map(|a| Some((a.name.clone(), a.pid?)))
        .collect();
    let found = if roots.is_empty() {
        BTreeMap::new()
    } else {
        procs::agents_in(&procs::scan(), &roots)
    };
    (
        status.agents.len(),
        plan_for(&found, folders, procs::cwd_of),
    )
}

/// The steps after a new host answers: start every remembered shell and type each resume line.
/// Safe to run again: with nothing remembered and no plan it does nothing.
pub fn finish(sessions: &Sessions, desktop_dir: &Path, ended: usize) -> Result<Moved, String> {
    let plan = load_plan(desktop_dir).unwrap_or_default();
    let restored = sessions
        .resume_awaiting()
        .map_err(|e| format!("could not bring the shells back: {e}"))?;
    if !plan.is_empty() {
        std::thread::sleep(SHELL_SETTLE);
    }
    let mut resumed = Vec::new();
    let mut failed = Vec::new();
    for r in plan {
        match sessions.send_text(&r.pane, &format!("{}\r", r.line)) {
            Ok(()) => resumed.push(r.pane),
            Err(e) => failed.push(format!("{}: {} was not resumed ({e})", r.pane, r.kind)),
        }
    }
    clear_plan(desktop_dir);
    Ok(Moved {
        ended,
        restored: restored.len(),
        resumed,
        failed,
    })
}

/// The whole move, with the two steps that touch processes passed in so a test can use a host in
/// its own process. `stop` must return only once the old host has ended.
pub fn run(
    sessions: &Sessions,
    desktop_dir: &Path,
    folders: &BTreeMap<String, PathBuf>,
    stop: impl FnOnce() -> Result<(), String>,
    start: impl FnOnce() -> Result<(), String>,
) -> Result<Moved, String> {
    let (open, plan) = snapshot(sessions, folders);
    run_plan(sessions, desktop_dir, open, &plan, stop, start)
}

/// [`run`] with the plan already made: save it, end the old host, start the new one, finish.
pub fn run_plan(
    sessions: &Sessions,
    desktop_dir: &Path,
    open: usize,
    plan: &[Resume],
    stop: impl FnOnce() -> Result<(), String>,
    start: impl FnOnce() -> Result<(), String>,
) -> Result<Moved, String> {
    save_plan(desktop_dir, plan)?;
    if let Err(e) = stop() {
        // Nothing ended, so nothing needs finishing.
        clear_plan(desktop_dir);
        return Err(e);
    }
    // When the new host does not start, the plan stays: the next start of the app finishes it.
    start()?;
    finish(sessions, desktop_dir, open)
}

/// Asks the host to end and waits until it has. A host that ends takes its shells with it, which
/// is why the plan is saved first.
#[cfg(unix)]
pub fn end_host(sessions: &Sessions) -> Result<(), String> {
    let pid = sessions
        .host_pid()
        .ok_or("the terminal host is not running")?;
    let pid = i32::try_from(pid).map_err(|_| "the terminal host has no usable process id")?;
    if pid <= 1 {
        return Err("the terminal host has no usable process id".into());
    }
    // SAFETY: kill with a positive pid and SIGTERM has no memory effects.
    if unsafe { libc::kill(pid, libc::SIGTERM) } != 0 {
        return Err("could not ask the terminal host to end".into());
    }
    let until = Instant::now() + STOP_TIMEOUT;
    loop {
        // SAFETY: signal 0 only checks that the process exists.
        let alive = unsafe { libc::kill(pid, 0) } == 0;
        if !alive {
            return Ok(());
        }
        if Instant::now() >= until {
            return Err("the terminal host did not end in time; nothing was lost".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(not(unix))]
pub fn end_host(_: &Sessions) -> Result<(), String> {
    Err("moving the terminal host is not supported here".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(kind: &'static str, pid: u32, command: &str) -> Found {
        Found {
            kind,
            pid,
            command: command.into(),
        }
    }

    #[cfg(unix)]
    #[test]
    fn claude_continues_and_keeps_only_the_flags_that_decide_what_it_may_do() {
        let c = resume_command(
            "claude",
            "/Users/me/.local/bin/claude --dangerously-skip-permissions --model opus --resume abc-1 --add-dir /tmp; rm -rf x",
            false,
        )
        .unwrap();
        assert_eq!(
            c,
            "claude --dangerously-skip-permissions --model opus --continue"
        );
        assert_eq!(
            resume_command("claude", "claude", true).unwrap(),
            "claude --resume"
        );
        // A value that is not a plain word is dropped rather than typed into a shell.
        assert_eq!(
            resume_command("claude", "claude --model $(whoami)", false).unwrap(),
            "claude --continue"
        );
        assert_eq!(
            resume_command("codex", "codex", false).unwrap(),
            "codex resume --last"
        );
        assert_eq!(
            resume_command("codex", "codex", true).unwrap(),
            "codex resume"
        );
        assert_eq!(
            resume_command("opencode", "opencode", false).unwrap(),
            "opencode --continue"
        );
        assert_eq!(resume_command("hermes", "hermes", false), None);
    }

    #[test]
    fn the_folder_the_agent_is_really_in_is_typed_when_it_is_not_where_the_pane_started() {
        let mut f = BTreeMap::new();
        f.insert("t1".to_string(), found("claude", 10, "claude"));
        f.insert("t2".to_string(), found("claude", 11, "claude"));
        f.insert("t3".to_string(), found("codex", 12, "codex"));
        let folders: BTreeMap<String, PathBuf> = [
            ("t1", "/work/app"),
            ("t2", "/work/app"),
            ("t3", "/work/o'neil"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), PathBuf::from(v)))
        .collect();
        let cwd = |pid: u32| match pid {
            10 => Some(PathBuf::from("/work/app/web")),
            11 => Some(PathBuf::from("/work/app")),
            12 => Some(PathBuf::from("/work/o'neil")),
            _ => None,
        };
        let plan = plan_for(&f, &folders, cwd);
        let by: BTreeMap<_, _> = plan
            .iter()
            .map(|r| (r.pane.as_str(), r.line.as_str()))
            .collect();
        // t1 moved into web/; t2 stayed. They are not in the same folder, so each continues.
        assert_eq!(by["t1"], "cd '/work/app/web' && claude --continue");
        assert_eq!(by["t2"], "claude --continue");
        assert_eq!(by["t3"], "codex resume --last");
        // Two claude panes in one folder both ask for the picker.
        let both = plan_for(&f, &folders, |p| {
            (p == 10 || p == 11).then(|| PathBuf::from("/work/app"))
        });
        let by: BTreeMap<_, _> = both
            .iter()
            .map(|r| (r.pane.as_str(), r.line.as_str()))
            .collect();
        assert_eq!(by["t1"], "claude --resume");
        assert_eq!(by["t2"], "claude --resume");
    }

    #[test]
    fn a_path_with_a_quote_or_a_control_character_is_handled() {
        assert_eq!(quoted(Path::new("/a/o'b")).unwrap(), "'/a/o'\\''b'");
        assert_eq!(quoted(Path::new("/a/b\nc")), None);
    }

    #[cfg(unix)]
    #[test]
    fn the_plan_is_kept_privately_and_goes_stale() {
        let dir = tempfile::tempdir().unwrap();
        let r = vec![Resume {
            pane: "t1".into(),
            kind: "claude".into(),
            cwd: "/x".into(),
            line: "claude --continue".into(),
        }];
        save_plan(dir.path(), &r).unwrap();
        assert_eq!(load_plan(dir.path()), Some(r));
        #[cfg(unix)]
        {
            #[cfg(unix)]
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(plan_path(dir.path()))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o077, 0);
        }
        std::fs::write(
            plan_path(dir.path()),
            br#"{"saved_at":1,"resume":[{"pane":"t1","kind":"claude","cwd":"/x","line":"x"}]}"#,
        )
        .unwrap();
        assert_eq!(
            load_plan(dir.path()),
            None,
            "an old plan is not typed into whatever runs now"
        );
        clear_plan(dir.path());
        assert!(!plan_path(dir.path()).exists());
    }

    #[test]
    fn the_gate_holds_callers_until_the_move_ends() {
        let gate = Arc::new(Gate::default());
        gate.wait(); // nothing running: returns at once
        let guard = gate.begin();
        let waiter = {
            let gate = gate.clone();
            std::thread::spawn(move || {
                gate.wait();
                Instant::now()
            })
        };
        std::thread::sleep(Duration::from_millis(150));
        assert!(!waiter.is_finished());
        let released = Instant::now();
        drop(guard);
        assert!(waiter.join().unwrap() >= released);
    }
}
