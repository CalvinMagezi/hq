//! Tool definitions and registry for Agent-HQ.
//!
//! Provides the `HqTool` trait, a `ToolRegistry`, and built-in tool
//! implementations for vault operations, skills, agents, Google Workspace,
//! image generation, TTS, DrawIt diagrams, benchmarking, webmail, planning,
//! browser automation, and workflow orchestration.

pub mod a2a;
pub mod agent_comm;
pub mod agents;
pub mod ask;
pub mod background_turns;
pub mod harness_alias;
pub mod lane_gate;
pub mod lane_pace;
pub mod lane_quotas;
pub mod presence;
pub mod subagent_runs;

pub mod agent_host;
pub mod approval_note;
pub mod brand;
pub mod budget_status;
pub mod calendar;
pub mod capabilities;
pub mod collection_tip;
pub mod config_edit;
pub mod contacts;
pub mod context_gateway;
pub mod convert;
pub mod copilot_credits;
pub mod deliver;
pub mod device_actions;
pub mod external_runner;
pub mod finance;
pub mod github;
#[cfg(feature = "gws")]
pub mod gws;
pub mod harness_chunk;
pub mod harness_session;
pub mod harness_usage;
pub mod harness_usage_collect;
pub mod helper_catalog;
pub mod helper_setup;
pub mod host_builds;
pub mod host_overview;
pub mod host_run;
pub mod host_update;
pub mod identity_note;
pub mod inbox_clear;
pub mod link_capture;
pub mod look_at_image;
pub mod model_control;
pub mod my_tool;
pub mod note_index;
pub mod notify;
pub mod owner_attestation;
pub mod pr_merge;
pub mod prose_lint;
pub mod provenance;
pub mod reminders;
pub mod routines;
pub mod scorecard;
pub mod self_update;
pub mod session_policy;
pub mod session_search;
pub mod settings_show;
pub mod shortcuts;
pub mod skill_audit;
mod skill_bundle;
pub mod skill_edit;
pub mod skill_manage_tool;
pub mod skill_model;
pub mod skills;
pub mod slash_commands;
pub mod spawned_marker;
pub mod spill;
pub mod system_info;
pub mod task_classifier;
pub mod task_lifecycle_settings;
pub mod task_placement;
pub mod tasks;
pub mod topic_manage;
pub mod topic_read;
pub mod usage_forecast;
pub mod vault;
pub mod vault_health;
pub mod vault_reorg;
pub mod vault_repair;
pub mod wake;
pub mod write_policy;

// These modules now live in `hq-tool-api` (they depend only on `hq-core`). Re-exported under the
// same names so `hq_tools::registry::...` and `crate::registry::...` keep resolving.
pub use hq_tool_api::{registry, util};

pub use external_runner::run_external_cli_harness_strict;
pub use registry::{HqTool, ToolRegistry, ToolSummary};
