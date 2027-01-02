//! Which tools only search, list or read, for the count of reads made one model call at a time
//! (`hq_db::read_runs`). A tool that picks between reading and changing by an argument is left
//! out, so the count is on the low side.

use anyhow::Result;
use chrono::{DateTime, Utc};
use hq_db::read_runs::ReadRuns;
use rusqlite::Connection;

/// The reads a script could make on its own. Names, not the `is_read_only` flag: the timings
/// saved on old replies hold only names, and some read-only tools (waiting on a helper, loading a
/// skill's instructions) are not reads a script would take over.
const READ_TOOLS: &[&str] = &[
    "context_expand",
    "context_find",
    "context_orient",
    "context_read",
    "context_related",
    "context_search",
    "document_outline",
    "find",
    "find_files",
    "folder_list",
    "git_diff",
    "git_log",
    "git_status",
    "github_read",
    "grep",
    "harness_session_list",
    "harness_session_logs",
    "harness_session_pending",
    "harness_session_status",
    "history_restore",
    "host_list",
    "host_overview",
    "host_read",
    "initiative_list",
    "initiative_progress",
    "list_dir",
    "list_skills",
    "note_history",
    "note_provenance",
    "read_file",
    "read_symbol",
    "remind_list",
    "session_search",
    "space_list",
    "task_activity",
    "task_comment_list",
    "task_get",
    "task_history",
    "task_inbox",
    "task_link_list",
    "task_list",
    "task_overview",
    "task_related",
    "task_stale",
    "task_unblocks",
    "tool_output_read",
    "topic_read",
    "trace",
    "vault_context",
    "vault_find_similar",
    "vault_links",
    "vault_list",
    "vault_outline",
    "vault_read",
    "vault_read_section",
    "vault_search",
    "vault_tags",
    "watch_list",
    "web_fetch",
    "web_search",
    "work_board",
];

/// Whether `name` only searches, lists or reads.
pub fn is_read_tool(name: &str) -> bool {
    READ_TOOLS.binary_search(&name).is_ok()
}

/// The read runs of replies saved since `since` (Unix seconds).
pub fn since(conn: &Connection, since: i64) -> Result<ReadRuns> {
    let since = DateTime::<Utc>::from_timestamp(since, 0)
        .unwrap_or_default()
        .to_rfc3339();
    hq_db::read_runs::read_runs(conn, &since, is_read_tool)
}

#[cfg(test)]
mod tests {
    use super::READ_TOOLS;

    #[test]
    fn the_list_is_sorted_so_the_lookup_finds_every_name() {
        assert!(
            READ_TOOLS.is_sorted_by(|a, b| a < b),
            "keep READ_TOOLS sorted, without repeats"
        );
    }
}
