//! `coder.*`: HQ's own coder working on this computer. HQ starts `hq code-worker` in a worktree of
//! a checkout that is already here, and the two talk in lines HQ carries over its own connection to
//! this host. The worker holds no key: each time it needs a model it writes the request as a line,
//! HQ reads it, asks its own provider and sends the reply back. Nothing here connects to HQ.
//!
//! The worker runs behind the wall ([`crate::sandbox::wall_command`]) with HQ's files and the
//! owner's logins out of reach, and **not at all** where this computer has no sandbox program. It
//! is killed, and its worktree removed, when HQ closes the job, when HQ goes quiet and on lockdown.

use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};

pub(crate) type Failure = (&'static str, String);

/// Jobs one computer runs at once.
const MAX_JOBS: usize = 2;
/// A job HQ has not spoken to for this long is stopped. The worker waits on HQ for every model
/// call, so a quiet HQ means the work cannot go on.
const IDLE: Duration = Duration::from_secs(10 * 60);
/// How much of one line a reply carries: HQ reads a host reply of at most 1 MiB, and escaping can
/// grow a piece several times over.
const PIECE: usize = 128 * 1024;
/// The longest line either side may send.
const MAX_LINE: usize = 8 * 1024 * 1024;
/// The longest one `coder.recv` waits for the worker to say something.
const MAX_WAIT: Duration = Duration::from_secs(10);
/// The subcommand of this program that does the work.
const WORKER: &str = "code-worker";
/// What the worker inherits from the host. No token or key of any kind.
const PASS_ENV: [&str; 7] = ["HOME", "USER", "LOGNAME", "LANG", "LC_ALL", "TMPDIR", "TZ"];

/// What the host needs to start a job.
pub(crate) struct Ground<'a> {
    /// Where the host keeps worktrees.
    pub root: &'a Path,
    pub run_dir: &'a Path,
    pub hq: &'a crate::sandbox::HqPaths,
}

struct Io {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    /// A line from the worker HQ has not read to its end.
    out: Option<String>,
    /// A line from HQ that has not all arrived.
    inbox: String,
}

struct Job {
    /// The worker's process group, so a kill never waits for a call in flight.
    group: i32,
    io: Mutex<Io>,
    repo: PathBuf,
    tree: PathBuf,
    used: Mutex<Instant>,
}

/// The coder jobs of one host.
#[derive(Default)]
pub(crate) struct Jobs(Mutex<HashMap<String, Arc<Job>>>);

fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

fn kill_group(group: i32) {
    if group > 1 {
        let _ = nix::sys::signal::killpg(
            nix::unistd::Pid::from_raw(group),
            nix::sys::signal::Signal::SIGKILL,
        );
    }
}

/// Kills a worker HQ stopped speaking to even if HQ never calls again. Its worktree goes with
/// the next `coder.*` call.
fn watch(job: Weak<Job>) {
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_secs(30));
            let Some(job) = job.upgrade() else { return };
            if held(&job.used).elapsed() > IDLE {
                kill_group(job.group);
                return;
            }
        }
    });
}

/// Kills the worker and removes its worktree. The changes HQ wants have already been sent.
fn end(job: &Job) {
    kill_group(job.group);
    let _ = held(&job.io).child.wait();
    let tree = job.tree.to_string_lossy().into_owned();
    if let Err(e) = crate::worktree::git(&job.repo, &["worktree", "remove", "--force", &tree]) {
        eprintln!("hq host: a coder worktree was not removed: {}", e.message());
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OpenParams {
    job: String,
    /// A checkout of the repository that is already on this computer.
    repo: String,
    /// The commit to work from.
    commit: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SendParams {
    job: String,
    piece: String,
    last: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RecvParams {
    job: String,
    #[serde(default)]
    offset: usize,
    #[serde(default)]
    wait_ms: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CloseParams {
    job: String,
}

fn parse<T: serde::de::DeserializeOwned>(params: &Value) -> Result<T, Failure> {
    serde_json::from_value(params.clone()).map_err(|e| ("invalid_params", e.to_string()))
}

impl Jobs {
    fn find(&self, id: &str) -> Result<Arc<Job>, Failure> {
        let job = held(&self.0)
            .get(id)
            .cloned()
            .ok_or(("no_job", "there is no coder job with that id".to_string()))?;
        *held(&job.used) = Instant::now();
        Ok(job)
    }

    fn tidy(&self) {
        let idle: Vec<Arc<Job>> = {
            let mut all = held(&self.0);
            let gone: Vec<String> = all
                .iter()
                .filter(|(_, j)| held(&j.used).elapsed() > IDLE)
                .map(|(k, _)| k.clone())
                .collect();
            gone.iter().filter_map(|k| all.remove(k)).collect()
        };
        for job in idle {
            end(&job);
        }
    }

    /// Stops every job at once (lockdown).
    pub(crate) fn stop_all(&self) {
        let all: Vec<Arc<Job>> = held(&self.0).drain().map(|(_, j)| j).collect();
        for job in all {
            end(&job);
        }
    }

    pub(crate) fn call(
        &self,
        ground: &Ground,
        method: &str,
        params: &Value,
    ) -> Result<Value, Failure> {
        self.tidy();
        match method {
            "coder.open" => {
                let exe = std::env::current_exe().map_err(|e| {
                    (
                        "unavailable",
                        format!("this program cannot find itself: {e}"),
                    )
                })?;
                self.open(ground, &parse(params)?, &exe, &[WORKER])
            }
            "coder.send" => self.send(&parse(params)?),
            "coder.recv" => self.recv(&parse(params)?),
            "coder.close" => {
                let p: CloseParams = parse(params)?;
                let job = held(&self.0).remove(&p.job);
                if let Some(job) = job {
                    end(&job);
                }
                Ok(json!({}))
            }
            _ => Err(("unknown_method", format!("{method} is not a coder method"))),
        }
    }

    fn open(
        &self,
        ground: &Ground,
        p: &OpenParams,
        exe: &Path,
        args: &[&str],
    ) -> Result<Value, Failure> {
        let plain = |s: &str| {
            !s.is_empty()
                && s.len() <= 64
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        };
        if !plain(&p.job) {
            return Err((
                "invalid_params",
                "a job id is letters, digits, - and _".into(),
            ));
        }
        if p.commit.len() < 40 || !p.commit.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(("invalid_params", "commit is a full commit id".into()));
        }
        if hq_sandbox::backend().is_none() {
            return Err((
            "no_sandbox",
            "this computer has no sandbox program (on Linux, install bubblewrap), so HQ's coder does not run here".into(),
        ));
        }
        let full = {
            let all = held(&self.0);
            all.len() >= MAX_JOBS || all.contains_key(&p.job)
        };
        if full {
            return Err((
                "busy",
                format!("this computer already runs {MAX_JOBS} coder jobs, or one with this id"),
            ));
        }
        let repo = Path::new(&p.repo)
            .canonicalize()
            .map_err(|_| ("not_a_repo", format!("{} does not exist here", p.repo)))?;
        let has = format!("{}^{{commit}}", p.commit);
        let present = |repo: &Path| crate::worktree::git(repo, &["cat-file", "-e", &has]).is_ok();
        if !present(&repo) {
            // With this computer's own sign-in, if it has one.
            let _ = crate::worktree::git(&repo, &["fetch", "--quiet", "origin", &p.commit]);
            if !present(&repo) {
                return Err((
                    "missing_commit",
                    format!(
                        "the checkout at {} does not have commit {}; run `git fetch` there",
                        p.repo, p.commit
                    ),
                ));
            }
        }
        let worktree = crate::worktree::add_with(
            ground.root,
            &repo,
            &format!("coder-{}", p.job),
            &crate::worktree::Base::Detached(p.commit.clone()),
            false,
        )
        .map_err(|e| (e.code(), e.message().to_string()))?;
        let tree = PathBuf::from(&worktree.path);
        let started = start(ground, &tree, exe, args).map(|(child, stdin, lines)| {
            let group = i32::try_from(child.id()).unwrap_or(0);
            Arc::new(Job {
                group,
                io: Mutex::new(Io {
                    child,
                    stdin,
                    lines,
                    out: None,
                    inbox: String::new(),
                }),
                repo: repo.clone(),
                tree: tree.clone(),
                used: Mutex::new(Instant::now()),
            })
        });
        match started {
            Ok(job) => {
                watch(Arc::downgrade(&job));
                held(&self.0).insert(p.job.clone(), job);
                Ok(json!({ "path": tree }))
            }
            Err(e) => {
                let path = tree.to_string_lossy().into_owned();
                let _ = crate::worktree::git(&repo, &["worktree", "remove", "--force", &path]);
                Err(e)
            }
        }
    }

    fn send(&self, p: &SendParams) -> Result<Value, Failure> {
        let job = self.find(&p.job)?;
        let mut io = held(&job.io);
        if io.inbox.len() + p.piece.len() > MAX_LINE || p.piece.contains('\n') {
            io.inbox.clear();
            return Err((
                "invalid_params",
                "that line is too long or holds a newline".into(),
            ));
        }
        io.inbox.push_str(&p.piece);
        if p.last {
            let line = std::mem::take(&mut io.inbox);
            writeln!(io.stdin, "{line}")
                .and_then(|()| io.stdin.flush())
                .map_err(|_| ("job_gone", "the coder's process has stopped".to_string()))?;
        }
        Ok(json!({}))
    }

    fn recv(&self, p: &RecvParams) -> Result<Value, Failure> {
        let job = self.find(&p.job)?;
        let mut io = held(&job.io);
        if io.out.is_none() {
            let wait = Duration::from_millis(p.wait_ms).min(MAX_WAIT);
            match io.lines.recv_timeout(wait) {
                Ok(line) => io.out = Some(line),
                Err(RecvTimeoutError::Timeout) => return Ok(json!({ "state": "idle" })),
                Err(RecvTimeoutError::Disconnected) => return Ok(json!({ "state": "gone" })),
            }
        }
        let line = io.out.as_deref().unwrap_or_default();
        if p.offset > line.len() || !line.is_char_boundary(p.offset) {
            return Err(("invalid_params", "offset is not a place in the line".into()));
        }
        let mut end = (p.offset + PIECE).min(line.len());
        while !line.is_char_boundary(end) {
            end -= 1;
        }
        let piece = line[p.offset..end].to_string();
        let more = end < line.len();
        if !more {
            io.out = None;
        }
        Ok(json!({ "state": "line", "piece": piece, "next": end, "more": more }))
    }
}

fn start(
    ground: &Ground,
    tree: &Path,
    exe: &Path,
    args: &[&str],
) -> Result<(Child, ChildStdin, Receiver<String>), Failure> {
    let argv: Vec<String> = std::iter::once(exe.display().to_string())
        .chain(args.iter().map(|a| a.to_string()))
        .collect();
    crate::sandbox::make_protected(ground.hq, tree);
    let wrapped = crate::sandbox::wall_command(ground.run_dir, ground.hq, tree, true, &argv)
        .map_err(|e| ("wall_failed", e.to_string()))?
        .ok_or((
            "no_sandbox",
            "this computer has no sandbox program".to_string(),
        ))?;
    let mut cmd = Command::new(&wrapped.program);
    cmd.args(&wrapped.args)
        .current_dir(tree)
        .env_clear()
        .env("PATH", crate::exec::search_path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0);
    for key in PASS_ENV {
        if let Some(v) = std::env::var_os(key) {
            cmd.env(key, v);
        }
    }
    cmd.envs(crate::exec::FIXED_ENV.iter().copied());
    let mut child = cmd
        .spawn()
        .map_err(|e| ("spawn_failed", format!("the coder did not start: {e}")))?;
    let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        let _ = child.kill();
        return Err(("spawn_failed", "the coder has no pipes".into()));
    };
    let (tx, rx) = sync_channel(4);
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        loop {
            let mut line = String::new();
            let read = (&mut reader).take(MAX_LINE as u64 + 1).read_line(&mut line);
            // A line over the limit ends the job: it cannot be passed on.
            if !matches!(read, Ok(n) if n > 0 && n <= MAX_LINE) {
                return;
            }
            line.truncate(line.trim_end().len());
            if tx.send(line).is_err() {
                return;
            }
        }
    });
    Ok((child, stdin, rx))
}

#[cfg(test)]
mod tests;
