//! Web tools — search and fetch for agent sessions.
//!
//! Search works with no setup through a built-in engine pool; a configured
//! SearxNG instance is tried first and the paid Brave Search API last (see
//! `hq_tools_web::web`). Fetching reduces a page to its main content, recovers
//! client-rendered pages from their embedded data and, last, a Jina Reader
//! fallback; no API key required for either tool.

use anyhow::Result;
use async_trait::async_trait;
use hq_core::types::ToolResult;
use hq_tools_web::web;
use serde_json::{Value, json};
use tracing::debug;

use crate::coding::text_result;
use crate::tools::AgentTool;

// ─── WebSearchTool ──────────────────────────────────────────────

/// Search the web. SearxNG when configured, then the built-in engines, then Brave Search.
pub struct WebSearchTool {
    searxng_url: Option<String>,
    brave_api_key: Option<String>,
    native: bool,
}

impl WebSearchTool {
    pub fn new(searxng_url: Option<String>, brave_api_key: Option<String>, native: bool) -> Self {
        Self {
            searxng_url,
            brave_api_key,
            native,
        }
    }
}

#[async_trait]
impl AgentTool for WebSearchTool {
    fn name(&self) -> &str {
        "web_search"
    }

    fn behavioral_prompt(&self) -> Option<&str> {
        Some(
            "Cite the sources you used. Include the current year when the answer is time-sensitive, since the model's training data lags. Search before answering anything about current events, prices, or releases.",
        )
    }

    fn description(&self) -> &str {
        concat!(
            "Search the web, no key needed (a configured SearxNG first, built-in engines, Brave ",
            "last). Use it for docs, error messages, versions and anything that may have changed ",
            "since training. Returns titles, URLs and snippets, and lists any filter it could not ",
            "apply.",
        )
    }

    fn parameters(&self) -> Value {
        web::web_search_parameters()
    }

    fn is_read_only(&self) -> bool {
        true
    }

    fn timeout_ms(&self) -> Option<u64> {
        Some(web::SEARCH_TOOL_TIMEOUT_MS)
    }

    async fn execute(&self, _id: &str, args: Value) -> Result<ToolResult> {
        let query = args
            .get("query")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("missing required parameter: query"))?;

        if query.len() < 2 {
            return Ok(text_result("Error: query must be at least 2 characters"));
        }

        let opts = match web::SearchOptions::from_args(&args) {
            Ok(opts) => opts,
            Err(e) => return Ok(text_result(format!("Error: {e}"))),
        };

        // The query may carry a credential that `web_search` refuses; log it redacted.
        debug!(query = %hq_core::redact::redact_secrets(query), ?opts, "agent web_search");

        match web::web_search(
            query,
            &opts,
            self.searxng_url.as_deref(),
            self.brave_api_key.as_deref(),
            self.native,
        )
        .await
        {
            Ok(results) => Ok(text_result(web::format_search_results(&results))),
            Err(e) => Ok(text_result(format!("Search failed: {}", e))),
        }
    }
}

// ─── WebFetchTool ───────────────────────────────────────────────

/// Fetch a URL and extract clean text content, or keep a file. No API key required.
pub struct WebFetchTool {
    /// Where files are kept. `None` for a child that only looks.
    keeper: Option<web::Keeper>,
}

impl WebFetchTool {
    /// Files go into `vault`; `db` records that they came from outside.
    pub fn new(vault: &std::path::Path, db: Option<&std::sync::Arc<hq_db::Database>>) -> Self {
        let record = db.map(|db| hq_tools::provenance::import_recorder(db.clone(), vault.into()));
        Self {
            keeper: Some(web::Keeper::new(vault, record)),
        }
    }

    /// The same tool, keeping nothing.
    pub fn without_saving(mut self) -> Self {
        self.keeper = None;
        self
    }
}

/// Characters of a saved file's text returned beside its path, unless more is asked for.
const SAVED_TEXT_CHARS: usize = 8_000;

#[async_trait]
impl AgentTool for WebFetchTool {
    fn name(&self) -> &str {
        "web_fetch"
    }

    fn behavioral_prompt(&self) -> Option<&str> {
        Some(
            "Keep max_chars at or below 8000 — larger fetches crowd out the rest of the context. Quote at most 125 characters from any single source in your answer.",
        )
    }

    fn description(&self) -> &str {
        concat!(
            "Fetch a URL as clean text: web pages with their links, API responses, and PDFs ",
            "(OCR for scans where the host can).\n\n",
            "A picture is saved in the vault. save: true keeps the file itself (any type up to ",
            "50 MB) and shows the owner a card; audio, video and archives are never read.\n\n",
            "Blocks localhost and private addresses, also after redirects.",
        )
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "required": ["url"],
            "properties": {
                "url": {
                    "type": "string",
                    "description": "The URL to fetch (http or https only)"
                },
                "max_chars": {
                    "type": "integer",
                    "description": "Maximum characters to return (default 50000)"
                },
                "find": {
                    "type": "string",
                    "description": "For one detail in a long page or PDF"
                },
                "save": {
                    "type": "boolean",
                    "description": "Keep the file in the vault"
                }
            }
        })
    }

    fn is_read_only(&self) -> bool {
        true
    }

    fn timeout_ms(&self) -> Option<u64> {
        Some(web::FETCH_TOOL_TIMEOUT_MS)
    }

    async fn execute(&self, _id: &str, args: Value) -> Result<ToolResult> {
        let url = args
            .get("url")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("missing required parameter: url"))?;

        let save = args.get("save").and_then(Value::as_bool).unwrap_or(false);
        let asked = args
            .get("max_chars")
            .and_then(|v| v.as_u64())
            .map(|n| n as usize);
        let find = web::find_arg(&args);
        // `find` looks through the whole page, then keeps what matched.
        let max_chars = match find {
            Some(_) => usize::MAX,
            None => asked.unwrap_or(if save { SAVED_TEXT_CHARS } else { 50_000 }),
        };

        debug!(url = %url, max_chars, save, "agent web_fetch");

        let fetched = match &self.keeper {
            Some(keeper) if save => web::web_save(url, max_chars, keeper).await,
            None if save => Err(anyhow::anyhow!("files cannot be saved from here")),
            keeper => web::web_fetch(url, max_chars, keeper.as_ref()).await,
        };
        match fetched {
            Ok(mut page) => {
                if let Some(find) = find {
                    page.keep_matching(find, asked.unwrap_or(web::FIND_CHARS));
                }
                Ok(text_result(page.to_text()))
            }
            Err(e) => Ok(text_result(format!("Fetch failed: {}", e))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The schema rides in every phone request, so the description is short; the filters are
    /// described once, in the parameters, and the description keeps what only it can say.
    #[test]
    fn the_short_search_description_keeps_its_instructions_and_every_filter() {
        let tool = WebSearchTool::new(None, None, true);
        let description = tool.description();
        for phrase in [
            "no key needed",
            "SearxNG",
            "Brave",
            "could not apply",
            "since training",
        ] {
            assert!(
                description.contains(phrase),
                "lost \"{phrase}\": {description}"
            );
        }
        let schema = tool.parameters();
        for param in [
            "query",
            "max_results",
            "page",
            "freshness",
            "language",
            "country",
            "category",
            "include_domains",
            "exclude_domains",
        ] {
            assert!(schema["properties"].get(param).is_some(), "lost `{param}`");
        }
    }
}
