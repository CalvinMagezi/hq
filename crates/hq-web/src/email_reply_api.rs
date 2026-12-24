//! The owner's answer to "Reply needed": Approve sends the drafted reply, Decline drops it.
//!
//! Runs before the answer is recorded, like a handoff's tap, so a reply that could not be sent
//! leaves the request open to try again.

use hq_tools::email_reply;
use rusqlite::OptionalExtension;

use crate::WsState;
use crate::error::ApiError;

pub(crate) async fn before_answer(
    state: &WsState,
    val_id: &str,
    action: &str,
) -> Result<(), ApiError> {
    let approve = matches!(action, "approve" | "engage");
    if !approve && action != "reject" {
        return Ok(());
    }
    let id = val_id.to_string();
    let message_id: Option<String> = state
        .db_blocking(move |c| {
            Ok(c.query_row(
                "SELECT dedup_key FROM value_items WHERE id = ?1 AND source_task = ?2 \
                 AND state IN ('pending','routed','delivered')",
                (&id, email_reply::SOURCE),
                |r| r.get(0),
            )
            .optional()?
            .flatten())
        })
        .await
        .map_err(ApiError::from)?;
    let Some(message_id) = message_id else {
        return Ok(());
    };
    if approve {
        return email_reply::send_approved(&state.vault_path, &message_id)
            .await
            .map_err(|e| ApiError::Conflict(format!("The reply was not sent: {e}")));
    }
    email_reply::take(&state.vault_path, &message_id)
        .map(|_| ())
        .map_err(ApiError::internal)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_core::types::{ValueItem, ValueKind};

    /// The request and the kept reply behind it, for a company that has no mail set up.
    fn waiting(state: &WsState) -> String {
        email_reply::keep(
            &state.vault_path,
            email_reply::PendingEmail {
                message_id: "m-1".into(),
                from: "amina@example.com".into(),
                subject: "Invoice 42".into(),
                draft: "It goes out on Friday.".into(),
                created_at: chrono::Utc::now(),
                company_id: "no-such-company".into(),
            },
        )
        .unwrap();
        let item = ValueItem::new(email_reply::SOURCE, ValueKind::ActionNeeded, "Reply", "b")
            .with_dedup_key("m-1");
        hq_db::value_items::emit(&state.db, &item).unwrap();
        item.id
    }

    #[tokio::test]
    async fn a_yes_that_could_not_be_sent_keeps_the_reply_and_a_no_drops_it() {
        let dir = tempfile::tempdir().unwrap();
        let state = WsState::new(dir.path().to_path_buf(), None);
        let id = waiting(&state);
        // "Not now" decides nothing.
        before_answer(&state, &id, "dismiss").await.unwrap();
        let failed = before_answer(&state, &id, "approve").await;
        assert!(matches!(failed, Err(ApiError::Conflict(_))));
        // Still there: the owner says no this time.
        before_answer(&state, &id, "reject").await.unwrap();
        let left = email_reply::take(&state.vault_path, "m-1").unwrap();
        assert!(left.is_none(), "declined, so nothing is left to send");
        // Another kind of request passes through.
        before_answer(&state, "no-such-item", "approve")
            .await
            .unwrap();
    }
}
