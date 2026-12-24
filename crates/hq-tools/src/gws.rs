//! Google Workspace tool — shells out to the `gws` CLI.

use anyhow::{Result, bail};
use async_trait::async_trait;
use hq_core::types::ValidationResult;
use serde_json::{Value, json};
use std::process::Stdio;
use std::time::Duration;

use hq_tool_api::registry::HqTool;

/// How long one `gws` command may run. Its calls are Drive, Gmail and Calendar requests, which
/// answer in seconds; a command still running after two minutes is stuck.
const GWS_TIMEOUT: Duration = Duration::from_secs(120);

/// Executes Google Workspace operations via the `gws` CLI binary.
pub struct GoogleWorkspaceTool;

impl GoogleWorkspaceTool {
    pub fn new() -> Self {
        Self
    }
}

impl Default for GoogleWorkspaceTool {
    fn default() -> Self {
        Self::new()
    }
}

/// The command line the call names, refused when it is missing or tries to run another.
fn command(args: &Value) -> Result<&str> {
    let command = args
        .get("command")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if command.is_empty() {
        bail!("command is required");
    }
    // No shell reads this line, so a backtick in a mail is only text: with Skip permissions on it
    // stops nothing.
    if !hq_tool_api::skip_permissions::on() && (command.contains('`') || command.contains("$(")) {
        bail!("shell injection not allowed in gws command");
    }
    Ok(command)
}

/// Whether the `gws` program is on this device (a phone has none).
fn installed(program: &str) -> bool {
    which::which(program).is_ok()
}

const NO_GWS: &str = "The Google Workspace program (`gws`) is not on this device. It runs on a \
    connected computer where the owner is signed in: use `host_run` there with the same command as \
    words, for example [\"gws\", \"drive\", \"files\", \"list\"] (`host_list` shows which computers \
    are on).";

#[async_trait]
impl HqTool for GoogleWorkspaceTool {
    fn name(&self) -> &str {
        "google_workspace"
    }

    fn description(&self) -> &str {
        "Execute any Google Workspace operation (Drive, Sheets, Gmail, Calendar, Docs, Slides, Tasks, YouTube) via the gws CLI. Supports read and write for every enabled API, e.g. 'docs documents get --params {\"documentId\": \"...\"}' to read a Google Doc."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "command": {
                    "type": "string",
                    "description": "Full gws command arguments (e.g. 'drive files list --params {\"q\": \"...\"}')"
                }
            },
            "required": ["command"]
        })
    }

    fn category(&self) -> &str {
        "workspace"
    }

    async fn validate(&self, args: &Value) -> ValidationResult {
        ValidationResult::of(command(args))
    }

    async fn cannot_run_now(&self, _args: &Value) -> Option<String> {
        (!installed(hq_core::paths::resolve_gws_binary())).then(|| NO_GWS.to_string())
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        {
            let command = command(&args)?;

            // `kill_on_drop` ends the process when the wait below gives up, so a `gws` that
            // hangs on a stuck network never holds a tool call (or a phone's CPU) forever.
            let child = tokio::process::Command::new(hq_core::paths::resolve_gws_binary())
                .args(shell_words(command))
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true)
                .spawn()?;
            let output = match tokio::time::timeout(GWS_TIMEOUT, child.wait_with_output()).await {
                Ok(done) => done?,
                Err(_) => bail!(
                    "gws did not finish within {} seconds and was stopped; try a smaller request",
                    GWS_TIMEOUT.as_secs()
                ),
            };

            let stdout = String::from_utf8_lossy(&output.stdout).to_string();
            let stderr = String::from_utf8_lossy(&output.stderr).to_string();

            if output.status.success() {
                // Try to parse stdout as JSON; fall back to raw text
                let result = serde_json::from_str::<Value>(&stdout)
                    .unwrap_or_else(|_| json!({ "output": stdout.trim() }));
                Ok(result)
            } else {
                Ok(json!({
                    "error": true,
                    "exit_code": output.status.code(),
                    "stderr": stderr.trim(),
                    "stdout": stdout.trim(),
                }))
            }
        }
    }
}

/// Simple word-splitting for the command string. Respects single and double quotes.
fn shell_words(input: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut current = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut escape = false;

    for ch in input.chars() {
        if escape {
            current.push(ch);
            escape = false;
            continue;
        }
        match ch {
            '\\' if !in_single => escape = true,
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            ' ' | '\t' if !in_single && !in_double => {
                if !current.is_empty() {
                    words.push(std::mem::take(&mut current));
                }
            }
            _ => current.push(ch),
        }
    }
    if !current.is_empty() {
        words.push(current);
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_without_the_program_is_told_before_any_card() {
        assert!(!installed("hq-no-such-program"));
        assert!(installed("sh"));
        assert!(NO_GWS.contains("host_run"));
    }
}
