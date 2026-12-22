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
}

/// Sets the account folder (`$1`, `~/` expanded there) and becomes `gws` with the other words.
const REMOTE_SCRIPT: &str = r#"d=$1; shift; case $d in "~/"*) d=$HOME/${d#??};; esac; if [ -n "$d" ]; then GOOGLE_WORKSPACE_CLI_CONFIG_DIR=$d; export GOOGLE_WORKSPACE_CLI_CONFIG_DIR; fi; exec gws "$@""#;

/// The words a named computer runs for `args`.
fn remote_argv(account: &IntakeAccount, args: &[String]) -> Vec<String> {
    let mut argv: Vec<String> = ["/bin/sh", "-c", REMOTE_SCRIPT, "sh"]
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
            None => run_here(account, args).await,
            Some(host) => run_on(host.clone(), remote_argv(account, args)).await,
        }
    }
}

async fn run_here(account: &IntakeAccount, args: &[String]) -> Result<Output> {
    let mut command = tokio::process::Command::new(hq_core::paths::resolve_gws_binary());
    command.args(args).kill_on_drop(true);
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
            std::slice::from_ref(&hostile),
        );
        let out = std::process::Command::new(&argv[0])
            .args(&argv[1..])
            .env_clear()
            .env("HOME", "/home/someone")
            .env("PATH", dir.path())
            .current_dir(dir.path())
            .output()
            .unwrap();
        let said = String::from_utf8(out.stdout).unwrap();
        assert_eq!(said, format!("/home/someone/.config/gws-work\n{hostile}\n"));
        assert!(!dir.path().join("pwned").exists());
    }

    #[test]
    fn without_a_folder_gws_keeps_its_default() {
        let argv = remote_argv(&account(None), &["drive".to_string()]);
        assert_eq!(argv[4..], [String::new(), "drive".to_string()]);
    }

    /// The host refuses a command word that looks like a secret.
    #[test]
    fn the_fixed_script_is_not_mistaken_for_a_secret() {
        for word in remote_argv(&account(Some("~/.config/gws")), &[]) {
            assert!(!hq_core::redact::looks_like_credential(&word), "{word}");
        }
    }
}
