//! Full search client — FTS5 keyword search, vector embeddings, cosine similarity,
//! and hybrid search.
//!
//! Port of the TypeScript `SearchClient` from `packages/vault-client/src/search.ts`.

mod fts;
mod reconcile;
#[cfg(test)]
mod reconcile_tests;
mod semantic;
#[cfg(test)]
mod tests;

pub use fts::*;
pub use reconcile::*;
pub use semantic::*;

use std::collections::HashMap;

use anyhow::Result;
use rusqlite::Connection;

use hq_core::types::{MatchType, SearchResult, SearchStats};

/// Extract notebook name from a relative note path (e.g. "Notebooks/Projects/foo.md" -> "Projects").
pub(crate) fn notebook_from_path(path: &str) -> String {
    let parts: Vec<&str> = path.split('/').collect();
    if parts.len() > 1 {
        parts[1].to_string()
    } else {
        "Unknown".to_string()
    }
}

/// Extract a title from a file path (basename without .md extension).
pub fn title_from_path(path: &str) -> String {
    let basename = path.rsplit('/').next().unwrap_or(path);
    basename.strip_suffix(".md").unwrap_or(basename).to_string()
}

// ─── Hybrid Search ───────────────────────────────────────────────────────────

/// The usual reciprocal rank fusion constant: it keeps one list's first place from outweighing a
/// note both lists rank well.
const RRF_K: f64 = 60.0;

/// Hybrid search: keyword and semantic search merged by reciprocal rank fusion. The two score on
/// scales that cannot be compared (BM25 and cosine), so only each note's place in each list
/// counts. A note first in both lists scores 1.0.
pub fn hybrid_search(
    conn: &Connection,
    query: &str,
    query_embedding: Option<(&[f32], &str)>,
    limit: usize,
) -> Result<Vec<SearchResult>> {
    let Some((query_embedding, model)) = query_embedding else {
        // No embedding available — return keyword-only results
        return keyword_search(conn, query, limit);
    };
    let keyword_results = fts::keyword_search_wide(conn, query, limit * 2)?;
    let semantic_results = semantic_search(conn, query_embedding, model, limit * 2)?;

    // Merge into a map keyed by note_path
    let mut merged: HashMap<String, SearchResult> = HashMap::new();
    for list in [keyword_results, semantic_results] {
        for (place, r) in list.into_iter().enumerate() {
            let share = (RRF_K + 1.0) / (RRF_K + place as f64 + 1.0) / 2.0;
            merged
                .entry(r.note_path.clone())
                .and_modify(|existing| existing.relevance += share)
                .or_insert(SearchResult {
                    relevance: share,
                    match_type: MatchType::Hybrid,
                    ..r
                });
        }
    }

    let mut results: Vec<SearchResult> = merged.into_values().collect();
    results.sort_by(|a, b| {
        is_background(&a.note_path)
            .cmp(&is_background(&b.note_path))
            .then_with(|| b.relevance.total_cmp(&a.relevance))
            .then_with(|| a.note_path.cmp(&b.note_path))
    });
    results.truncate(limit);
    Ok(results)
}

// ─── Stats ───────────────────────────────────────────────────────────────────

/// Get search index statistics: FTS count + embedding count.
pub fn get_stats(conn: &Connection) -> Result<SearchStats> {
    let fts_count: usize =
        conn.query_row("SELECT COUNT(*) FROM notes_fts_rows", [], |row| row.get(0))?;
    let embedding_count: usize =
        conn.query_row("SELECT COUNT(*) FROM embeddings", [], |row| row.get(0))?;
    Ok(SearchStats {
        fts_count,
        embedding_count,
    })
}
