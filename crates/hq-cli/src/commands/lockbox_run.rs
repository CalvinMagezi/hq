//! `hq lockbox run -- <program>`: one program with a one-hour pass that only looks
//! (`hq_tools::google::lend`).
//!
//! The pass comes from the machine the Lockbox is on. In a helper's shell HQ is asked with the
//! helper's own session secret, on a paired device with that device's key, and at the owner's
//! terminal on the Lockbox's own machine it is opened there. The pass is put in the program's
//! environment, never in its arguments and never on the screen; what the program prints through a
//! pipe has it taken out, since that is what a helper reads.

use std::io::{IsTerminal, Read, Write};
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use hq_core::config::HqConfig;
use hq_tools::google::{lend, sign_in};
use serde_json::{Value, json};
use zeroize::Zeroizing;

const ASK_AGAIN: Duration = Duration::from_secs(3);
/// How long to wait for the owner before giving up. Asking again later finds the same card.
const PATIENCE: Duration = Duration::from_secs(240);
const REPLACEMENT: &[u8] = b"[REDACTED]";

pub async fn run(
    config: &HqConfig,
    account: &str,
    variable: &str,
    command: &[String],
) -> Result<()> {
    if !is_token_variable(variable) {
        bail!("--env names a variable that holds a token, such as GOOGLE_WORKSPACE_CLI_TOKEN");
    }
    let token = pass(config, account).await?;
    let code = start(variable, &token, command)?;
    std::process::exit(code);
}

/// A name like `EXAMPLE_TOKEN`, so nothing that changes how the program runs (`PATH`, `LD_PRELOAD`) can
/// be set.
fn is_token_variable(name: &str) -> bool {
    name.ends_with("_TOKEN")
        && name
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

async fn pass(config: &HqConfig, account: &str) -> Result<Zeroizing<String>> {
    let env = |k| std::env::var(k).ok().filter(|v| !v.is_empty());
    // A helper is itself first, also when it runs on the machine the Lockbox is on.
    if let Some(key) = env(hq_host::SESSION_TOKEN_ENV) {
        let url = env(hq_host::SESSION_URL_ENV)
            .context("this helper was started by an older HQ and cannot ask for a pass")?;
        return from_hub(&url, &key, account).await;
    }
    if let Some(file) = env(hq_host::SESSION_FILE_ENV) {
        let text = std::fs::read_to_string(&file).context("this helper's HQ connection")?;
        let (url, key) = hq_host::endpoint_in(&text).context("this helper has no HQ connection")?;
        return from_hub(&url, &key, account).await;
    }
    let lockbox = hq_lockbox::installed()?;
    if !sign_in::accounts(&lockbox, |_| true).is_empty() {
        return Ok(lend::to_owner(&lockbox, account).await?.token);
    }
    let hubs = hq_db::bridge_setup::hub_remotes(&hq_db::bridge_setup::setups_of(config));
    match hubs.as_slice() {
        [] => bail!(
            "There is no Google sign-in on this computer, and it is not paired with an HQ that has \
             one. Sign in once in HQ: Settings, Lockbox, Connect Google."
        ),
        [hub] => {
            from_hub(
                &hub.url,
                hub.api_key.as_deref().unwrap_or_default(),
                account,
            )
            .await
        }
        _ => {
            bail!("this computer is paired with more than one HQ, so it is not clear which to ask")
        }
    }
}

async fn from_hub(url: &str, key: &str, account: &str) -> Result<Zeroizing<String>> {
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(60))
        .build()?;
    let ask = json!({
        "jsonrpc": "2.0", "id": 1, "method": lend::METHOD, "params": {"account": account},
    });
    let started = std::time::Instant::now();
    let mut told = false;
    loop {
        let answer: Value = http
            .post(url)
            .bearer_auth(key)
            .json(&ask)
            .send()
            .await
            .map_err(|e| anyhow::anyhow!("HQ could not be reached: {}", e.without_url()))?
            .json()
            .await
            .context("HQ's answer was not understood")?;
        if let Some(why) = answer.pointer("/error/message").and_then(Value::as_str) {
            if why == "Method not found" {
                bail!("the HQ this computer is paired with is too old to give a pass: update it");
            }
            bail!("HQ gave no pass: {why}");
        }
        if let Some(token) = answer.pointer("/result/token").and_then(Value::as_str) {
            return Ok(Zeroizing::new(token.to_string()));
        }
        if answer.pointer("/result/waiting").is_none() {
            bail!("HQ's answer was not understood");
        }
        if !told {
            eprintln!("HQ asked the owner. This goes on once they say yes in HQ.");
            told = true;
        }
        if started.elapsed() > PATIENCE {
            bail!(
                "No answer from the owner yet. Run this again later: the request still waits in HQ."
            );
        }
        tokio::time::sleep(ASK_AGAIN).await;
    }
}

/// Runs the program and returns how it ended.
fn start(variable: &str, token: &str, command: &[String]) -> Result<i32> {
    let (program, words) = command.split_first().context("no program was named")?;
    let piped = |terminal: bool| {
        if terminal {
            Stdio::inherit()
        } else {
            Stdio::piped()
        }
    };
    let mut child = Command::new(program)
        .args(words)
        .env(variable, token)
        .stdout(piped(std::io::stdout().is_terminal()))
        .stderr(piped(std::io::stderr().is_terminal()))
        .spawn()
        .with_context(|| format!("{program} could not be started"))?;
    let (out, err) = (child.stdout.take(), child.stderr.take());
    std::thread::scope(|s| {
        if let Some(out) = out {
            s.spawn(|| without(token.as_bytes(), out, std::io::stdout()));
        }
        if let Some(err) = err {
            s.spawn(|| without(token.as_bytes(), err, std::io::stderr()));
        }
    });
    Ok(child.wait()?.code().unwrap_or(1))
}

/// Copies `from` to `to` with every `secret` in it replaced, also one that arrives in two pieces.
fn without(secret: &[u8], mut from: impl Read, mut to: impl Write) {
    let mut held: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 16 * 1024];
    while let Ok(n @ 1..) = from.read(&mut chunk) {
        held.extend_from_slice(&chunk[..n]);
        let mut done = 0;
        while let Some(at) = find(&held[done..], secret) {
            if to.write_all(&held[done..done + at]).is_err() || to.write_all(REPLACEMENT).is_err() {
                return;
            }
            done += at + secret.len();
        }
        // The end may be the start of one: only that much waits, so a prompt still shows at once.
        let rest = &held[done..];
        let keep = (1..secret.len().min(rest.len() + 1))
            .rev()
            .find(|k| rest.ends_with(&secret[..*k]))
            .unwrap_or(0);
        if to.write_all(&rest[..rest.len() - keep]).is_err() || to.flush().is_err() {
            return;
        }
        held.drain(..held.len() - keep);
    }
    let _ = to.write_all(&held);
    let _ = to.flush();
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return None;
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gives its text a few bytes at a time.
    struct Drip<'a>(&'a [u8], usize);
    impl Read for Drip<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = self.1.min(self.0.len()).min(buf.len());
            buf[..n].copy_from_slice(&self.0[..n]);
            self.0 = &self.0[n..];
            Ok(n)
        }
    }

    #[test]
    fn the_pass_is_taken_out_of_what_a_program_prints_however_it_arrives() {
        let text = b"a ya29.secret b ya29.secretya29.secret ya29.se end ya29.";
        for step in 1..text.len() {
            let mut out = Vec::new();
            without(b"ya29.secret", Drip(text, step), &mut out);
            assert_eq!(
                String::from_utf8(out).unwrap(),
                "a [REDACTED] b [REDACTED][REDACTED] ya29.se end ya29.",
                "{step}"
            );
        }
    }

    #[test]
    fn only_a_token_variable_is_set() {
        assert!(is_token_variable("GOOGLE_WORKSPACE_CLI_TOKEN"));
        for bad in ["PATH", "LD_PRELOAD", "my_token", "A=B_TOKEN", ""] {
            assert!(!is_token_variable(bad), "{bad}");
        }
    }

    #[test]
    fn the_program_gets_the_pass_in_its_environment_and_its_ending_is_kept() {
        let sh = |line: &str| vec!["sh".to_string(), "-c".into(), line.into()];
        let run = |line| start("X_TOKEN", "ya29.secret", &sh(line)).unwrap();
        assert_eq!(run("test \"$X_TOKEN\" = ya29.secret"), 0);
        assert_eq!(run("exit 7"), 7);
        assert!(start("X_TOKEN", "t", &["/no/such/program".into()]).is_err());
    }
}
