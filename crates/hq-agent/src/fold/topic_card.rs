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

/// A card and the topic it is about, so the turn can note what it uses while in that topic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopicCard {
    pub text: String,
    pub topic_id: String,
}

/// The card for the owner message `message_id` in `thread_id`, or `None`.
pub async fn for_turn(
    db: &Database,
    mode: TopicRoute,
    fold: &hq_core::config::ContextFoldConfig,
    thread_id: &str,
    message_id: &str,
) -> Option<TopicCard> {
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
    let primary = route.primary.as_ref().map(|p| p.0.clone());
    let second = route
        .secondary
        .as_ref()
        .filter(|(_, score)| *score >= hq_db::topics::route::MAYBE)
        .map(|(id, _)| id.clone());
    let (database, thread, message, fold) = (
        db.clone(),
        thread_id.to_string(),
        message_id.to_string(),
        fold.clone(),
    );
    tokio::task::spawn_blocking(move || {
        let Some(mut text_out) =
            database.with_conn(|conn| card::render(conn, &thread, &route, chrono::Utc::now()))?
        else {
            return Ok(None);
        };
        // Coming back to a topic whose newest messages the model cannot see: where it left off.
        if let Some(topic) = primary.as_deref() {
            if let Some(other) = second.as_deref() {
                let noted = database.with_conn(|conn| {
                    hq_db::topics::edges::co_focus(conn, topic, other, chrono::Utc::now())
                });
                if let Err(e) = noted {
                    tracing::debug!("topic card: could not note a near topic: {e:#}");
                }
            }
            let in_view: std::collections::HashSet<String> =
                super::load_view(&database, &thread, &fold)
                    .map(|v| {
                        v.tail
                            .iter()
                            .map(|m| m.message.message_id.clone())
                            .collect()
                    })
                    .unwrap_or_default();
            let extra = database.with_conn(|conn| {
                super::topic_resume::packet(conn, &thread, topic, &message, &text, &in_view)
            });
            match extra {
                Ok(Some(extra)) => {
                    text_out.push('\n');
                    text_out.push_str(&extra);
                }
                Ok(None) => {}
                Err(e) => tracing::debug!("topic card: no resume packet: {e:#}"),
            }
        }
        Ok::<_, anyhow::Error>(primary.map(|topic_id| TopicCard {
            text: text_out,
            topic_id,
        }))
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

    fn fold() -> hq_core::config::ContextFoldConfig {
        hq_core::config::ContextFoldConfig::default()
    }

    fn topics_on(db: &Database) {
        hq_db::owner_prefs::set(db, hq_db::owner_prefs::TOPICS_ENABLED, "true").unwrap();
    }

    #[tokio::test]
    async fn a_message_about_a_topic_gets_a_card_naming_it() {
        let (db, main, new) = chat("shop website launch hosting decision");
        topics_on(&db);
        let card = for_turn(&db, TopicRoute::Card, &fold(), &main, &new)
            .await
            .expect("a card")
            .text;
        assert!(card::is_card(&card));
        assert!(card.contains("#shop-website"), "{card}");
        assert!(
            !card.contains("left off"),
            "the topic is in view, so no resume packet: {card}"
        );
    }

    #[tokio::test]
    async fn off_and_shadow_and_small_talk_make_no_card() {
        let (db, main, new) = chat("shop website launch hosting decision");
        topics_on(&db);
        for mode in [TopicRoute::Off, TopicRoute::Shadow] {
            assert_eq!(for_turn(&db, mode, &fold(), &main, &new).await, None);
        }
        let (db, main, new) = chat("thanks");
        topics_on(&db);
        assert_eq!(
            for_turn(&db, TopicRoute::Card, &fold(), &main, &new).await,
            None
        );
    }

    #[tokio::test]
    async fn topics_off_makes_no_card() {
        let (db, main, new) = chat("shop website launch hosting decision");
        hq_db::owner_prefs::set(&db, hq_db::owner_prefs::TOPICS_ENABLED, "false").unwrap();
        assert_eq!(
            for_turn(&db, TopicRoute::Card, &fold(), &main, &new).await,
            None
        );
    }
}
