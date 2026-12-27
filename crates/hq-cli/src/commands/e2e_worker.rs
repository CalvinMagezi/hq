//! `hq e2e-worker`: the Ekyuma engine's lane worker, run as a subcommand of this binary so there is
//! nothing second to install and the engine version is the one Cargo.lock pins.
//!
//! It is started by a host (a lane runner), never typed. It speaks one JSON object per line on
//! stdin and stdout and nothing else. `main` calls it before it loads any `.env` file, config,
//! tracing or async runtime: the worker reads web pages, so it gets none of HQ's own state, and
//! nothing may be written to stdout except protocol lines. Whoever starts it also decides its
//! environment; it reads none of it. Protocol and limits: `docs/plans/agent-engine-pure-rust.md`.

/// Runs the worker and returns the process exit code (0 clean, 1 broken pipe, 2 bad arguments).
#[cfg(unix)]
pub fn run(args: impl Iterator<Item = String>) -> i32 {
    i32::from(ekyuma_tool::run_worker(args))
}

/// The engine needs Unix (Linux, macOS and Android); the Windows build leaves it out.
#[cfg(not(unix))]
pub fn run(_args: impl Iterator<Item = String>) -> i32 {
    eprintln!("hq e2e-worker is not built for this platform");
    2
}
