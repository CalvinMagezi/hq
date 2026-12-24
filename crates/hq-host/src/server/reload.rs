//! `host.reload`: become the build now on disk without stopping the terminals.

use super::body;
use crate::host::Host;
use crate::proto::ErrorBody;
use serde_json::{Value, json};
use std::path::Path;

/// What a reload would do, or why this host cannot.
pub(super) fn plan(exe: Option<&Path>, host: &Host) -> Result<Value, ErrorBody> {
    let Some(exe) = exe else {
        return Err(body(
            "reload_unsupported",
            "this host cannot replace itself; restart it instead",
        ));
    };
    if !crate::handoff::supports(exe) {
        return Err(body(
            "reload_unsupported",
            format!(
                "{} cannot take over running terminals; restart the host instead",
                exe.display()
            ),
        ));
    }
    let (kept, restarted) = host.handover_plan();
    Ok(json!({ "reloading": true, "kept": kept, "restarted": restarted }))
}
