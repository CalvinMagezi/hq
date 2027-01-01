//! MCP tools over the harness session manager.
//!
//! One file per concern: `spawn` starts a session (and holds the folder checks it runs),
//! `handoff` starts one with a task, `inspect` reads sessions, `control` drives them. This file
//! holds what they share and builds the tool list.

use hq_db::Database;
use std::sync::Arc;

use crate::harness_session::WatchingChat;
use hq_tool_api::registry::HqTool;

mod control;
mod failover;
#[cfg(test)]
mod fresh_start_tests;
mod handoff;
mod inspect;
mod spawn;

pub use control::{
    HarnessSessionAnswerTool, HarnessSessionAttachTool, HarnessSessionGoalTool,
    HarnessSessionKeepTool, HarnessSessionLinkTool, HarnessSessionResumeTool,
    HarnessSessionSendTool, HarnessSessionStopTool, HarnessSessionWatchTool,
};
pub use failover::HarnessSessionFailoverTool;
pub use handoff::HarnessSessionHandoffTool;
#[cfg(test)]
pub(in crate::harness_session) use handoff::handoff_drives_new;
pub use inspect::{
    HarnessSessionListTool, HarnessSessionLogsTool, HarnessSessionPendingTool,
    HarnessSessionStatusTool, HarnessSessionWaitTool,
};
pub use spawn::HarnessSessionSpawnTool;
pub(super) use spawn::run_waiting_start;
pub use spawn::start_unwatched;

/// Most sessions one wait may cover.
const MAX_FAN_IN: usize = 10;
use hq_db::harness_sessions_registry as registry;

/// `chat` is the web chat of the calling session, if any.
pub fn create_harness_session_tools(
    db: Arc<Database>,
    chat: Option<WatchingChat>,
) -> Vec<Box<dyn HqTool>> {
    vec![
        Box::new(HarnessSessionHandoffTool {
            db: db.clone(),
            chat: chat.clone(),
        }),
        Box::new(
            crate::harness_session::handover::tool::HarnessSessionHandoverTool { db: db.clone() },
        ),
        Box::new(HarnessSessionSpawnTool {
            db: db.clone(),
            chat: chat.clone(),
        }),
        Box::new(HarnessSessionFailoverTool {
            db: db.clone(),
            chat: chat.clone(),
        }),
        Box::new(HarnessSessionListTool { db: db.clone() }),
        Box::new(HarnessSessionStatusTool {
            db: db.clone(),
            chat: chat.clone(),
        }),
        Box::new(crate::harness_session::fleet::HarnessFleetStatusTool { db: db.clone() }),
        Box::new(HarnessSessionLogsTool { db: db.clone() }),
        Box::new(HarnessSessionSendTool {
            db: db.clone(),
            chat: chat.clone(),
        }),
        Box::new(HarnessSessionWaitTool {
            db: db.clone(),
            chat: chat.clone(),
        }),
        Box::new(HarnessSessionPendingTool { db: db.clone() }),
        Box::new(crate::harness_session::events::HarnessSessionEventsTool {
            db: db.clone(),
            feed: crate::harness_session::events::Feed::new(db.clone()),
        }),
        Box::new(crate::harness_session::decisions::TaskDecisionsTool { db: db.clone() }),
        Box::new(crate::harness_session::stats::HarnessSessionStatsTool { db: db.clone() }),
        Box::new(crate::harness_session::scorecard::HelperScorecardTool { db: db.clone() }),
        Box::new(crate::harness_session::subscribe::HarnessSessionSubscribeTool { db: db.clone() }),
        Box::new(
            crate::harness_session::subscribe::HarnessSessionUnsubscribeTool { db: db.clone() },
        ),
        Box::new(HarnessSessionAnswerTool {
            db: db.clone(),
            chat: chat.clone(),
        }),
        Box::new(HarnessSessionStopTool { db: db.clone() }),
        Box::new(HarnessSessionKeepTool { db: db.clone() }),
        Box::new(crate::harness_session::publish::HarnessSessionPublishTool { db: db.clone() }),
        Box::new(crate::harness_session::pr_checks::HarnessSessionPrChecksTool { db: db.clone() }),
        Box::new(crate::harness_session::sandbox_request::SandboxRequestTool { db: db.clone() }),
        Box::new(crate::harness_session::sandbox_denials::SandboxDenialsTool { db: db.clone() }),
        Box::new(crate::harness_session::report_blocked::ReportBlockedTool { db: db.clone() }),
        Box::new(crate::harness_session::command_request::CommandRequestTool { db: db.clone() }),
        Box::new(crate::harness_session::report_done::ReportDoneTool {
            db: db.clone(),
            vault: None,
        }),
        Box::new(crate::harness_session::report_review::ReportReviewTool { db: db.clone() }),
        Box::new(crate::trail_marks::TrailMarksTool { db: db.clone() }),
        Box::new(crate::harness_session::merge::HarnessSessionRequestMergeTool { db: db.clone() }),
        Box::new(HarnessSessionLinkTool {
            db: db.clone(),
            chat: chat.clone(),
        }),
        Box::new(HarnessSessionWatchTool {
            db: db.clone(),
            chat: chat.clone(),
        }),
        Box::new(HarnessSessionGoalTool {
            db: db.clone(),
            chat: chat.clone(),
        }),
        Box::new(HarnessSessionAttachTool {
            db: db.clone(),
            chat: chat.clone(),
        }),
        Box::new(HarnessSessionResumeTool { db, chat }),
    ]
}
