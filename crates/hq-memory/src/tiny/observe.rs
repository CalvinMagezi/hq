//! The call sites' one entry point. A site that has just got its reference answer calls
//! [`label`] or [`text`]; the head answers beside it, the pair is stored, and the caller never
//! hears about it. Nothing here returns an error, blocks the caller or changes what the caller
//! does next.

use super::head::{self, MAX_EXAMPLES};
use super::site::Site;
use hq_core::redact::redact_secrets;
use hq_db::Database;
use hq_db::tiny_shadow::{self, Kind, NewRun};
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Instant;

/// Characters of an input the embedding sees. Pooling is a mean, so a long tail adds little.
const INPUT_CHARS: usize = 4000;
const HASH_HEX_CHARS: usize = 16;
const PRUNE_EVERY_SECS: i64 = 6 * 3600;

static LAST_PRUNE: AtomicI64 = AtomicI64::new(0);

fn config() -> Option<hq_core::config::TinyModelsConfig> {
    hq_core::config::HqConfig::load_cached()
        .ok()
        .map(|c| c.tiny_models)
        .filter(|c| c.shadow)
}

fn input_hash(redacted: &str) -> String {
    format!("{:x}", Sha256::digest(redacted.as_bytes()))
        .chars()
        .take(HASH_HEX_CHARS)
        .collect()
}

fn prepared(text: &str) -> String {
    redact_secrets(text).chars().take(INPUT_CHARS).collect()
}

/// A label site: `reference` is what the call that was shadowed answered. Returns at once; the
/// head runs in the background and only when the local embedding model is already on disk.
pub fn label(db: &Database, site: &'static Site, text: &str, reference: &str) {
    let Some(cfg) = config() else { return };
    if site.kind != Kind::Label || reference.is_empty() || !crate::local_embed::is_ready() {
        return;
    }
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let (db, text, reference) = (db.clone(), prepared(text), reference.to_string());
    handle.spawn(async move {
        run_label(&db, site, &text, &reference, cfg.retention_days).await;
    });
}

/// [`label`] for a caller that works through many inputs at once: one at a time, so a small
/// machine never embeds them all together.
pub(crate) async fn label_in_turn(db: &Database, site: &'static Site, text: &str, reference: &str) {
    let Some(cfg) = config() else { return };
    if crate::local_embed::is_ready() {
        run_label(db, site, &prepared(text), reference, cfg.retention_days).await;
    }
}

async fn run_label(db: &Database, site: &Site, text: &str, reference: &str, retention_days: u32) {
    let hash = input_hash(text);
    if db
        .with_conn(|c| tiny_shadow::seen(c, site.name, &hash))
        .unwrap_or(true)
    {
        return;
    }
    let started = Instant::now();
    let Ok(embedding) = crate::local_embed::generate_embedding_local(text).await else {
        return;
    };
    if let Err(e) = record_label(db, site, &hash, &embedding, reference, started) {
        tracing::debug!(site = site.name, error = %e, "tiny shadow run not stored");
    }
    prune_now_and_then(db, retention_days);
}

/// Scores the head on one input, then stores the run and its embedding as an example. The head
/// sees only earlier inputs.
pub(crate) fn record_label(
    db: &Database,
    site: &Site,
    hash: &str,
    embedding: &[f32],
    reference: &str,
    started: Instant,
) -> anyhow::Result<bool> {
    db.with_conn(|c| {
        let examples = tiny_shadow::examples(c, site.name, MAX_EXAMPLES)?;
        let guess = head::predict(embedding, &examples);
        tiny_shadow::insert(
            c,
            &NewRun {
                site: site.name,
                input_hash: hash,
                kind: Kind::Label,
                reference: Some(reference),
                head: guess.as_ref().map(|g| g.label.as_str()),
                head_confidence: guess.as_ref().map(|g| g.confidence),
                agreed: guess.as_ref().map(|g| g.label == reference),
                overlap: None,
                embedding: Some(embedding),
                head_micros: started.elapsed().as_micros() as i64,
            },
        )
    })
}

/// A text site: `head_text` is what a rule would have written, `reference_text` what the
/// shadowed call wrote. Only the overlap is kept, not either text.
pub fn text(
    db: &Database,
    site: &'static Site,
    input: &str,
    head_text: &str,
    reference_text: &str,
) {
    let Some(cfg) = config() else { return };
    if site.kind != Kind::Text || head_text.trim().is_empty() || reference_text.trim().is_empty() {
        return;
    }
    let started = Instant::now();
    let overlap = head::word_overlap(head_text, reference_text);
    let hash = input_hash(&prepared(input));
    let db = db.clone();
    let store = move || {
        let _ = db.with_conn(|c| {
            tiny_shadow::insert(c, &run_text(site, &hash, overlap, started))?;
            Ok(())
        });
        prune_now_and_then(&db, cfg.retention_days);
    };
    match tokio::runtime::Handle::try_current() {
        Ok(h) => {
            h.spawn_blocking(store);
        }
        Err(_) => store(),
    }
}

fn run_text<'a>(site: &'a Site, hash: &'a str, overlap: f64, started: Instant) -> NewRun<'a> {
    NewRun {
        site: site.name,
        input_hash: hash,
        kind: Kind::Text,
        reference: None,
        head: None,
        head_confidence: None,
        agreed: Some(overlap >= site.min_overlap),
        overlap: Some(overlap),
        embedding: None,
        head_micros: started.elapsed().as_micros() as i64,
    }
}

fn prune_now_and_then(db: &Database, retention_days: u32) {
    let now = chrono::Utc::now().timestamp();
    let last = LAST_PRUNE.load(Ordering::Relaxed);
    if now - last < PRUNE_EVERY_SECS
        || LAST_PRUNE
            .compare_exchange(last, now, Ordering::Relaxed, Ordering::Relaxed)
            .is_err()
    {
        return;
    }
    let _ = db.with_conn(|c| tiny_shadow::prune(c, retention_days));
}

#[cfg(test)]
mod tests {
    use super::super::site::{CHAT_TITLE, MEMORY_TURN};
    use super::*;

    fn vec_for(i: usize, keep: bool) -> Vec<f32> {
        let wobble = (i % 7) as f32 * 0.01;
        if keep {
            vec![1.0, wobble]
        } else {
            vec![wobble, 1.0]
        }
    }

    #[test]
    fn the_head_is_scored_on_inputs_it_has_not_seen_and_then_learns_them() {
        let db = Database::open_memory().unwrap();
        for i in 0..60 {
            let keep = i % 3 != 0;
            let label = if keep { "keep" } else { "skip" };
            let hash = format!("h{i}");
            assert!(
                record_label(
                    &db,
                    &MEMORY_TURN,
                    &hash,
                    &vec_for(i, keep),
                    label,
                    Instant::now()
                )
                .unwrap()
            );
        }
        let st = db
            .with_conn(|c| tiny_shadow::stats(c, "memory_turn", 7, Some("skip")))
            .unwrap();
        assert_eq!(st.runs, 60);
        assert_eq!(st.abstained, 20, "silent until 20 examples exist");
        assert_eq!(st.answered(), 40);
        assert_eq!(st.agreed, 40, "separable inputs are all called right");
        assert!(st.guarded > 0 && st.guarded == st.guarded_agreed);
        // A repeat of an input already stored adds nothing.
        assert!(
            !record_label(
                &db,
                &MEMORY_TURN,
                "h0",
                &vec_for(0, false),
                "skip",
                Instant::now()
            )
            .unwrap()
        );
    }

    #[test]
    fn a_text_run_keeps_the_overlap_and_neither_text() {
        let db = Database::open_memory().unwrap();
        let overlap = head::word_overlap("stock count week 46", "Stock count for week 46");
        db.with_conn(|c| {
            tiny_shadow::insert(c, &run_text(&CHAT_TITLE, "t1", overlap, Instant::now()))?;
            tiny_shadow::insert(c, &run_text(&CHAT_TITLE, "t2", 0.1, Instant::now()))?;
            let st = tiny_shadow::stats(c, "chat_title", 7, None)?;
            assert_eq!(st.runs, 2);
            assert_eq!(st.agreed, 1, "0.4 is the bar for a title");
            assert!(st.mean_overlap.unwrap() > 0.4);
            assert_eq!(st.abstained, 0);
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn the_hash_ignores_nothing_and_keeps_no_text() {
        assert_eq!(input_hash("a").len(), HASH_HEX_CHARS);
        assert_ne!(input_hash("a"), input_hash("b"));
        assert!(
            !prepared("token sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789")
                .contains("abcdefghijklmnop")
        );
    }
}
