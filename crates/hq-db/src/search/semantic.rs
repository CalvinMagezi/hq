//! Embeddings: storage, cosine similarity, semantic and similar-note search.

use anyhow::Result;
use rusqlite::Connection;

use hq_core::types::{MatchType, SearchResult};

use super::{notebook_from_path, title_from_path};

// ─── Cosine Similarity (pure Rust, no external crate) ────────────────────────

/// Compute cosine similarity between two vectors.
/// Returns 0.0 if either vector has zero magnitude.
pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let norm_a: f32 = a.iter().map(|x| x * x).sum::<f32>().sqrt();
    let norm_b: f32 = b.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm_a == 0.0 || norm_b == 0.0 {
        0.0
    } else {
        dot / (norm_a * norm_b)
    }
}

/// Batch cosine similarity: `matrix` is a flattened row-major matrix of embeddings,
/// each row has `dim` elements. Returns one similarity score per row.
pub fn batch_cosine_similarity(query: &[f32], matrix: &[f32], dim: usize) -> Vec<f32> {
    matrix
        .chunks(dim)
        .map(|row| cosine_similarity(query, row))
        .collect()
}

// ─── Embedding Serialization Helpers ─────────────────────────────────────────

/// Serialize `&[f32]` to bytes (little-endian, matching JS Float32Array layout).
pub fn embedding_to_bytes(embedding: &[f32]) -> Vec<u8> {
    embedding.iter().flat_map(|f| f.to_le_bytes()).collect()
}

/// Deserialize bytes back to `Vec<f32>`.
pub fn bytes_to_embedding(bytes: &[u8]) -> Vec<f32> {
    let (chunks, _remainder) = bytes.as_chunks::<4>();
    chunks
        .iter()
        .map(|chunk| f32::from_le_bytes(*chunk))
        .collect()
}

// ─── Embedding Storage ───────────────────────────────────────────────────────

/// Store (or replace) an embedding for a note, without recording which version of the note it
/// was made from. Prefer `store_embedding_of`.
pub fn store_embedding(
    conn: &Connection,
    path: &str,
    embedding: &[f32],
    model: &str,
) -> Result<()> {
    store_embedding_of(conn, path, embedding, model, None)
}

/// Store (or replace) an embedding for a note, recording the hash of the note it was made from
/// (`content_hash` of the raw file). `pending_embeddings` compares it with the note's current
/// hash to find embeddings that an edit has made stale.
pub fn store_embedding_of(
    conn: &Connection,
    path: &str,
    embedding: &[f32],
    model: &str,
    note_hash: Option<&str>,
) -> Result<()> {
    let blob = embedding_to_bytes(embedding);
    let now = chrono::Utc::now().timestamp_millis();
    conn.execute(
        "INSERT OR REPLACE INTO embeddings (note_path, embedding, model, embedded_at, content_hash)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        rusqlite::params![path, blob, model, now, note_hash],
    )?;
    Ok(())
}

/// Why a note needs an embedding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmbedReason {
    /// It has none.
    Missing,
    /// It was edited after its embedding was made.
    Edited,
    /// Its embedding came from a different model than the one in use now.
    OtherModel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingEmbedding {
    pub path: String,
    pub reason: EmbedReason,
}

/// Restricts an `embeddings` query to notes that are still in the keyword index. The subquery does
/// not depend on the outer row, so SQLite builds it once; a per-row lookup would scan the index
/// for every embedding.
const LIVE_NOTE: &str = "note_path IN (SELECT path FROM notes_fts_rows)";

/// SQL condition for an embedding made from an older version of its note. `e` is the embedding,
/// `s` the note's `sync_state` row. With a recorded hash it is a comparison. Without one (made
/// before the column existed) the note counts as edited only if its file changed after the
/// embedding was made, so upgrading does not embed everything again.
const STALE_EMBEDDING: &str = "(
    (e.content_hash IS NOT NULL AND s.content_hash IS NOT NULL AND e.content_hash != s.content_hash)
    OR (e.content_hash IS NULL AND s.modified_at IS NOT NULL AND s.modified_at * 1000 > e.embedded_at)
)";

/// Notes that need an embedding made, new notes first, then edited ones, then notes whose
/// embedding came from another model. At most `limit`.
pub fn pending_embeddings(
    conn: &Connection,
    model: &str,
    limit: usize,
) -> Result<Vec<PendingEmbedding>> {
    let sql = format!(
        "SELECT f.path,
                CASE WHEN e.note_path IS NULL THEN 0
                     WHEN e.model != ?1 THEN 2
                     ELSE 1 END AS reason
           FROM notes_fts_rows f
           LEFT JOIN embeddings e ON e.note_path = f.path
           LEFT JOIN sync_state s ON s.path = f.path
          WHERE e.note_path IS NULL OR e.model != ?1 OR {STALE_EMBEDDING}
          ORDER BY (e.note_path IS NULL) DESC, (e.model != ?1) ASC, f.path
          LIMIT ?2"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(rusqlite::params![model, limit as i64], |row| {
        let reason = match row.get::<_, i64>(1)? {
            0 => EmbedReason::Missing,
            2 => EmbedReason::OtherModel,
            _ => EmbedReason::Edited,
        };
        Ok(PendingEmbedding {
            path: row.get(0)?,
            reason,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Embeddings made from an older version of their note, whatever model made them.
pub fn stale_embedding_count(conn: &Connection) -> Result<usize> {
    let sql = format!(
        "SELECT COUNT(*)
           FROM embeddings e
           JOIN sync_state s ON s.path = e.note_path
          WHERE {STALE_EMBEDDING}"
    );
    Ok(conn.query_row(&sql, [], |row| row.get(0))?)
}

/// Retrieve the stored embedding for a note. Returns `None` if not found.
pub fn get_embedding(conn: &Connection, path: &str) -> Result<Option<Vec<f32>>> {
    let mut stmt = conn.prepare("SELECT embedding FROM embeddings WHERE note_path = ?1")?;
    let result = stmt.query_row([path], |row| {
        let blob: Vec<u8> = row.get(0)?;
        Ok(blob)
    });
    match result {
        Ok(blob) => Ok(Some(bytes_to_embedding(&blob))),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

// ─── Semantic Search ─────────────────────────────────────────────────────────

/// Most embeddings one search compares. When there are more, the most recently made are taken, the
/// same ones every time.
const MAX_COMPARED: i64 = 10_000;

/// Cosine similarity of `query` (whose length is `query_norm`) and a stored vector, read straight
/// from its bytes. `None` for a vector of another size, which cannot be compared.
fn similarity_to_blob(query: &[f32], query_norm: f32, blob: &[u8]) -> Option<f32> {
    let (chunks, rest) = blob.as_chunks::<4>();
    if !rest.is_empty() || chunks.len() != query.len() {
        return None;
    }
    let (mut dot, mut squares) = (0.0f32, 0.0f32);
    for (q, chunk) in query.iter().zip(chunks) {
        let v = f32::from_le_bytes(*chunk);
        dot += q * v;
        squares += v * v;
    }
    let norms = query_norm * squares.sqrt();
    Some(if norms == 0.0 { 0.0 } else { dot / norms })
}

/// The path of every note but `skip` with a vector made by `model`, with its similarity to `query`.
///
/// Only vectors made by `model` are compared: while notes are re-embedded with a new model the
/// table holds vectors of different sizes and meanings, and mixing them gives meaningless scores.
/// Only notes still in the index count, so a stale row cannot return a deleted note. One vector is
/// in memory at a time.
fn similarities(
    conn: &Connection,
    query: &[f32],
    model: &str,
    skip: Option<&str>,
) -> Result<Vec<(String, f32)>> {
    let query_norm = query.iter().map(|x| x * x).sum::<f32>().sqrt();
    let mut stmt = conn.prepare(&format!(
        "SELECT note_path, embedding FROM embeddings
          WHERE rowid IN (SELECT rowid FROM embeddings
                           WHERE model = ?1 AND note_path IS NOT ?2 AND {LIVE_NOTE}
                           ORDER BY embedded_at DESC, note_path
                           LIMIT ?3)"
    ))?;
    let mut rows = stmt.query(rusqlite::params![model, skip, MAX_COMPARED])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        if let Ok(blob) = row.get_ref(1)?.as_blob()
            && let Some(score) = similarity_to_blob(query, query_norm, blob)
        {
            out.push((row.get(0)?, score));
        }
    }
    Ok(out)
}

/// Search hits for `scored`, in its order, with each note's title and tags from the index.
/// A note's first words, headings and blank lines left out: what a hit found by meaning shows, since
/// no word of the query marks a better place to cut.
fn opening(start: &str) -> String {
    let words = start
        .lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .flat_map(str::split_whitespace)
        .collect::<Vec<_>>()
        .join(" ");
    hq_core::text::truncate_chars(&words, OPENING_CHARS).to_string()
}

const OPENING_CHARS: usize = 160;

fn hits(conn: &Connection, scored: Vec<(String, f32)>) -> Result<Vec<SearchResult>> {
    let mut stmt = conn.prepare(
        "SELECT title, tags, substr(content, 1, 600) FROM notes_fts
          WHERE rowid = (SELECT fts_rowid FROM notes_fts_rows WHERE path = ?1)",
    )?;
    Ok(scored
        .into_iter()
        .map(|(path, score)| {
            let (title, tags, start) = stmt
                .query_row([&path], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })
                .map(|(title, tags, start)| {
                    let tags = tags.split_whitespace().map(String::from).collect();
                    (title, tags, opening(&start))
                })
                .unwrap_or_else(|_| (title_from_path(&path), Vec::new(), String::new()));
            SearchResult {
                title,
                notebook: notebook_from_path(&path),
                note_path: path,
                snippet: start,
                tags,
                relevance: f64::from(score),
                match_type: MatchType::Semantic,
            }
        })
        .collect())
}

/// Semantic search: the `limit` notes whose embedding is closest to `query_embedding`, closest
/// first. Background folders go last, before the cut, so they never crowd out a current note.
pub fn semantic_search(
    conn: &Connection,
    query_embedding: &[f32],
    model: &str,
    limit: usize,
) -> Result<Vec<SearchResult>> {
    let mut scored = similarities(conn, query_embedding, model, None)?;
    scored.sort_by(|a, b| {
        super::is_background(&a.0)
            .cmp(&super::is_background(&b.0))
            .then_with(|| b.1.total_cmp(&a.1))
            .then_with(|| a.0.cmp(&b.0))
    });
    scored.truncate(limit);
    hits(conn, scored)
}

// ─── Similar Notes ───────────────────────────────────────────────────────────

/// Find notes most similar to a given note using stored embeddings.
/// Only returns results above the `threshold` cosine similarity.
pub fn find_similar_notes(
    conn: &Connection,
    path: &str,
    limit: usize,
    threshold: f32,
) -> Result<Vec<SearchResult>> {
    use rusqlite::OptionalExtension;
    let source: Option<(Vec<u8>, String)> = conn
        .query_row(
            "SELECT embedding, model FROM embeddings WHERE note_path = ?1",
            [path],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((source, model)) = source else {
        return Ok(Vec::new());
    };
    let mut scored = similarities(conn, &bytes_to_embedding(&source), &model, Some(path))?;
    scored.retain(|(_, score)| *score >= threshold);
    scored.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    scored.truncate(limit);
    hits(conn, scored)
}
