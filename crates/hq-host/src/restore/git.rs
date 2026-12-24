//! Git for restore points: hardened (`crate::host_git`), bounded in time, and strict about size.
//!
//! `turn_changes` reads a picture's difference and may cut it short. A restore point puts file
//! contents back, so a read that was cut short must be a failure, never a smaller file.

use std::io::{Read, Write};
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use crate::host_git;

/// Longest one git call may take.
const GIT_TIMEOUT: Duration = Duration::from_secs(60);
/// Most bytes of a listing (names, a tree difference) one call may give.
pub(super) const LIST_LIMIT: u64 = 8 * 1024 * 1024;

/// Output of a hardened git command. `None` when it fails, is too slow, gives more than `limit`
/// bytes, or git cannot be made safe in `dir`.
pub(super) fn bytes(
    dir: &Path,
    env: &[(&str, &str)],
    args: &[&str],
    limit: u64,
) -> Option<Vec<u8>> {
    call(dir, env, args, None, limit)
}

/// Whether a git command that reads `input` (a list of paths) ends well.
pub(super) fn feed(dir: &Path, env: &[(&str, &str)], args: &[&str], input: Vec<u8>) -> bool {
    call(dir, env, args, Some(input), LIST_LIMIT).is_some()
}

fn call(
    dir: &Path,
    env: &[(&str, &str)],
    args: &[&str],
    input: Option<Vec<u8>>,
    limit: u64,
) -> Option<Vec<u8>> {
    let mut cmd = host_git::command(dir)?;
    cmd.args(args)
        .envs(env.iter().copied())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if input.is_some() {
        cmd.stdin(Stdio::piped());
    }
    let mut child = cmd.spawn().ok()?;
    if let (Some(input), Some(mut stdin)) = (input, child.stdin.take()) {
        // On its own, so a git that stops reading early never holds this one up.
        std::thread::spawn(move || stdin.write_all(&input));
    }
    let out = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = out.take(limit.saturating_add(1)).read_to_end(&mut bytes);
        bytes
    });
    let deadline = Instant::now() + GIT_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let bytes = reader.join().ok()?;
                return (status.success() && bytes.len() as u64 <= limit).then_some(bytes);
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// A git command's output as trimmed text; `None` on failure or when it says nothing.
pub(super) fn text(dir: &Path, env: &[(&str, &str)], args: &[&str]) -> Option<String> {
    let out = bytes(dir, env, args, LIST_LIMIT)?;
    let line = String::from_utf8_lossy(&out).trim().to_string();
    (!line.is_empty()).then_some(line)
}

/// Whether a git command ends well (its output, if any, is not wanted).
pub(super) fn ok(dir: &Path, env: &[(&str, &str)], args: &[&str]) -> bool {
    bytes(dir, env, args, LIST_LIMIT).is_some()
}
