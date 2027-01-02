//! External CLI harness runner: one strict subprocess invocation.

use anyhow::Result;
use std::path::Path;
use std::process::{Output, Stdio};

/// [`tokio::process::Command::output`] for a program that starts programs of its own. It leads its
/// own process group, and dropping this future (Stop, a timeout) kills the whole group.
/// `kill_on_drop` alone reaches only the first process and leaves the rest running.
///
/// A run that ends on its own keeps whatever it left in the background, as before.
pub async fn output_of_group(cmd: &mut tokio::process::Command) -> std::io::Result<Output> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    cmd.process_group(0);
    let child = cmd.spawn()?;
    #[cfg(unix)]
    let mut group = Group(child.id());
    let output = child.wait_with_output().await?;
    #[cfg(unix)]
    {
        group.0 = None;
    }
    Ok(output)
}

/// A process group to kill unless its leader ran to the end.
#[cfg(unix)]
struct Group(Option<u32>);

#[cfg(unix)]
impl Drop for Group {
    fn drop(&mut self) {
        // The leader's pid is the group's id. A group id is not reused while it has members.
        let Some(id) = self.0.and_then(|id| i32::try_from(id).ok()) else {
            return;
        };
        if id > 1 {
            // SAFETY: a signal to a process group this function created; no memory is touched.
            unsafe { libc::killpg(id, libc::SIGKILL) };
        }
    }
}

/// Run an external CLI as a single invocation, rejecting a non-zero process
/// exit even when the process wrote text to stdout or stderr, so the caller
/// can drive retry or provider fallback from the exit status.
pub async fn run_external_cli_harness_strict(
    binary: &std::path::Path,
    extra_args: &[&str],
    prompt_arg: &str,
    cwd: Option<&Path>,
    timeout_secs: u64,
) -> Result<String> {
    use tokio::process::Command;

    let mut cmd = Command::new(binary);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    for arg in extra_args {
        cmd.arg(arg);
    }
    cmd.arg(prompt_arg);

    let output = match tokio::time::timeout(
        std::time::Duration::from_secs(timeout_secs),
        output_of_group(&mut cmd),
    )
    .await
    {
        Ok(Ok(out)) => out,
        Ok(Err(e)) => anyhow::bail!(
            "external harness: failed to spawn {}: {e}",
            binary.display()
        ),
        Err(_) => anyhow::bail!(
            "external harness: {} timed out after {timeout_secs}s",
            binary.display()
        ),
    };

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        anyhow::bail!(
            "external harness: {} exited with {}{}{}",
            binary.display(),
            output.status,
            if stderr.is_empty() { "" } else { ": stderr: " },
            if stderr.is_empty() {
                stdout.as_str()
            } else {
                stderr.as_str()
            },
        );
    }

    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A program this one started, named by the pid it wrote to `file`, is gone.
    #[cfg(unix)]
    async fn gone(file: &Path) -> bool {
        let pid = std::fs::read_to_string(file).unwrap().trim().to_string();
        for _ in 0..200 {
            // A killed process with no parent left to reap it shows as a zombie.
            let state = std::process::Command::new("ps")
                .args(["-o", "stat=", "-p", &pid])
                .output()
                .unwrap();
            let state = String::from_utf8_lossy(&state.stdout).trim().to_string();
            if state.is_empty() || state.starts_with('Z') {
                return true;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        false
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn stopping_the_runner_ends_what_the_program_started() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("pid");
        let script = format!("sleep 30 & echo $! > {}; wait", file.display());
        let args = ["-c", script.as_str()];
        let run = run_external_cli_harness_strict(Path::new("/bin/sh"), &args, "x", None, 30);
        let started = async {
            while std::fs::read_to_string(&file).map_or(true, |s| !s.ends_with('\n')) {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        };
        // Dropping the run, as Stop does.
        tokio::select! {
            out = run => panic!("ended on its own: {out:?}"),
            () = started => {}
        }

        assert!(
            gone(&file).await,
            "the program's own child is still running"
        );
    }

    #[tokio::test]
    async fn strict_runner_rejects_nonzero_exit_even_with_output() {
        let err = run_external_cli_harness_strict(
            Path::new("/bin/sh"),
            &[
                "-c",
                "echo partial-output; echo authentication failed >&2; exit 7",
            ],
            "prompt",
            None,
            30,
        )
        .await
        .expect_err("non-zero CLI exit must be an error");

        let message = err.to_string();
        assert!(message.contains("exited with"));
        assert!(message.contains("authentication failed"));
    }
}
