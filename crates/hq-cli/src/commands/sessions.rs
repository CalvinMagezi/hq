//! `hq sessions` — manage long-lived harness sessions from the terminal.

use anyhow::Result;
use hq_core::config::HqConfig;
use std::sync::Arc;

fn open_db(config: &HqConfig) -> Result<Arc<hq_db::Database>> {
    Ok(Arc::new(hq_db::Database::open(&config.db_path())?))
}

fn print_json(value: &serde_json::Value) {
    println!(
        "{}",
        serde_json::to_string_pretty(value).unwrap_or_default()
    );
}

/// The `spawn` flags.
#[derive(Debug, Default)]
pub struct SpawnOpts {
    pub cwd: Option<String>,
    pub label: Option<String>,
    pub host: Option<String>,
    /// `code`, `monitor`, `research`, `review` or `general`; blank is the harness's default.
    pub purpose: Option<String>,
    /// Sessions a monitor or reviewer watches.
    pub observe: Vec<String>,
    /// HQ task the session works on.
    pub task: Option<String>,
    /// Model to start the agent on; `None` is its own default.
    pub model: Option<String>,
    /// A branch to work on in a git worktree of its own.
    pub branch: Option<String>,
    /// The ref a new `branch` starts at; `None` is the folder's current commit.
    pub from: Option<String>,
    /// Paths it writes to in a folder it shares.
    pub owns: Vec<String>,
    /// The command policy to run under; `None` is its purpose's.
    pub policy: Option<String>,
}

pub async fn run(
    config: &HqConfig,
    sub: &str,
    arg1: Option<String>,
    prompt: Option<String>,
    opts: SpawnOpts,
    lines: usize,
) -> Result<()> {
    let SpawnOpts {
        cwd,
        label,
        host,
        purpose,
        observe,
        task,
        model,
        branch,
        from,
        owns,
        policy,
    } = opts;
    let db = open_db(config)?;

    match sub {
        "list" => {
            let result = hq_tools::harness_session::list(&db, None)?;
            let empty = vec![];
            let sessions = result
                .get("sessions")
                .and_then(|s| s.as_array())
                .unwrap_or(&empty);
            if sessions.is_empty() {
                println!(
                    "No harness sessions. Start one: hq sessions spawn <harness> --prompt '...'"
                );
                return Ok(());
            }
            println!(
                "{:<24} {:<12} {:<9} {:<8} {:<8} LABEL",
                "SESSION", "HARNESS", "STATUS", "HOST", "AGENT"
            );
            for s in sessions {
                let row = &s["session"];
                println!(
                    "{:<24} {:<12} {:<9} {:<8} {:<8} {}",
                    row["id"].as_str().unwrap_or("-"),
                    row["harness"].as_str().unwrap_or("-"),
                    row["status"].as_str().unwrap_or("-"),
                    row["host"].as_str().unwrap_or("-"),
                    agent_column(s),
                    row["label"].as_str().unwrap_or(""),
                );
            }
        }
        "spawn" => {
            let harness = arg1.ok_or_else(|| {
                anyhow::anyhow!(
                    "usage: hq sessions spawn <harness> [--prompt ...] [--cwd ...] [--label ...] [--purpose ...] [--task ...] [--observe <id>]... [--branch <name> [--from <ref>]] [--owns <path>]..."
                )
            })?;
            if from.as_deref().is_some_and(|f| !f.trim().is_empty())
                && branch.as_deref().is_none_or(|b| b.trim().is_empty())
            {
                anyhow::bail!("--from goes with --branch");
            }
            let from = from.map(|f| f.trim().to_string()).filter(|f| !f.is_empty());
            let purpose = hq_tools::harness_session::Purpose::parse_opt(purpose.as_deref())?;
            // No --cwd, or one the host does not have: a folder in that machine's HQ folder.
            let cwd = match cwd.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
                Some(c) => {
                    let wanted = hq_tools::harness_session::require_cwd(Some(c))?;
                    let host_handle = hq_tools::agent_host::host(host.as_deref())?;
                    if host_handle.dir_exists(&wanted) == Some(false) {
                        let start = hq_tools::harness_session::workspace_start_dir(
                            &*host_handle,
                            Some(&wanted),
                            label.as_deref().unwrap_or(""),
                            &harness,
                        )?;
                        eprintln!("{}", start.note.unwrap_or_default());
                        start.path
                    } else {
                        wanted
                    }
                }
                None => {
                    let host_handle = hq_tools::agent_host::host(host.as_deref())?;
                    let start = hq_tools::harness_session::workspace_start_dir(
                        &*host_handle,
                        None,
                        label.as_deref().unwrap_or(""),
                        &harness,
                    )?;
                    eprintln!("{}", start.note.unwrap_or_default());
                    start.path
                }
            };
            let result = hq_tools::harness_session::spawn_with(
                &db,
                hq_tools::harness_session::SpawnRequest {
                    origin: None,
                    host: host.as_deref(),
                    harness: &harness,
                    prompt: prompt.as_deref(),
                    cwd: &cwd,
                    label: label.as_deref().unwrap_or(""),
                    mission_id: task.as_deref().map(str::trim).filter(|t| !t.is_empty()),
                    watch: None,
                    parent: None,
                    goal: Default::default(),
                    purpose,
                    observe: &observe,
                    model: model.as_deref(),
                    worktree: branch
                        .map(|b| b.trim().to_string())
                        .filter(|b| !b.is_empty())
                        .map(|name| hq_tools::agent_host::WorktreeBase::Branch {
                            name,
                            from: from.clone(),
                        }),
                    owns: &owns,
                    policy: policy.as_deref(),
                },
            )
            .await?;
            print_json(&result);
        }
        "stats" => {
            use hq_tools::harness_session::events::{Reader, Scope};
            let task = task.as_deref().map(str::trim).filter(|t| !t.is_empty());
            let scope = match (arg1, task) {
                (Some(root), None) => Scope::Team(root),
                (None, Some(task)) => Scope::Task(task.to_string()),
                (None, None) => Scope::All,
                (Some(_), Some(_)) => {
                    anyhow::bail!(
                        "usage: hq sessions stats [<root session id>] [--task <id>], one of the two"
                    )
                }
            };
            let result = hq_tools::harness_session::stats::report(&db, &scope, &Reader::default())?;
            print_json(&result);
        }
        "status" => {
            let id =
                arg1.ok_or_else(|| anyhow::anyhow!("usage: hq sessions status <session-id>"))?;
            print_json(&hq_tools::harness_session::status(&db, &id)?);
        }
        "logs" => {
            let id = arg1.ok_or_else(|| anyhow::anyhow!("usage: hq sessions logs <session-id>"))?;
            let result = hq_tools::harness_session::tail_log(&db, &id, lines)?;
            if let Some(log_lines) = result.get("lines").and_then(|l| l.as_array()) {
                for line in log_lines {
                    println!("{}", line.as_str().unwrap_or(""));
                }
            }
        }
        "send" => {
            let id = arg1.ok_or_else(|| {
                anyhow::anyhow!("usage: hq sessions send <session-id> --prompt '...'")
            })?;
            let text = prompt.ok_or_else(|| anyhow::anyhow!("--prompt is required for send"))?;
            print_json(&hq_tools::harness_session::send(
                &db,
                &id,
                &text,
                None,
                hq_tools::harness_session::answer::Answerer::Owner,
            )?);
        }
        "stop" => {
            let id = arg1.ok_or_else(|| anyhow::anyhow!("usage: hq sessions stop <session-id>"))?;
            print_json(&hq_tools::harness_session::stop(&db, &id)?);
        }
        "revoke-unsandboxed" => {
            let usage = "usage: hq sessions revoke-unsandboxed <session-id | all>";
            let target = arg1.ok_or_else(|| anyhow::anyhow!(usage))?;
            // Stopping the session is how the approval is taken back: a sandbox cannot be applied
            // to a process that is already running. It stays resumable, and resumes sandboxed.
            let report = if target == "all" {
                let done = hq_tools::harness_session::unsandboxed::revoke_all(&db, "revoked")?;
                serde_json::json!({
                    "revoked": done.ended.iter().map(|e| &e.session).collect::<Vec<_>>(),
                    "failed": done.failed.iter()
                        .map(|(id, why)| serde_json::json!({ "session_id": id, "error": why }))
                        .collect::<Vec<_>>(),
                })
            } else {
                let ended =
                    hq_tools::harness_session::unsandboxed::revoke(&db, &target, "revoked")?
                        .ok_or_else(|| {
                            anyhow::anyhow!("session '{target}' has no approval to take back")
                        })?;
                serde_json::json!({ "revoked": [ended.session], "stopped": ended.stopped })
            };
            print_json(&report);
        }
        "resume" => {
            let id = arg1.ok_or_else(|| {
                anyhow::anyhow!("usage: hq sessions resume <session-id> [--prompt ...]")
            })?;
            let result = hq_tools::harness_session::resume(&db, &id, prompt.as_deref()).await?;
            print_json(&result);
        }
        other => {
            anyhow::bail!(
                "unknown subcommand '{other}'. Use: list, spawn, status, logs, send, stop, resume, revoke-unsandboxed"
            );
        }
    }
    Ok(())
}

/// Live the host status, or why there is none (`away` for an unreachable host).
fn agent_column(view: &serde_json::Value) -> &str {
    if view["reachable"] == false {
        return "away";
    }
    match view["agent_status"].as_str() {
        Some(status) => status,
        None if view["alive"] == true => "up",
        None => "-",
    }
}
