//! The secret that marks a call as owner-approved.
//!
//! The approval layer (`hq-agent::governance`) asks the owner about exactly one call, and once
//! they say yes it sets [`APPROVED_ARG`] to this process's secret from [`attestation`]. A tool
//! that changes HQ itself refuses to run without it. Every other path (a sub-agent, a driver or
//! follow-up turn, the MCP gateway, a bypass-permissions session, a model that guesses the
//! argument) has no way to learn the secret.

use std::sync::OnceLock;

use serde_json::Value;

/// The reserved argument the approval layer sets after the owner approves a call.
pub const APPROVED_ARG: &str = "_hq_owner_approved";

/// The process-wide secret. Random per run, never logged, never shown to a model.
pub fn attestation() -> &'static str {
    static SECRET: OnceLock<String> = OnceLock::new();
    SECRET.get_or_init(|| format!("{}{}", uuid::Uuid::new_v4(), uuid::Uuid::new_v4()))
}

/// Whether `args` carry the secret.
pub fn granted(args: &Value) -> bool {
    args.get(APPROVED_ARG).and_then(Value::as_str) == Some(attestation())
}

/// What a tool says when a change is attempted without the owner's approval.
pub const REFUSED: &str =
    "this change is made only after the owner approves it in chat; nothing was changed";

/// The tools that run a change only with the secret. The approval layer sets it for exactly these,
/// after the owner approves the call. Reading through them never needs it.
pub const ATTESTED_TOOLS: &[&str] = &[
    "task_lifecycle_set",
    "model_switch",
    "config_edit",
    "remote_mcp_add",
    "remote_mcp_remove",
    "pr_merge",
    "my_tool",
    "routine",
    "desktop_mod",
    "job_card",
    "charter",
    "e2e",
    "phone_adb",
];
