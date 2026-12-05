//! The topic card for one turn (`docs/plans/topic-context-switching.md`, section 3): the router's
//! answer for the owner's message, as the few lines [`hq_db::topics::card`] renders. Built by the
//! surface that saved the message, handed to the turn in `NativeHqHooks::topic_card`, and put in the
//! turn note in place of the topic index.
//!
//! Only with `topics.route: card`. Never for a helper's brief, an MCP question, a message off the
//! record or any chat but the main one (the router refuses those, and so no card is made). Any
//! failure or a slow embedding means no card, and the plain index is shown as before.

use hq_core::config::TopicRoute;
use hq_db::Database;
use hq_db::topics::card;

/// The card for the owner message `message_id` in `thread_id`, or `None`.
pub async fn for_turn(
    db: &Database,
    mode: TopicRoute,
    thread_id: &str,
    message_id: &str,
) -> Option<String> {
    if mode != TopicRoute::Card || !super::topic_index::enabled(db) {
        return None;
    }
    let (database, thread, message) = (db.clone(), thread_id.to_string(), message_id.to_string());
    let (text, explicit) = tokio::task::spawn_blocking(move || {
        database.with_conn(|conn| {
            let Some(stored) = hq_db::chat::get_stored(conn, &thread, &message)? else {
                return Ok(None);
            };
            let explicit = hq_db::topics::store::topic_of_message(conn, &message)?.map(|t| t.id);
            Ok(Some((stored.message.content, explicit)))
        })
    })
    .await
    .ok()?
    .ok()??;
    let route = super::topic_route::route_message_on(
        db,
        mode,
        thread_id,
        message_id,
        &text,
        explicit.as_deref(),
    )
    .await?;
    let (database, thread) = (db.clone(), thread_id.to_string());
    tokio::task::spawn_blocking(move || {
        database.with_conn(|conn| card::render(conn, &thread, &route, chrono::Utc::now()))
    })
    .await
    .ok()?
    .inspect_err(|e| tracing::debug!("topic card: not built: {e:#}"))
    .ok()?
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_db::topics::actions::{self, Ctx};
    use hq_db::topics::store::{self, NameSource};
    use hq_db::topics::wire::Target;

    fn chat(card_text: &str) -> (Database, String, String) {
        let db = Database::open_memory().unwrap();
        let main = db.with_conn(hq_db::chat::main_thread).unwrap().thread_id;
        let new = db
            .with_conn(|c| {
                let m = hq_db::chat::add_message(
                    c,
                    &main,
                    "user",
                    "The shop website launch needs a hosting decision",
                )?;
                let t = store::create(c, &main, "Shop website", NameSource::Owner, None)?;
                actions::fold(
                    c,
                    &[m.message_id],
                    &Target::Topic { id: t.id },
                    Ctx::owner(None),
                )
                .map_err(|e| anyhow::anyhow!("{e:?}"))?;
                let f =
                    hq_db::chat::add_message(c, &main, "user", "School fees are due for the term")?;
                let t = store::create(c, &main, "School fees", NameSource::Owner, None)?;
                actions::fold(
                    c,
                    &[f.message_id],
                    &Target::Topic { id: t.id },
                    Ctx::owner(None),
                )
                .map_err(|e| anyhow::anyhow!("{e:?}"))?;
                Ok(hq_db::chat::add_message(c, &main, "user", card_text)?.message_id)
            })
            .unwrap();
        (db, main, new)
    }

    fn topics_on(db: &Database) {
        hq_db::owner_prefs::set(db, hq_db::owner_prefs::TOPICS_ENABLED, "true").unwrap();
    }

    #[tokio::test]
    async fn a_message_about_a_topic_gets_a_card_naming_it() {
        let (db, main, new) = chat("shop website launch hosting decision");
        topics_on(&db);
        let card = for_turn(&db, TopicRoute::Card, &main, &new)
            .await
            .expect("a card");
        assert!(card::is_card(&card));
        assert!(card.contains("#shop-website"), "{card}");
    }

    #[tokio::test]
    async fn off_and_shadow_and_small_talk_make_no_card() {
        let (db, main, new) = chat("shop website launch hosting decision");
        topics_on(&db);
        for mode in [TopicRoute::Off, TopicRoute::Shadow] {
            assert_eq!(for_turn(&db, mode, &main, &new).await, None);
        }
        let (db, main, new) = chat("thanks");
        topics_on(&db);
        assert_eq!(for_turn(&db, TopicRoute::Card, &main, &new).await, None);
    }

    #[tokio::test]
    async fn topics_off_makes_no_card() {
        let (db, main, new) = chat("shop website launch hosting decision");
        assert_eq!(for_turn(&db, TopicRoute::Card, &main, &new).await, None);
    }
}
