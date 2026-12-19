//! The allowance policy of the chat's charter, as the router reads it (`docs/security/CHARTERS.md`,
//! "Allowance"). A start made for a chat with a charter in force is routed with that charter's
//! reserve and pace; any other start is routed exactly as before. Reading only: this module never
//! changes a charter, and a store that cannot be read means no pacing.

use super::*;
use crate::lane_gate::Pacing;
use hq_db::charters;

/// The charter's pacing as the router carries it: whole percent, so `Work` stays comparable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Paced {
    pub reserve_percent: u8,
    pub to_block: bool,
}

impl Paced {
    pub fn pacing(self) -> Pacing {
        Pacing {
            reserve_percent: f64::from(self.reserve_percent),
            to_block: self.to_block,
        }
    }
}

/// The chat a start belongs to: the scope the approval layer set on the call, else the chat of the
/// job card the start runs under.
fn scope_for(db: &Database, args: &Value) -> Option<String> {
    job_card::scope_of(args).or_else(|| job_card::current_card(db).map(|c| c.scope))
}

/// The pacing of the charter in force for this start's chat, and that charter's id.
pub(super) fn for_call(db: &Database, args: &Value) -> Option<(Paced, String)> {
    let scope = scope_for(db, args)?;
    let now = chrono::Utc::now().timestamp();
    let row = charters::active_for_scope(db, &scope, now).ok().flatten()?;
    Some((
        Paced {
            reserve_percent: row.reserve_percent.round().clamp(0.0, 50.0) as u8,
            to_block: row.pace_to == "block",
        },
        row.id,
    ))
}
