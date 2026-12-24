use anyhow::Result;
use hq_db::Database;
use hq_llm::LlmProvider;
use std::path::Path;
use std::sync::Arc;

use super::super::helpers::*;

const HEARTBEAT_PENDING_HEADING: &str = "## Pending";

/// When this daemon started. The heartbeat reports how long it has been up from here. The first
/// version took the time since 1970 (about 499,000 hours), which an agent reading the file would
/// quote as fact.
static DAEMON_STARTED: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

/// Record that the daemon is starting now. The first call wins.
pub fn mark_daemon_started() {
    let _ = DAEMON_STARTED.set(std::time::Instant::now());
}

/// "3h 12m" for a duration of `secs` seconds.
fn uptime_text(secs: u64) -> String {
    format!("{}h {}m", secs / 3600, (secs % 3600) / 60)
}

/// The pulse section: what the owner-away heartbeat is doing, from the database (see
/// `hq_db::pulse`). Regenerated every time, so it never goes stale. A database that cannot answer
/// leaves a one-line note rather than failing the heartbeat.
fn pulse_section(db: &Database) -> String {
    let now = chrono::Utc::now().timestamp();
    let body = db
        .with_conn(|c| {
            let thread = hq_db::chat::main_thread(c)?.thread_id;
            hq_db::pulse::summary(c, &thread, now)
        })
        .unwrap_or_else(|_| "- State: unavailable\n".to_string());
    format!("## Pulse\n\n{body}\n")
}

/// Everything from `## Pending` onward, preserved verbatim across
/// regenerations. Without this, an agent has nowhere durable to record "awaiting a reply"
/// or similar: this file is otherwise blind-overwritten every 5 minutes.
fn preserved_pending(existing: &str) -> String {
    let Some(idx) = existing.find(HEARTBEAT_PENDING_HEADING) else {
        return format!("{HEARTBEAT_PENDING_HEADING}\n\n(nothing pending)\n");
    };
    existing[idx..].trim_end().to_string() + "\n"
}

/// Update HEARTBEAT.md with daemon status.
pub async fn run_heartbeat(vault_path: &Path, db: &Database) -> Result<()> {
    let sys_dir = vault_path.join("_system");
    ensure_dir(&sys_dir);
    let heartbeat_path = sys_dir.join("HEARTBEAT.md");
    // The Pending list is an agent's to keep, so a line it adds while this runs must not be lost,
    // and a note that is there but cannot be read is left alone rather than replaced without it.
    let _held = hq_vault::note_lock::lock_note("_system/HEARTBEAT.md");
    let existing = match std::fs::read_to_string(&heartbeat_path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.into()),
    };
    let pending = preserved_pending(&existing);
    let pulse = pulse_section(db);
    let now = chrono::Utc::now().to_rfc3339();
    // A run outside the daemon (a test, a one-off call) has no start to count from.
    let uptime = DAEMON_STARTED.get().map_or_else(
        || "unknown".to_string(),
        |at| uptime_text(at.elapsed().as_secs()),
    );
    let content = format!(
        "---\nstatus: alive\nlast_heartbeat: {now}\nruntime: rust\n---\n\n\
         # Heartbeat\n\nDaemon is alive.\n\n\
         - **Last heartbeat**: {now}\n\
         - **Daemon uptime**: {uptime}\n\
         - **Components**: daemon, agent-worker\n\n\
         {pulse}{pending}"
    );
    hq_core::fs_atomic::write_atomic(&heartbeat_path, content.as_bytes())?;
    Ok(())
}

/// Run the gated memory consolidation cycle.
/// Delegates to the real implementation in hq-daemon which uses hq-memory internally.
pub async fn run_memory_consolidation(vault_path: &Path, db: &Database) -> Result<()> {
    let vault_path_buf = vault_path.to_path_buf();
    let router = Arc::new(hq_llm::router::LlmRouter::from_env_for(Some(
        hq_core::config::BackgroundWork::Background,
    ))) as Arc<dyn LlmProvider>;
    match hq_daemon::run_memory_cycle(db, &vault_path_buf, Some(router)).await {
        Ok(()) => {
            tracing::debug!("memory-consolidation: cycle complete");
        }
        Err(e) => {
            // An unconfigured or unreachable LLM provider is routine here, so it only logs.
            tracing::debug!(error = %e, "memory-consolidation: cycle skipped or failed");
        }
    }

    Ok(())
}

#[cfg(test)]
mod heartbeat_tests {
    use super::*;

    #[test]
    fn preserves_pending_section_across_regeneration() {
        let existing = "# Heartbeat\n\nDaemon is alive.\n\n## Pending\n- waiting on Alex's reply about FR-011\n";
        let pending = preserved_pending(existing);
        assert!(pending.starts_with(HEARTBEAT_PENDING_HEADING));
        assert!(pending.contains("FR-011"));
    }

    #[test]
    fn uptime_counts_hours_and_minutes_from_zero() {
        assert_eq!(uptime_text(0), "0h 0m");
        assert_eq!(uptime_text(3 * 3600 + 12 * 60 + 59), "3h 12m");
    }

    #[test]
    fn missing_pending_section_gets_placeholder() {
        let pending = preserved_pending("# Heartbeat\n\nDaemon is alive.\n");
        assert!(pending.contains(HEARTBEAT_PENDING_HEADING));
        assert!(pending.contains("nothing pending"));
    }
}

#[cfg(test)]
mod pulse_section_tests {
    use super::*;

    #[tokio::test]
    async fn the_heartbeat_file_carries_the_pulse_and_keeps_pending() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open_memory().unwrap();
        let sys = dir.path().join("_system");
        std::fs::create_dir_all(&sys).unwrap();
        std::fs::write(
            sys.join("HEARTBEAT.md"),
            "# Heartbeat\n\n## Pending\n- waiting on Alex\n",
        )
        .unwrap();
        run_heartbeat(dir.path(), &db).await.unwrap();
        let text = std::fs::read_to_string(sys.join("HEARTBEAT.md")).unwrap();
        assert!(text.contains("## Pulse"), "{text}");
        assert!(text.contains("- State:"), "{text}");
        assert!(text.contains("waiting on Alex"), "{text}");
        let uptime = text.lines().find(|l| l.contains("Daemon uptime")).unwrap();
        assert!(
            !uptime.contains("4994") && !uptime.contains("4722"),
            "{uptime}"
        );
        // A second run does not stack a second pulse section.
        run_heartbeat(dir.path(), &db).await.unwrap();
        let again = std::fs::read_to_string(sys.join("HEARTBEAT.md")).unwrap();
        assert_eq!(again.matches("## Pulse").count(), 1, "{again}");
    }
}
