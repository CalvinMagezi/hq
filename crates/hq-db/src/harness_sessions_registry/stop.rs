//! Why a session was stopped: the detail of its `stopped` event.

use anyhow::Result;
use rusqlite::Connection;

/// Why a session was stopped: the detail of its `stopped` event. Only the two closes HQ makes of a
/// helper that finished its work can lead to a "what next" turn (`closed_by_hq`); the owner's
/// stop, a failure and a handover never do.
pub const STOP_OWNER: &str = "owner_stop";
pub const STOP_DRIVER_CLOSE: &str = "driver_close_clean";
pub const STOP_SETTLE_AUTO_CLOSE: &str = "settle_auto_close";
pub const STOP_FAILURE: &str = "failure";
pub const STOP_HANDOVER: &str = "handover";

/// Whether a stop reason is one of HQ's own closes of a finished helper.
pub fn is_hq_close(reason: Option<&str>) -> bool {
    matches!(
        reason,
        Some(STOP_DRIVER_CLOSE) | Some(STOP_SETTLE_AUTO_CLOSE)
    )
}

/// The reason in the newest `stopped` event of a session, if it has one.
pub fn stop_reason(conn: &Connection, id: &str) -> Result<Option<String>> {
    super::last_event_detail(conn, id, "stopped")
}
