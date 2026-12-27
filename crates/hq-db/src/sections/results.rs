//! Section hits as search results, merged by place with what meaning found.

use std::collections::HashMap;

use anyhow::Result;
use hq_core::types::{MatchType, SearchResult};
use rusqlite::{Connection, OptionalExtension};

use super::{Hit, RRF_K};

/// About how much of a section a result shows.
const SNIPPET_CHARS: usize = 240;

/// `hits` and `meaning` (notes found by their vectors) as one list, each note once, ordered by its
/// places in the two. A note first in every list it could be in scores 1.0.
pub fn results(
    main: &Connection,
    query: &str,
    hits: &[Hit],
    meaning: Vec<SearchResult>,
    limit: usize,
) -> Result<Vec<SearchResult>> {
    let lists = if meaning.is_empty() { 1.0 } else { 2.0 };
    let share = |place: usize| (RRF_K + 1.0) / (RRF_K + place as f64 + 1.0) / lists;
    let mut stmt = main.prepare(
        "SELECT title, tags FROM notes_fts
          WHERE rowid = (SELECT fts_rowid FROM notes_fts_rows WHERE path = ?1)",
    )?;
    let mut merged: HashMap<String, SearchResult> = HashMap::new();
    for (place, hit) in hits.iter().enumerate() {
        // A note gone from the main index since the section index saw it is not answered with.
        let found: Option<(String, String)> = stmt
            .query_row([&hit.path], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        let Some((title, tags)) = found else {
            continue;
        };
        let flat = hit.text.split_whitespace().collect::<Vec<_>>().join(" ");
        merged.insert(
            hit.path.clone(),
            SearchResult {
                note_path: hit.path.clone(),
                title,
                notebook: crate::search::notebook_from_path(&hit.path),
                snippet: crate::chat_snippet::excerpt(&flat, query, SNIPPET_CHARS).0,
                tags: tags.split_whitespace().map(String::from).collect(),
                relevance: share(place),
                match_type: MatchType::Keyword,
            },
        );
    }
    for (place, found) in meaning.into_iter().enumerate() {
        merged
            .entry(found.note_path.clone())
            .and_modify(|held| {
                held.relevance += share(place);
                held.match_type = MatchType::Hybrid;
            })
            .or_insert(SearchResult {
                relevance: share(place),
                ..found
            });
    }
    let mut out: Vec<SearchResult> = merged.into_values().collect();
    out.sort_by(|a, b| {
        crate::search::is_background(&a.note_path)
            .cmp(&crate::search::is_background(&b.note_path))
            .then_with(|| b.relevance.total_cmp(&a.relevance))
            .then_with(|| a.note_path.cmp(&b.note_path))
    });
    out.truncate(limit);
    Ok(out)
}
