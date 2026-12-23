//! Folding that knows the topics (`context_fold.topic_aware`, on by default).
//!
//! A fold turns the oldest part of the chat's tail into one summary block. Two things use what
//! the owner's topics already say about those messages:
//!
//! * **Sections.** A message filed in one of the owner's own topics is labelled with its `#tag` in
//!   the fold's input, and the summary is asked to keep one short section per tag, loose chat last.
//!   Blocks stop mixing subjects, so a later `history_restore #tag` or a topic card can point into
//!   them. Only topics whose name a model may be shown ([`hq_db::topics::trust::model_name`]) are
//!   labelled, HQ-made names included (as one short plain line).
//! * **The cut.** Blocks are contiguous and append-only, so a topic's stretch cannot be skipped. What
//!   can be done is to stop the cut inside the stretch the owner is in right now: the newest
//!   messages of the topic in front stay as they were said, up to half a tail more than the target,
//!   instead of becoming a summary the moment they pass the target. Nothing is ever folded
//!   sooner, so the cache behaves as before.
//!
//! Switched off, a fold is exactly what it was: age and size only.

use std::collections::HashMap;

use anyhow::Result;
use hq_core::config::ContextFoldConfig;
use hq_db::Database;
use hq_db::chat::StoredMessage;

/// Added to the fold rules when any message in the range carries a `#tag`.
pub const SECTION_RULES: &str = "SECTIONS: some messages carry a `#tag` after their date, naming \
the subject (topic) the owner filed them under. Write the summary in short sections, one heading \
per tag (for example `#shop-website`), each holding what these rules ask for about that subject \
alone. Put the messages with no tag last under `Other`. A fact that belongs to two subjects goes \
under the one it was said in. Do not invent tags and do not merge two tags.";

/// How much more than the target a cut may keep when the stretch before it is the topic in front.
const KEEP_FACTOR_NUM: usize = 3;
const KEEP_FACTOR_DEN: usize = 2;

/// `#tag` for each message of `range` that is filed in a topic whose name a model may see.
pub fn tags_for(db: &Database, range: &[StoredMessage]) -> Result<HashMap<String, String>> {
    if range.is_empty() || !crate::fold::topic_index::enabled(db) {
        return Ok(HashMap::new());
    }
    db.with_conn(|conn| {
        let mut allowed: HashMap<String, Option<String>> = HashMap::new();
        let mut out = HashMap::new();
        for m in range {
            let Some(topic_id) = hq_db::topics::filing::topic_id_of(conn, &m.message.message_id)?
            else {
                continue;
            };
            let tag = match allowed.get(&topic_id) {
                Some(t) => t.clone(),
                None => {
                    let tag = match hq_db::topics::store::resolve(conn, &topic_id)? {
                        Some(topic) => hq_db::topics::trust::model_name(conn, &topic)?
                            .map(|_| topic.tag.clone()),
                        None => None,
                    };
                    allowed.insert(topic_id, tag.clone());
                    tag
                }
            };
            if let Some(tag) = tag {
                out.insert(m.message.message_id.clone(), tag);
            }
        }
        Ok(out)
    })
}

/// The rules a fold is written under: the usual ones, plus the sections rule when any message in
/// the range is tagged.
pub fn rules_for(base: &str, tags: &HashMap<String, String>) -> String {
    if tags.is_empty() {
        base.to_string()
    } else {
        format!("{base}\n\n{SECTION_RULES}")
    }
}

/// Where the cut goes once the stretch of the topic in front, if the cut falls inside it, is kept.
/// `in_topic` says whether a message belongs to that topic. Never a later cut than `cut`, never a
/// cut that leaves less than `min_fold` messages to fold, and always on a turn boundary.
pub fn keep_topic_stretch(
    tail: &[StoredMessage],
    cut: usize,
    cfg: &ContextFoldConfig,
    min_fold: usize,
    in_topic: impl Fn(&StoredMessage) -> bool,
) -> usize {
    let mut start = cut;
    while start > 0 && in_topic(&tail[start - 1]) {
        start -= 1;
    }
    if start == cut {
        return cut;
    }
    let max_tokens = cfg.target_tokens() * KEEP_FACTOR_NUM / KEEP_FACTOR_DEN;
    let max_messages = cfg.target_messages() * KEEP_FACTOR_NUM / KEEP_FACTOR_DEN;
    let tokens = |from: usize| -> usize {
        tail[from..]
            .iter()
            .map(|m| hq_core::tokens::count_tokens_char_weighted(&m.message.content))
            .sum()
    };
    // Keep as much of the stretch as the larger limit allows, then move to a turn boundary.
    while start < cut && (tail.len() - start > max_messages || tokens(start) > max_tokens) {
        start += 1;
    }
    while start < cut && !crate::fold::turn_boundary(tail, start) {
        start += 1;
    }
    if start >= min_fold && start < cut {
        start
    } else {
        cut
    }
}

/// [`keep_topic_stretch`] for a chat in the database: the topic in front is the one the owner's
/// newest message is filed in (`topics::work::topic_in_front`). Anything that cannot be read
/// leaves the cut where the age rule put it.
pub fn adjust_cut(
    db: &Database,
    thread_id: &str,
    tail: &[StoredMessage],
    cut: usize,
    cfg: &ContextFoldConfig,
    min_fold: usize,
) -> usize {
    if !cfg.topic_aware || !crate::fold::topic_index::enabled(db) {
        return cut;
    }
    let adjusted = db.with_conn(|conn| {
        // Every message of a topic's own chat is in its topic: there is no other stretch to spare.
        if hq_db::chat::is_topic_thread(conn, thread_id)? {
            return Ok(cut);
        }
        let Some(front) = hq_db::topics::work::topic_in_front(conn, thread_id, chrono::Utc::now())?
        else {
            return Ok(cut);
        };
        Ok(keep_topic_stretch(tail, cut, cfg, min_fold, |m| {
            matches!(
                hq_db::topics::filing::topic_id_of(conn, &m.message.message_id),
                Ok(Some(ref id)) if *id == front.id
            )
        }))
    });
    adjusted.unwrap_or(cut)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stored(role: &str, content: &str) -> StoredMessage {
        StoredMessage {
            message: hq_db::chat::ChatMessage {
                message_id: uuid::Uuid::new_v4().to_string(),
                thread_id: "t".into(),
                role: role.into(),
                content: content.into(),
                created_at: "2026-12-07T10:00:00Z".into(),
            },
            meta: None,
            recorded_via: None,
            marks: Default::default(),
        }
    }

    fn cfg(messages: usize) -> ContextFoldConfig {
        ContextFoldConfig {
            tail_messages: messages,
            tail_tokens: 100_000,
            ..ContextFoldConfig::default()
        }
    }

    /// user/assistant pairs, alternating from a user message.
    fn chat(n: usize) -> Vec<StoredMessage> {
        (0..n)
            .map(|i| stored(if i % 2 == 0 { "user" } else { "assistant" }, "hi"))
            .collect()
    }

    #[test]
    fn a_cut_inside_the_topic_in_front_moves_back_and_stops_at_a_turn() {
        // Target 8 messages: the age rule cut 8 of 20 and kept 12... here the cut is 10 of 20.
        let tail = chat(20);
        let ids: Vec<String> = tail[4..10]
            .iter()
            .map(|m| m.message.message_id.clone())
            .collect();
        let inside = |m: &StoredMessage| ids.contains(&m.message.message_id);
        let cut = keep_topic_stretch(&tail, 10, &cfg(8), 4, inside);
        // The stretch is 4..10; keeping 6 of it leaves 16 > 12 (1.5 x 8), so the start moves up
        // to 8, a turn boundary (assistant 7 then user 8).
        assert_eq!(cut, 8);
        assert_eq!(tail[cut - 1].message.role, "assistant");
        assert_eq!(tail[cut].message.role, "user");
        assert!(tail.len() - cut <= 12);
    }

    #[test]
    fn nothing_moves_when_the_cut_is_not_in_the_topic_or_the_fold_would_be_too_small() {
        let tail = chat(20);
        assert_eq!(keep_topic_stretch(&tail, 10, &cfg(8), 4, |_| false), 10);
        // Everything is the topic's: keeping it all would fold nothing, so the age rule stands.
        assert_eq!(keep_topic_stretch(&tail, 10, &cfg(100), 4, |_| true), 10);
    }

    #[test]
    fn only_tagged_ranges_get_the_sections_rule() {
        let none = HashMap::new();
        assert_eq!(rules_for("base", &none), "base");
        let some = HashMap::from([("m".to_string(), "shop".to_string())]);
        assert!(rules_for("base", &some).contains("SECTIONS"));
    }
}
