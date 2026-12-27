//! Vault search, similarity, links, backlinks, tags, the entity graph, and reindexing.

use anyhow::Result;
use async_trait::async_trait;
use hq_db::Database;
use hq_db::sections::SectionIndex;
use hq_vault::VaultClient;
use serde_json::{Value, json};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use super::{validate_path, validate_path_in_vault};
use hq_tool_api::registry::HqTool;

/// Turns a search query into a vector with the model the notes were embedded with.
pub type QueryEmbedder =
    Arc<dyn Fn(String) -> Pin<Box<dyn Future<Output = Result<Vec<f32>>> + Send>> + Send + Sync>;

/// Multi-modal search tool: supports hybrid (FTS5 + embeddings), keyword, and semantic search modes.
const TAG_FILTER_DEPTH: usize = 10;
const TAG_FILTER_MAX_FETCH: usize = 200;

pub struct VaultSearchTool {
    db: Arc<Database>,
    /// The embedder and the model label its vectors are stored under. Without one, hybrid and
    /// semantic searches are keyword searches.
    query_embedder: Option<(QueryEmbedder, String)>,
    /// Where keyword search answers from once it is built.
    sections: Option<SectionIndex>,
}

impl VaultSearchTool {
    pub fn new(db: Arc<Database>) -> Self {
        Self {
            db,
            query_embedder: None,
            sections: None,
        }
    }

    pub fn with_sections(mut self, sections: SectionIndex) -> Self {
        self.sections = Some(sections);
        self
    }

    pub fn with_query_embedder(mut self, embedder: Option<(QueryEmbedder, String)>) -> Self {
        self.query_embedder = embedder;
        self
    }

    /// The query as a vector, when this search mode uses one and an embedder is set. A failure
    /// only costs the semantic half of the search, so it is logged and the search goes on.
    async fn query_vector(&self, query: &str, mode: &str) -> Option<(Vec<f32>, String)> {
        let (embed, model) = self.query_embedder.as_ref()?;
        if !matches!(mode, "hybrid" | "semantic") || query.trim().is_empty() {
            return None;
        }
        match embed(query.to_string()).await {
            Ok(vector) => Some((vector, model.clone())),
            Err(e) => {
                tracing::warn!(error = %e, "vault_search: query embedding failed, keyword only");
                None
            }
        }
    }
}

/// The on-device embedder when this instance embeds locally. A remote one is never used for
/// queries: it would turn every search into a paid network call.
pub fn configured_query_embedder() -> Option<(QueryEmbedder, String)> {
    let config = hq_core::config::HqConfig::load_cached().ok()?;
    if !config.embeds_locally() {
        return None;
    }
    let embedder: QueryEmbedder =
        Arc::new(|q| Box::pin(async move { hq_memory::generate_embedding_local(&q).await }));
    Some((embedder, hq_memory::LOCAL_EMBEDDING_MODEL.to_string()))
}

#[async_trait]
impl HqTool for VaultSearchTool {
    fn is_read_only(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "vault_search"
    }

    fn checks_arguments(&self) -> bool {
        // The schema lists every argument `execute` reads.
        true
    }

    fn behavioral_prompt(&self) -> Option<&str> {
        Some(
            "Search the vault before answering anything about projects, decisions, or past events — the vault is ground truth and your training data is not. Try a narrower query before concluding something is not there. For \"what have we been working on\" style questions with no useful keyword, use mode: \"recent\" instead of guessing a query — it lists the most recently-touched notes directly, which a keyword search of an empty/weak query cannot do.",
        )
    }

    fn search_hint(&self) -> Option<&str> {
        Some("Find notes about a topic in the vault by keyword, meaning or recency")
    }

    fn description(&self) -> &str {
        "Search vault notes by keyword, semantic, hybrid, or recency. Supports filtering by notebook and tags, and sorting by relevance or recency. Each result includes when it was last touched."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "query": { "type": "string", "description": "Omit when mode is \"recent\"" },
                "mode": { "type": "string", "enum": ["hybrid", "keyword", "semantic", "recent"], "description": "Search mode (default: hybrid). \"recent\" lists the most recently-touched notes, no query needed.", "default": "hybrid" },
                "sort_by": { "type": "string", "enum": ["relevance", "recency"], "description": "Result ordering (default: relevance)", "default": "relevance" },
                "limit": { "type": "integer", "description": "Max results (default 20)", "default": 20 },
                "offset": { "type": "integer", "description": "recent mode" },
                "include_superseded": { "type": "boolean" },
                "notebook": { "type": "string", "description": "e.g. Projects" },
                "tags": { "type": "array", "items": { "type": "string" }, "description": "Tag filters. `saved-item` finds what the owner saved from elsewhere: shared links and Keep notes" }
            },
            "required": []
        })
    }

    fn category(&self) -> &str {
        "vault"
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let query = args
            .get("query")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let mode = args
            .get("mode")
            .and_then(|v| v.as_str())
            .unwrap_or("hybrid");
        // With no words to look for, a search finds nothing, which reads as "there is no such
        // note". The newest notes, held to the same notebook and tags, are what such a call wants.
        let no_query = mode != "recent" && query.trim().is_empty();
        let mode = if no_query { "recent" } else { mode };
        let sort_by = args
            .get("sort_by")
            .and_then(|v| v.as_str())
            .unwrap_or("relevance")
            .to_string();
        let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(20) as usize;
        let offset = match mode {
            "recent" => args.get("offset").and_then(|v| v.as_u64()).unwrap_or(0) as usize,
            _ => 0,
        };
        // The rows up to the end of this page, and one more to know whether there is a next.
        let wanted = offset.saturating_add(limit).saturating_add(1);
        let notebook_filter = args
            .get("notebook")
            .and_then(|v| v.as_str())
            .map(|s| s.to_lowercase());
        let tag_filters: Vec<String> = args
            .get("tags")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();

        // Both filters run after the search, so they need a deeper pool to fill the limit.
        let fetch = if tag_filters.is_empty() && notebook_filter.is_none() {
            wanted.saturating_mul(2)
        } else {
            wanted
                .saturating_mul(TAG_FILTER_DEPTH)
                .min(TAG_FILTER_MAX_FETCH.max(wanted))
        };
        let query_vector = self.query_vector(&query, mode).await;
        let db = self.db.clone();
        let mode_owned = mode.to_string();
        let query_owned = query.clone();
        let sort_by_owned = sort_by.clone();
        let include_superseded = args
            .get("include_superseded")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let index = self.sections.clone().map(|index| {
            if include_superseded {
                index.with_replaced()
            } else {
                index
            }
        });

        let (results, mtimes, has_more, sections, writers, said) =
            tokio::task::spawn_blocking(move || {
                db.with_conn(|conn| {
                    let by_section = match (mode_owned.as_str(), &index) {
                        ("hybrid" | "keyword", Some(index)) => section_search(
                            index,
                            conn,
                            &query_owned,
                            query_vector
                                .as_ref()
                                .filter(|_| mode_owned == "hybrid")
                                .map(|(v, model)| (v.as_slice(), model.as_str())),
                            fetch,
                        )
                        .unwrap_or_else(|e| {
                            tracing::warn!(error = %e, "vault_search: section index unreadable");
                            None
                        }),
                        _ => None,
                    };
                    let (found_by_section, sections, said) = match by_section {
                        Some((results, sections, said)) => (Some(results), Some(sections), said),
                        None => (None, None, StateSaid::default()),
                    };
                    let mut results = match mode_owned.as_str() {
                        _ if found_by_section.is_some() => found_by_section.unwrap_or_default(),
                        "recent" => hq_db::search::recent_notes(conn, fetch)?,
                        "keyword" => hq_db::search::keyword_search(conn, &query_owned, fetch)?,
                        _ => {
                            let vector = query_vector
                                .as_ref()
                                .map(|(v, model)| (v.as_slice(), model.as_str()));
                            match vector {
                                Some((vector, model)) if mode_owned == "semantic" => {
                                    hq_db::search::semantic_search(conn, vector, model, fetch)?
                                }
                                // Without a query vector, "semantic" falls back to keywords.
                                _ => {
                                    hq_db::search::hybrid_search(conn, &query_owned, vector, fetch)?
                                }
                            }
                        }
                    };

                    results.retain(|r| {
                        if let Some(ref nb) = notebook_filter
                            && r.notebook.to_lowercase() != *nb
                        {
                            return false;
                        }
                        if !tag_filters.is_empty() {
                            let has_tag = tag_filters
                                .iter()
                                .any(|t| r.tags.iter().any(|rt| rt.eq_ignore_ascii_case(t)));
                            if !has_tag {
                                return false;
                            }
                        }
                        true
                    });

                    let mut mtimes = std::collections::HashMap::new();
                    for r in &results {
                        if let Ok(Some(m)) = hq_db::vault_cache::get_mtime(conn, &r.note_path) {
                            mtimes.insert(r.note_path.clone(), m);
                        }
                    }

                    if sort_by_owned == "recency" {
                        results.sort_by_key(|r| {
                            std::cmp::Reverse(mtimes.get(&r.note_path).copied().unwrap_or(0))
                        });
                    }
                    let has_more = results.len() > offset.saturating_add(limit);
                    results.drain(..offset.min(results.len()));
                    results.truncate(limit);

                    let writers = match (&index, &sections) {
                        (Some(index), Some(_)) => {
                            index.writers(conn, results.iter().map(|r| r.note_path.as_str()))
                        }
                        _ => Default::default(),
                    };
                    Ok((results, mtimes, has_more, sections, writers, said))
                })
            })
            .await??;

        let recent = mode == "recent";
        // Judged over the hits shown, so a filtered search does not borrow another's strength.
        let strength = sections.as_ref().map(|by_path| {
            let shown: Vec<_> = results
                .iter()
                .take(3)
                .filter_map(|r| by_path.get(&r.note_path).cloned())
                .collect();
            hq_db::sections::strength(&shown)
        });
        let now = chrono::Utc::now().timestamp();
        let result_values: Vec<Value> = results
            .into_iter()
            .map(|r| {
                let last_touched = mtimes
                    .get(&r.note_path)
                    .map(|mtime| humanize_age(now, *mtime));
                // A list of recent notes is read for what changed, and a page of forty must fit one
                // reply, so it carries no preview and no score.
                let mut hit = json!({
                    "path": r.note_path,
                    "title": r.title,
                    "last_touched": last_touched,
                });
                if !recent {
                    hit["notebook"] = json!(r.notebook);
                    hit["relevance"] = json!((r.relevance * 100.0).round() / 100.0);
                    hit["match_type"] = json!(format!("{:?}", r.match_type));
                    // Left out when empty: a key with nothing in it costs tokens on every hit.
                    if !r.snippet.is_empty() {
                        hit["snippet"] = json!(r.snippet);
                    }
                    let tags = few_tags(&r.tags);
                    if !tags.is_empty() {
                        hit["tags"] = json!(tags);
                    }
                }
                // Where in the note to read, when a section of it matched.
                if let Some(found) = sections.as_ref().and_then(|s| s.get(&r.note_path)) {
                    if !found.heading.is_empty() {
                        hit["section"] = json!(found.heading);
                    }
                    if found.start_line > 0 {
                        hit["lines"] = json!(format!("{}-{}", found.start_line, found.end_line));
                    }
                }
                if let Some(state) = said.marks.about(&r.note_path) {
                    hit["state"] = state;
                }
                if let Some(by) = writers.get(&r.note_path) {
                    hit["by"] = json!(by);
                }
                if let Some(at) = mtimes
                    .get(&r.note_path)
                    .and_then(|secs| chrono::DateTime::from_timestamp(*secs, 0))
                    && let Some(mark) = freshness_mark(&r.note_path, &r.title, at)
                {
                    hit["freshness"] = mark;
                }
                hit
            })
            .collect();

        let mut found = json!({ "results": result_values, "count": result_values.len() });
        if let Some(strength) = strength {
            found["match"] = json!(strength.as_str());
        }
        if !said.held_back.is_empty() {
            found["held_back"] = json!(format!(
                "{} replaced note(s) left out; include_superseded: true shows them.",
                said.held_back.len()
            ));
        }
        if recent {
            found["offset"] = json!(offset);
            found["has_more"] = json!(has_more);
            if has_more {
                found["next_offset"] = json!(offset + result_values.len());
            }
        }
        if no_query {
            found["note"] =
                json!("There was no `query`, so these are the most recently touched notes.");
        }
        Ok(found)
    }
}

type Sections = std::collections::HashMap<String, hq_db::sections::Hit>;

/// What a search over sections found beside the hits: what the state lines say, and how many
/// replaced notes were left out.
#[derive(Default)]
struct StateSaid {
    marks: hq_db::sections::state::Marks,
    held_back: Vec<(String, String)>,
}

/// Notes found through their sections, with each note's section, or `None` while the index is
/// not built.
fn section_search(
    index: &SectionIndex,
    conn: &rusqlite::Connection,
    query: &str,
    meaning: Option<(&[f32], &str)>,
    limit: usize,
) -> Result<Option<(Vec<hq_core::types::SearchResult>, Sections, StateSaid)>> {
    let Some(answer) = index.answer(conn, query, meaning, limit)? else {
        return Ok(None);
    };
    let by_path = answer
        .hits
        .into_iter()
        .map(|h| (h.path.clone(), h))
        .collect();
    let said = StateSaid {
        marks: answer.marks,
        held_back: answer.held_back,
    };
    Ok(Some((answer.results, by_path, said)))
}

/// What a search hit can say about a note's age. A hit has no text to read, so only the name and
/// the date are judged (a model's insight note, a dated snapshot, a long-untouched note); the full
/// check runs when the note is read.
pub(crate) fn freshness_mark(
    path: &str,
    title: &str,
    modified_at: chrono::DateTime<chrono::Utc>,
) -> Option<Value> {
    let facts = hq_memory::note_freshness::NoteFacts {
        path,
        title,
        content: "",
        modified_at,
        status: None,
        superseded_by: None,
    };
    hq_memory::note_freshness::assess(&facts, &[], chrono::Utc::now().date_naive())
        .map(|marks| marks.to_json())
}

/// Most tags one search hit shows. Some notes carry twenty or more, mostly repeats, which cost
/// more than the hit they sit on. `vault_read` still returns them all.
const SHOWN_TAGS: usize = 8;

/// The first [`SHOWN_TAGS`] different tags, in the note's order.
fn few_tags(tags: &[String]) -> Vec<&str> {
    let mut seen = std::collections::HashSet::new();
    tags.iter()
        .map(|t| t.trim())
        .filter(|t| !t.is_empty() && seen.insert(t.to_lowercase()))
        .take(SHOWN_TAGS)
        .collect()
}

/// Format a note's last-cache-write time (epoch seconds) as a short relative
/// string (e.g. "3h ago") for display in search results.
fn humanize_age(now: i64, mtime: i64) -> String {
    let secs = (now - mtime).max(0);
    if secs < 60 {
        "just now".to_string()
    } else if secs < 3_600 {
        format!("{}m ago", secs / 60)
    } else if secs < 86_400 {
        format!("{}h ago", secs / 3_600)
    } else if secs < 2_592_000 {
        format!("{}d ago", secs / 86_400)
    } else {
        format!("{}mo ago", secs / 2_592_000)
    }
}

// ─── VaultFindSimilarTool ───────────────────────────────────────

/// Find semantically similar notes using stored vector embeddings.
pub struct VaultFindSimilarTool {
    db: Arc<Database>,
}

impl VaultFindSimilarTool {
    pub fn new(db: Arc<Database>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl HqTool for VaultFindSimilarTool {
    fn is_read_only(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "vault_find_similar"
    }

    fn description(&self) -> &str {
        "Find notes semantically similar to a given note using embedding cosine similarity."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Relative note path" },
                "limit": { "type": "integer", "description": "Max results (default 10)", "default": 10 },
                "threshold": { "type": "number", "description": "Minimum similarity score 0.0-1.0 (default 0.5)", "default": 0.5 }
            },
            "required": ["path"]
        })
    }

    fn category(&self) -> &str {
        "vault"
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let path = args
            .get("path")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(10) as usize;
        let threshold = args
            .get("threshold")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.5) as f32;

        validate_path(&path)?;

        let db = self.db.clone();
        let results: Vec<hq_core::types::SearchResult> = tokio::task::spawn_blocking(move || {
            db.with_conn(|conn| hq_db::search::find_similar_notes(conn, &path, limit, threshold))
        })
        .await??;

        let items: Vec<Value> = results
            .into_iter()
            .map(|r| {
                json!({
                    "path": r.note_path,
                    "title": r.title,
                    "notebook": r.notebook,
                    "similarity": r.relevance,
                    "tags": r.tags,
                })
            })
            .collect();

        Ok(json!({ "similar": items, "count": items.len() }))
    }
}

// ─── VaultLinksTool ─────────────────────────────────────────────

/// Extract outgoing links from a note.
pub struct VaultLinksTool {
    vault: Arc<VaultClient>,
}

impl VaultLinksTool {
    pub fn new(vault: Arc<VaultClient>) -> Self {
        Self { vault }
    }
}

#[async_trait]
impl HqTool for VaultLinksTool {
    fn is_read_only(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "vault_links"
    }

    fn description(&self) -> &str {
        "List the notes and files a note links to, and which of those links lead nowhere. Reads [[WikiLinks]], embeds and markdown links, and skips code."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Relative note path" }
            },
            "required": ["path"]
        })
    }

    fn category(&self) -> &str {
        "vault"
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let path = args
            .get("path")
            .and_then(|v| v.as_str())
            .unwrap_or_default();

        validate_path_in_vault(self.vault.vault_path(), path)?;

        let vault = self.vault.clone();
        let path_owned = path.to_string();

        let (links, unresolved, ambiguous) = tokio::task::spawn_blocking(move || -> Result<_> {
            let links = vault.extract_links(&path_owned)?;
            let (unresolved, ambiguous) =
                hq_vault::check::broken_links(vault.vault_path(), &path_owned)?;
            Ok((links, unresolved, ambiguous))
        })
        .await??;

        Ok(json!({
            "path": path,
            "links": links,
            "count": links.len(),
            "unresolved": unresolved,
            "ambiguous": ambiguous
        }))
    }
}

// ─── VaultTagsTool ──────────────────────────────────────────────

/// Inspect tag usage cloud or find notes matching a tag.
pub struct VaultTagsTool {
    db: Arc<Database>,
}

impl VaultTagsTool {
    pub fn new(db: Arc<Database>) -> Self {
        Self { db }
    }
}

#[async_trait]
impl HqTool for VaultTagsTool {
    fn is_read_only(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "vault_tags"
    }

    fn description(&self) -> &str {
        "Inspect all tags across the vault with usage frequencies, or find notes matching a tag."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "tag": { "type": "string", "description": "Optional tag name to filter notes" }
            }
        })
    }

    fn category(&self) -> &str {
        "vault"
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let tag = args.get("tag").and_then(|v| v.as_str());

        let db = self.db.clone();
        if let Some(tag_str) = tag {
            let tag_owned = tag_str.to_string();
            let paths: Vec<String> = tokio::task::spawn_blocking(move || {
                db.with_conn(|conn| hq_db::search::get_tagged_note_paths(conn, &tag_owned))
            })
            .await??;
            Ok(json!({ "tag": tag_str, "notes": paths, "count": paths.len() }))
        } else {
            let tags_map =
                tokio::task::spawn_blocking(move || db.with_conn(hq_db::search::get_all_tags))
                    .await??;
            Ok(json!({ "tags": tags_map, "count": tags_map.len() }))
        }
    }
}

// ─── MemoryEntityGraphTool ──────────────────────────────────────

/// Visualize entity connections and spreading activation.
pub struct MemoryEntityGraphTool {
    db: Arc<Database>,
    vault: Option<Arc<VaultClient>>,
}

impl MemoryEntityGraphTool {
    pub fn new(db: Arc<Database>) -> Self {
        Self { db, vault: None }
    }

    /// Enables `mode: "paths"`, which re-reads each edge's source note.
    pub fn with_vault(mut self, vault: Arc<VaultClient>) -> Self {
        self.vault = Some(vault);
        self
    }

    async fn paths(&self, args: &Value) -> Result<Value> {
        let Some(vault) = self.vault.clone() else {
            anyhow::bail!("paths mode needs a vault; this registry has none");
        };
        let mut query: hq_memory::graph_paths::GraphQuery =
            serde_json::from_value(args.clone()).unwrap_or_default();
        if let Some(hops) = args.get("hops").and_then(|v| v.as_u64()) {
            query.max_hops = hops as usize;
        }
        let db = self.db.clone();
        let outcome = tokio::task::spawn_blocking(move || {
            hq_memory::graph_paths::discover(&db, &vault, &query)
        })
        .await?;
        Ok(serde_json::to_value(outcome)?)
    }
}

#[async_trait]
impl HqTool for MemoryEntityGraphTool {
    fn is_read_only(&self) -> bool {
        true
    }

    fn name(&self) -> &str {
        "memory_entity_graph"
    }

    fn description(&self) -> &str {
        "Explore connections between entities in memory. Default mode uses spreading activation from seed entities to list related concepts. mode \"paths\" returns bounded relationship chains (for example project <- criticism <- decision <- task), each edge re-checked against its source note and labelled verified or tentative; when the graph index is stale or degraded it says so and points to vault_search."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "seeds": { "type": "array", "items": { "type": "string" }, "description": "Seed entity names to start traversal from" },
                "hops": { "type": "integer", "description": "Max traversal depth (default 2; paths mode default 3, capped at 4)" },
                "limit": { "type": "integer", "description": "Max results (default 10)", "default": 10 },
                "mode": { "type": "string", "enum": ["neighborhood", "paths"], "description": "neighborhood (default) or source-backed relationship paths" },
                "max_paths": { "type": "integer", "description": "Paths mode: maximum chains returned (default 5)" }
            },
            "required": ["seeds"]
        })
    }

    fn category(&self) -> &str {
        "memory"
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        if args.get("mode").and_then(|v| v.as_str()) == Some("paths") {
            return self.paths(&args).await;
        }
        let seeds: Vec<String> = args
            .get("seeds")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default();
        let hops = args.get("hops").and_then(|v| v.as_u64()).unwrap_or(2) as usize;
        let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(10) as usize;

        let db = self.db.clone();
        let results: Vec<hq_memory::types::ActivatedEntity> =
            tokio::task::spawn_blocking(move || {
                hq_memory::entity_graph::spreading_activation(&db, &seeds, hops, 0.1, limit)
            })
            .await??;

        Ok(json!({ "entities": results, "count": results.len() }))
    }
}

// ─── VaultReindexTool ───────────────────────────────────────────

/// Force a full FTS rebuild, bypassing the daemon's 30-minute incremental
/// tick — for right after a bulk vault write (migration, rsync) that would
/// otherwise sit unsearchable for up to 30 minutes.
pub struct VaultReindexTool {
    db: Arc<Database>,
    notebooks_dir: std::path::PathBuf,
}

impl VaultReindexTool {
    pub fn new(db: Arc<Database>, vault_path: std::path::PathBuf) -> Self {
        Self {
            db,
            notebooks_dir: vault_path.join("Notebooks"),
        }
    }
}

#[async_trait]
impl HqTool for VaultReindexTool {
    fn name(&self) -> &str {
        "vault_reindex"
    }

    fn behavioral_prompt(&self) -> Option<&str> {
        Some(
            "Call this right after writing many notes at once (a migration, a bulk import) if vault_search comes back empty for content you just wrote — HQ picks new notes up by itself, but that can take up to 30 minutes.",
        )
    }

    fn description(&self) -> &str {
        "Force an immediate full rebuild of the vault's keyword search index, instead of waiting on the background indexer's 30-minute cycle."
    }

    fn parameters(&self) -> Value {
        json!({ "type": "object", "properties": {} })
    }

    fn category(&self) -> &str {
        "vault"
    }

    async fn execute(&self, _args: Value) -> Result<Value> {
        let db = self.db.clone();
        let notebooks_dir = self.notebooks_dir.clone();
        let (indexed, errors) = tokio::task::spawn_blocking(move || {
            db.with_conn(|conn| hq_db::search::rebuild_index(conn, &notebooks_dir))
        })
        .await??;

        Ok(json!({ "indexed": indexed, "errors": errors }))
    }
}
