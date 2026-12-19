//! What a chat turn's identity decides about its tools.

use std::sync::Arc;

use hq_core::identity::{RequestIdentity, RequestSource};
use hq_db::Database;

/// The chat a harness tool call comes from. A session it starts drives unless the chat is one an
/// outside `hq_ask` started; a lookup that fails counts as an ask thread, the safe side for Drive.
pub(crate) fn watching_chat(
    identity: &RequestIdentity,
    db: &Arc<Database>,
) -> Option<hq_tools::harness_session::WatchingChat> {
    let thread = identity.web_thread()?.to_string();
    let from_ask = db
        .with_conn(|c| hq_db::ask_requests::thread_is_ask_owned(c, &thread))
        .unwrap_or(true);
    // Sub-agent follow-ups start no driving watch either, but only the session driver is budgeted.
    Some(hq_tools::harness_session::WatchingChat {
        thread,
        driver_turn: identity.is_session_driver_turn(),
        from_ask,
    })
}

/// The chat delegated runs belong to, from the session's identity.
pub fn run_origin(identity: &RequestIdentity) -> Option<hq_db::subagent_runs::Origin> {
    let (platform, chat_id, thread_id) = match &identity.source {
        RequestSource::Web { thread_id, .. } => ("web", thread_id.clone(), Some(thread_id.clone())),
        RequestSource::Telegram { chat_id } => ("telegram", chat_id.to_string(), None),
        RequestSource::Discord { channel_id } => ("discord", channel_id.to_string(), None),
        RequestSource::ProxyApi { .. } | RequestSource::LocalCli => return None,
    };
    Some(hq_db::subagent_runs::Origin {
        platform: platform.to_string(),
        chat_id,
        thread_id,
        identity: Some(identity.user_id.clone()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask_thread(db: &Arc<Database>) -> String {
        db.with_conn(|c| {
            Ok(hq_db::ask_requests::open(
                c,
                &hq_db::ask_requests::NewAsk {
                    thread: hq_db::ask_requests::ThreadTarget::New { title: "q" },
                    external_id: None,
                    scope: "full",
                    mode: "full",
                    caller: "claude-code",
                    fingerprint: "f",
                },
            )?
            .row
            .thread_id)
        })
        .unwrap()
    }

    #[test]
    fn a_typed_or_driver_turn_drives_and_an_ask_thread_does_not() {
        let db = Arc::new(Database::open_memory().unwrap());
        let typed = watching_chat(
            &RequestIdentity::from_web_thread("th-typed", false, false),
            &db,
        )
        .unwrap();
        assert!((typed.driver_turn, typed.from_ask) == (false, false));
        assert!(typed.new_watch().drive);
        let driver = watching_chat(
            &RequestIdentity::from_web_thread("th-typed", true, true),
            &db,
        )
        .unwrap();
        assert!(driver.driver_turn);
        assert!(driver.new_watch().drive);
        let thread = ask_thread(&db);
        let asked = watching_chat(
            &RequestIdentity::from_web_thread(&thread, false, false),
            &db,
        )
        .unwrap();
        assert!(asked.from_ask);
        assert!(!asked.new_watch().drive);
        assert!(
            watching_chat(&RequestIdentity::local(), &db).is_none(),
            "no chat, no watch"
        );
    }

    #[test]
    fn a_web_chat_owns_its_runs_and_a_local_session_owns_none() {
        let web = run_origin(&RequestIdentity::from_web_thread("th-1", false, false)).unwrap();
        assert_eq!(
            (web.platform.as_str(), web.chat_id.as_str()),
            ("web", "th-1")
        );
        assert!(run_origin(&RequestIdentity::local()).is_none());
    }
}
