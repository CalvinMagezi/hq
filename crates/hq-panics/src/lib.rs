//! What a panic does to HQ.
//!
//! A panic is a bug, and a process that lost a background loop to one would go on looking alive.
//! So a panic ends HQ, and whatever keeps it running (launchd, systemd, the phone app) starts it
//! again. A few places would rather lose one piece of work than the whole process: a chat reply
//! that can say it stopped, a relay that restarts itself, a file from outside that a parser trips
//! on. They run it guarded, and only there a panic unwinds to whoever catches it.
//!
//! `panic = "abort"` in a build profile would end the process inside those places too.

use std::cell::Cell;
use std::future::Future;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::OnceLock;
use std::task::{Context, Poll};
use std::time::{SystemTime, UNIX_EPOCH};

thread_local! {
    static GUARDED: Cell<u32> = const { Cell::new(0) };
}

/// Counts one guarded scope on this thread, also when it is left by a panic.
struct Scope;

impl Scope {
    fn enter() -> Self {
        GUARDED.with(|g| g.set(g.get() + 1));
        Self
    }
}

impl Drop for Scope {
    fn drop(&mut self) {
        GUARDED.with(|g| g.set(g.get() - 1));
    }
}

/// What a shell reports for a program that a closed pipe ended (128 + SIGPIPE).
const READER_GONE_EXIT: i32 = 141;

/// Whether a panic is only `println!` finding that nobody reads any more: `hq status | head -3`,
/// or leaving a pager. That is the ordinary end of a command, not a bug.
fn is_reader_gone(said: &str) -> bool {
    said.starts_with("failed printing to stdout") && said.contains("Broken pipe")
}

/// Where panics are written down, and the build that says so. Set by [`record_to`].
static RECORD: OnceLock<(PathBuf, String)> = OnceLock::new();

/// A record this large is left as it is: whoever reads it takes it away, so it only grows this far
/// when nobody does, and a process that panics in a loop must not fill the disk.
const MAX_RECORD_BYTES: u64 = 64 * 1024;

/// From now on every panic of this process adds a line to `path`: the Unix time, `build` and the
/// place in the code (`file:line`), tab separated. Never the message, which may quote what was
/// being worked on. HQ reads the file to notice its own bugs (`hq_tools::kept::release`).
pub fn record_to(path: PathBuf, build: &str) {
    let _ = RECORD.set((path, build.to_string()));
}

/// `crates/x/src/a.rs:12` for our own code, `crate-1.2/src/a.rs:12` for a dependency, whose path
/// on the machine that built HQ says nothing and may name a person.
fn place(file: &str, line: u32) -> String {
    let file = file.replace('\\', "/");
    let short = match file.split_once("/registry/src/") {
        Some((_, rest)) => rest.split_once('/').map_or(rest, |(_, inside)| inside),
        None => match file.find("crates/") {
            Some(at) => &file[at..],
            None if file.starts_with('/') => file.rsplit('/').next().unwrap_or(&file),
            None => &file,
        },
    };
    format!("{short}:{line}")
}

fn write_down(path: &Path, build: &str, place: &str) {
    if std::fs::metadata(path).is_ok_and(|m| m.len() >= MAX_RECORD_BYTES) {
        return;
    }
    let at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        // One write, so two processes never mix their lines. A failure is not worth a second panic.
        let _ = f.write_all(format!("{at}\t{build}\t{place}\n").as_bytes());
    }
}

/// Makes a panic outside a guarded scope end the process, after the usual message. Called once,
/// first thing in `main`.
pub fn end_the_process_unless_guarded() {
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if let Some(said) = info.payload().downcast_ref::<String>()
            && is_reader_gone(said)
        {
            std::process::exit(READER_GONE_EXIT);
        }
        report(info);
        if let (Some((path, build)), Some(at)) = (RECORD.get(), info.location()) {
            write_down(path, build, &place(at.file(), at.line()));
        }
        // `try_with`: a thread that is already going away has no guard.
        if GUARDED.try_with(Cell::get).unwrap_or(0) == 0 {
            std::process::abort();
        }
    }));
}

/// Runs `work` and gives back `Err` when it panicked.
pub fn catch<T>(work: impl FnOnce() -> T) -> std::thread::Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| guarded(work)))
}

/// Runs `work`, whose panics the caller sees some other way (`tokio::task::spawn_blocking`).
pub fn guarded<T>(work: impl FnOnce() -> T) -> T {
    let _scope = Scope::enter();
    work()
}

/// The same for a future given to `tokio::spawn`, whose handle then says that it panicked. It does
/// not reach the tasks this one spawns.
pub fn guarded_task<F: Future>(work: F) -> impl Future<Output = F::Output> {
    GuardedTask(Box::pin(work))
}

struct GuardedTask<F>(Pin<Box<F>>);

impl<F: Future> Future for GuardedTask<F> {
    type Output = F::Output;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<F::Output> {
        let _scope = Scope::enter();
        self.0.as_mut().poll(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn depth() -> u32 {
        GUARDED.with(Cell::get)
    }

    #[test]
    fn a_scope_ends_with_the_work_also_when_it_panics() {
        assert_eq!(depth(), 0);
        assert_eq!(guarded(|| guarded(depth)), 2);
        assert_eq!(depth(), 0);
        let caught = catch(|| panic!("on purpose"));
        assert!(caught.is_err());
        assert_eq!(depth(), 0);
    }

    #[tokio::test]
    async fn a_task_is_guarded_only_while_it_runs() {
        let seen = tokio::spawn(guarded_task(async {
            tokio::task::yield_now().await;
            depth()
        }));
        tokio::task::yield_now().await;
        assert_eq!(depth(), 0, "not while it waits");
        assert_eq!(seen.await.unwrap(), 1);
        let gone = tokio::spawn(guarded_task(async { panic!("on purpose") })).await;
        assert!(gone.unwrap_err().is_panic());
        assert_eq!(depth(), 0);
    }

    #[test]
    fn a_panic_is_written_as_a_place_and_the_record_stops_growing() {
        assert_eq!(
            place("/home/alice/hq/crates/hq-web/src/ws/mod.rs", 7),
            "crates/hq-web/src/ws/mod.rs:7"
        );
        assert_eq!(
            place(
                "/home/alice/.cargo/registry/src/index-1/serde-1.0.0/src/a.rs",
                3
            ),
            "serde-1.0.0/src/a.rs:3"
        );
        assert_eq!(place("/opt/somewhere/a.rs", 1), "a.rs:1");
        assert_eq!(place("crates/hq-db/src/a.rs", 2), "crates/hq-db/src/a.rs:2");
        let path = std::env::temp_dir().join(format!("hq-panics-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        write_down(&path, "main.1", "a.rs:1");
        let line = std::fs::read_to_string(&path).unwrap();
        assert!(line.ends_with("\tmain.1\ta.rs:1\n"), "{line:?}");
        std::fs::write(&path, vec![b'x'; MAX_RECORD_BYTES as usize]).unwrap();
        write_down(&path, "main.1", "a.rs:1");
        assert_eq!(std::fs::metadata(&path).unwrap().len(), MAX_RECORD_BYTES);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_reader_that_left_is_told_from_a_bug() {
        assert!(is_reader_gone(
            "failed printing to stdout: Broken pipe (os error 32)"
        ));
        assert!(!is_reader_gone(
            "failed printing to stdout: No space left on device (os error 28)"
        ));
        assert!(!is_reader_gone("Broken pipe"));
    }

    /// The process ends, or not, in a copy of this test program, told by the environment.
    #[test]
    fn only_a_guarded_panic_leaves_the_process_running() {
        const PART: &str = "HQ_TEST_PANIC_PART";
        let name = "tests::only_a_guarded_panic_leaves_the_process_running";
        if let Ok(part) = std::env::var(PART) {
            end_the_process_unless_guarded();
            let work = || panic!("on purpose");
            let caught = match part.as_str() {
                "guarded" => catch(work),
                _ => std::panic::catch_unwind(work),
            };
            assert!(caught.is_err());
            return;
        }
        let run = |part: &str| {
            std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", name])
                .env(PART, part)
                .output()
                .unwrap()
                .status
                .success()
        };
        assert!(run("guarded"));
        assert!(!run("bare"), "caught, but not guarded: the process ends");
    }
}
