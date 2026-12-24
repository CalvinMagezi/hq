//! Running `gws` for an intake account: on this machine, or on the computer named for it.
//!
//! Only fixed, read-only calls built by this module's callers reach it. On a named computer the
//! account's config folder goes as a positional word to a fixed script, so nothing from a calendar
//! or a document is ever read by a shell.

use std::time::Duration;

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use hq_core::config::IntakeAccount;

const LOCAL_TIMEOUT: Duration = Duration::from_secs(60);
const REMOTE_TIMEOUT_SECS: u64 = 90;
const ERROR_CHARS: usize = 200;
/// Bytes of an exported document that are read: the notes come before the transcript, and a
/// computer keeps 64 KB of output.
const EXPORT_BYTES: usize = 60_000;
const EXPORT_FILE: &str = "notes.md";

/// What one call printed.
#[derive(Debug, Clone, Default)]
pub struct Output {
    pub stdout: String,
    /// The computer cut the output, so it is not the whole answer.
    pub truncated: bool,
}

#[async_trait]
pub trait Gws: Send + Sync {
    /// Runs `gws <args>` signed in as `account`.
    async fn run(&self, account: &IntakeAccount, args: &[String]) -> Result<Output>;

    /// The start of a document as markdown. `file_id` is a Drive id and nothing else.
    async fn export(&self, account: &IntakeAccount, file_id: &str) -> Result<String>;
}

/// The words after `gws` that export `file_id`.
fn export_args(file_id: &str) -> Result<Vec<String>> {
    if file_id.is_empty()
        || !file_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        bail!("not a Drive file id");
    }
    let params = serde_json::json!({"fileId": file_id, "mimeType": "text/markdown"});
    Ok(["drive", "files", "export", "--params"]
        .into_iter()
        .map(String::from)
        .chain([params.to_string()])
        .collect())
}

/// Sets the account folder (`$1`, `~/` expanded there) and becomes `gws` with the other words.
const REMOTE_SCRIPT: &str = r#"d=$1; shift; case $d in "~/"*) d=$HOME/${d#??};; esac; if [ -n "$d" ]; then GOOGLE_WORKSPACE_CLI_CONFIG_DIR=$d; export GOOGLE_WORKSPACE_CLI_CONFIG_DIR; fi; exec gws "$@""#;

/// Like [`REMOTE_SCRIPT`], for a call that writes a file: in a folder of its own, printed up to
/// [`EXPORT_BYTES`] and removed.
const REMOTE_EXPORT_SCRIPT: &str = r#"d=$1; shift; case $d in "~/"*) d=$HOME/${d#??};; esac; if [ -n "$d" ]; then GOOGLE_WORKSPACE_CLI_CONFIG_DIR=$d; export GOOGLE_WORKSPACE_CLI_CONFIG_DIR; fi; t=$(mktemp -d) || exit 1; cd "$t" || exit 1; gws "$@" -o notes.md >/dev/null; s=$?; if [ $s -eq 0 ]; then head -c 60000 notes.md; fi; cd /; rm -rf "$t"; exit $s"#;

/// The words a named computer runs for `args`, under `script`.
fn remote_argv(account: &IntakeAccount, script: &str, args: &[String]) -> Vec<String> {
    let mut argv: Vec<String> = ["/bin/sh", "-c", script, "sh"]
        .into_iter()
        .map(String::from)
        .collect();
    argv.push(account.config_dir.clone().unwrap_or_default());
    argv.extend_from_slice(args);
    argv
}

fn failed(code: Option<i32>, said: &str) -> anyhow::Error {
    let line: String = said
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("Using keyring"))
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(ERROR_CHARS)
        .collect();
    anyhow::anyhow!(
        "gws failed (exit {}): {line}",
        code.map_or_else(|| "none".to_string(), |c| c.to_string())
    )
}

/// The real `gws`.
pub struct SystemGws;

#[async_trait]
impl Gws for SystemGws {
    async fn run(&self, account: &IntakeAccount, args: &[String]) -> Result<Output> {
        match &account.host {
            None => run_here(account, args, None).await,
            Some(host) => run_on(host.clone(), remote_argv(account, REMOTE_SCRIPT, args)).await,
        }
    }

    async fn export(&self, account: &IntakeAccount, file_id: &str) -> Result<String> {
        let args = export_args(file_id)?;
        if let Some(host) = &account.host {
            let argv = remote_argv(account, REMOTE_EXPORT_SCRIPT, &args);
            return Ok(run_on(host.clone(), argv).await?.stdout);
        }
        let dir = tempfile::tempdir().context("no temporary folder")?;
        let mut args = args;
        args.extend(["-o".to_string(), EXPORT_FILE.to_string()]);
        run_here(account, &args, Some(dir.path())).await?;
        let mut bytes =
            std::fs::read(dir.path().join(EXPORT_FILE)).context("gws wrote no document")?;
        bytes.truncate(EXPORT_BYTES);
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }
}

async fn run_here(
    account: &IntakeAccount,
    args: &[String],
    folder: Option<&std::path::Path>,
) -> Result<Output> {
    let mut command = tokio::process::Command::new(hq_core::paths::resolve_gws_binary());
    command.args(args).kill_on_drop(true);
    if let Some(folder) = folder {
        command.current_dir(folder);
    }
    if let Some(dir) = account.local_dir() {
        command.env("GOOGLE_WORKSPACE_CLI_CONFIG_DIR", dir);
    }
    let out = tokio::time::timeout(LOCAL_TIMEOUT, command.output())
        .await
        .context("gws did not finish in time")?
        .context("could not start gws on this machine")?;
    if !out.status.success() {
        let said = [out.stderr.as_slice(), out.stdout.as_slice()].concat();
        return Err(failed(out.status.code(), &String::from_utf8_lossy(&said)));
    }
    Ok(Output {
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        truncated: false,
    })
}

async fn run_on(host_name: String, argv: Vec<String>) -> Result<Output> {
    tokio::task::spawn_blocking(move || {
        let host = crate::agent_host::host(Some(&host_name))?;
        let done = host
            .exec(&crate::agent_host::ExecAsk {
                argv,
                cwd: "/".to_string(),
                timeout_secs: Some(REMOTE_TIMEOUT_SECS),
                wall: Some(crate::agent_host::ExecWall::Logins),
            })
            .with_context(|| format!("{host_name} did not run gws"))?;
        if done.timed_out {
            bail!("gws on {host_name} did not finish in time");
        }
        if done.exit_code != Some(0) {
            let said = format!("{} {}", done.stderr, done.stdout);
            return Err(failed(done.exit_code, &said));
        }
        Ok(Output {
            stdout: done.stdout,
            truncated: done.truncated,
        })
    })
    .await?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account(dir: Option<&str>) -> IntakeAccount {
        IntakeAccount {
            label: "work".into(),
            host: Some("laptop".into()),
            config_dir: dir.map(String::from),
        }
    }

    /// The script, run for real with a stand-in `gws`: the folder is expanded and every word
    /// arrives as written, whatever it holds.
    #[cfg(unix)]
    #[test]
    fn the_remote_script_passes_words_through_untouched() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let gws = dir.path().join("gws");
        std::fs::write(
            &gws,
            "#!/bin/sh\necho \"$GOOGLE_WORKSPACE_CLI_CONFIG_DIR\"\nfor a in \"$@\"; do echo \"$a\"; done\n",
        )
        .unwrap();
        std::fs::set_permissions(&gws, std::fs::Permissions::from_mode(0o755)).unwrap();
        let hostile = "{\"q\":\"$(touch pwned); `id` 'x'\"}".to_string();
        let argv = remote_argv(
            &account(Some("~/.config/gws-work")),
            REMOTE_SCRIPT,
            std::slice::from_ref(&hostile),
        );
        let out = std::process::Command::new(&argv[0])
            .args(&argv[1..])
            .env_clear()
            .env("HOME", "/home/user")
            .env("PATH", dir.path())
            .current_dir(dir.path())
            .output()
            .unwrap();
        let said = String::from_utf8(out.stdout).unwrap();
        assert_eq!(said, format!("/home/user/.config/gws-work\n{hostile}\n"));
        assert!(!dir.path().join("pwned").exists());
    }

    #[test]
    fn without_a_folder_gws_keeps_its_default() {
        let argv = remote_argv(&account(None), REMOTE_SCRIPT, &["drive".to_string()]);
        assert_eq!(argv[4..], [String::new(), "drive".to_string()]);
    }

    /// The host refuses a command word that looks like a secret.
    #[test]
    fn the_fixed_script_is_not_mistaken_for_a_secret() {
        for script in [REMOTE_SCRIPT, REMOTE_EXPORT_SCRIPT] {
            for word in remote_argv(&account(Some("~/.config/gws")), script, &[]) {
                assert!(!hq_core::redact::looks_like_credential(&word), "{word}");
            }
        }
    }

    /// The export script, run for real: the document is printed and its folder removed.
    #[cfg(unix)]
    #[test]
    fn the_export_script_prints_the_file_and_leaves_nothing() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let gws = dir.path().join("gws");
        std::fs::write(
            &gws,
            "#!/bin/sh\nwhile [ \"$1\" != -o ]; do shift; done\npwd > \"$2\"\necho saved\n",
        )
        .unwrap();
        std::fs::set_permissions(&gws, std::fs::Permissions::from_mode(0o755)).unwrap();
        let argv = remote_argv(
            &account(None),
            REMOTE_EXPORT_SCRIPT,
            &export_args("abc_123").unwrap(),
        );
        let path = format!("{}:/usr/bin:/bin", dir.path().display());
        let out = std::process::Command::new(&argv[0])
            .args(&argv[1..])
            .env_clear()
            .env("PATH", path)
            .output()
            .unwrap();
        assert!(out.status.success());
        let said = String::from_utf8(out.stdout).unwrap();
        assert!(said.trim().starts_with('/'), "{said}");
        assert!(!std::path::Path::new(said.trim()).exists());
        assert!(export_args("../etc").is_err());
    }
}
