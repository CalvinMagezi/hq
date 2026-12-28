use anyhow::Result;
use hq_core::config::{EmbeddingProvider, HqConfig};
use hq_core::frontmatter_utils::{split_frontmatter, strip_frontmatter};
use hq_db::Database;
use std::path::Path;
use tracing::{debug, info, warn};

/// Untagged notes looked at per run.
const TRIAGE_BATCH: usize = 5;

/// Bring the keyword index in step with the notes on disk.
/// Uses incremental hash-based diffing: skips unchanged files, handles deletions.
///
/// Runs on every scheduled embeddings tick and once when the daemon starts, so edits made
/// while it was down are searchable without waiting out the first tick's delay.
pub async fn run_fts_sync(vault_path: &Path, db: &Database) -> Result<()> {
    let notebooks_dir = vault_path.join("Notebooks");
    if !notebooks_dir.exists() {
        return Ok(());
    }

    match db.with_conn(move |conn| hq_db::search::sync_index(conn, &notebooks_dir)) {
        Ok(report) => {
            if report.indexed > 0 || report.removed > 0 {
                info!(
                    indexed = report.indexed,
                    removed = report.removed,
                    unchanged = report.unchanged,
                    "embeddings: FTS5 sync complete"
                );
            } else {
                debug!(unchanged = report.unchanged, "embeddings: FTS5 up to date");
            }
            if report.failed > 0 || report.unlisted_dirs > 0 {
                warn!(
                    failed = report.failed,
                    unlisted_dirs = report.unlisted_dirs,
                    "embeddings: FTS5 sync left some notes and folders as they were"
                );
            }
        }
        Err(e) => warn!(error = %e, "embeddings: FTS5 sync failed"),
    }
    Ok(())
}

/// Index notes into FTS5 for full-text search, and queue for embedding.
pub async fn run_embeddings(vault_path: &Path, db: &Database, config: &HqConfig) -> Result<()> {
    if !vault_path.join("Notebooks").exists() {
        return Ok(());
    }

    run_fts_sync(vault_path, db).await?;

    // Lite, and a mobile instance with its data saver on and remote embeddings, keep only the
    // keyword index current (`HqConfig::embeds_notes`).
    if !config.embeds_notes() {
        return Ok(());
    }

    // Vector embeddings for up to 5 notes per cycle (rate-limited), from the configured provider.
    let vault = hq_vault::VaultClient::new(vault_path.to_path_buf())?;
    let provider = config.daemon.embedding_provider;
    let key = config.openrouter_api_key.as_deref();
    match hq_daemon::process_embeddings(&vault, db, 5, provider, key).await {
        Ok(n) if n > 0 => info!(embedded = n, "embeddings: vector embeddings generated"),
        Ok(_) => {}
        Err(e) => warn!(error = %e, "embeddings: vector embedding batch failed"),
    }

    // What HQ remembers gets a vector too, so a question can find a memory by what it means.
    // Only with the on-device model and only when it is already there: this never fetches it.
    if config.embeds_locally() {
        match hq_memory::memory_vectors::embed_pending_local(db).await {
            Ok(Some(pass)) if pass.embedded > 0 => info!(
                embedded = pass.embedded,
                done = pass.done,
                of = pass.eligible,
                "embeddings: memory vectors made"
            ),
            Ok(_) => {}
            Err(e) => warn!(error = %e, "embeddings: memory vector pass failed"),
        }
    }

    Ok(())
}

/// Guess tags for recently written untagged notes from their closest tagged neighbours, with the
/// on-device embedder. A guess is kept in `vault.db` and never written into the note: a
/// background write makes a version nobody signed, which lost the note its author and could turn
/// an agent's pin into a trusted one. No model is asked.
pub async fn run_inbox_triage(vault_path: &Path, db: &Database, config: &HqConfig) -> Result<()> {
    let notebooks_dir = vault_path.join("Notebooks");
    if config.daemon.embedding_provider != EmbeddingProvider::Local || !notebooks_dir.exists() {
        return Ok(());
    }
    let mut untagged = Vec::new();
    find_untagged_recent_notes(vault_path, db, &notebooks_dir, &mut untagged);
    let mut guessed = 0;
    for note in &untagged {
        let body = strip_frontmatter(&note.raw);
        let tags = match hq_memory::neighbour_tags(db, body, Some(&note.rel)).await {
            Ok(tags) => tags,
            Err(e) => {
                debug!(error = %e, "inbox-triage: neighbour tags failed");
                break;
            }
        };
        db.with_conn(|c| hq_db::note_index::guesses::put(c, &note.rel, &note.hash, &tags))?;
        guessed += usize::from(!tags.is_empty());
    }
    if guessed > 0 {
        info!(guessed, "inbox-triage: guessed tags");
    }
    Ok(())
}

struct Untagged {
    rel: String,
    raw: String,
    hash: String,
}

/// Up to [`TRIAGE_BATCH`] notes changed in the last hour that have no tags and no guess yet.
fn find_untagged_recent_notes(
    vault_path: &Path,
    db: &Database,
    dir: &Path,
    results: &mut Vec<Untagged>,
) {
    let cutoff = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if results.len() >= TRIAGE_BATCH {
            return;
        }
        let path = entry.path();
        if path.is_dir() {
            find_untagged_recent_notes(vault_path, db, &path, results);
        } else if path.extension().is_some_and(|e| e == "md")
            && let Ok(meta) = entry.metadata()
            && let Ok(modified) = meta.modified()
            && modified > cutoff
            && let Ok(raw) = std::fs::read_to_string(&path)
            && let Ok(rel) = path.strip_prefix(vault_path)
        {
            let untagged = split_frontmatter(raw.trim_start())
                .0
                .is_none_or(|fm| fm.contains("tags: []") || !fm.contains("tags:"));
            let rel = rel.to_string_lossy().into_owned();
            let hash = hq_db::search::content_hash(&raw);
            let seen = db
                .with_conn(|c| hq_db::note_index::guesses::seen(c, &rel, &hash))
                .unwrap_or(false);
            if untagged && !seen {
                results.push(Untagged { rel, raw, hash });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_is_looked_at_once_per_version_and_never_rewritten() {
        let dir = tempfile::tempdir().unwrap();
        let notes = dir.path().join("Notebooks");
        std::fs::create_dir_all(&notes).unwrap();
        std::fs::write(notes.join("plain.md"), "body\n").unwrap();
        std::fs::write(notes.join("tagged.md"), "---\ntags: [x]\n---\nbody\n").unwrap();
        let db = Database::open(&dir.path().join("vault.db")).unwrap();

        let mut found = Vec::new();
        find_untagged_recent_notes(dir.path(), &db, &notes, &mut found);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].rel, "Notebooks/plain.md");

        let note = &found[0];
        db.with_conn(|c| hq_db::note_index::guesses::put(c, &note.rel, &note.hash, &["a".into()]))
            .unwrap();
        let mut again = Vec::new();
        find_untagged_recent_notes(dir.path(), &db, &notes, &mut again);
        assert!(again.is_empty());
        assert_eq!(
            std::fs::read_to_string(notes.join("plain.md")).unwrap(),
            "body\n"
        );

        std::fs::write(notes.join("plain.md"), "new body\n").unwrap();
        find_untagged_recent_notes(dir.path(), &db, &notes, &mut again);
        assert_eq!(again.len(), 1);
    }
}
