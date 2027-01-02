//! Tool trait and registry for agent tool execution.

use anyhow::Result;
use async_trait::async_trait;
use hq_core::types::{ToolDefinition, ToolResult, ValidationResult};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;

/// Trait for tools that an agent can invoke during a session.
///
/// The execution pipeline (distilled from claude-code):
/// 1. `validate(args)` — structural checks before any I/O; cheap and safe to abort
/// 2. `execute(id, args)` — actual work, only called when validation passes
#[async_trait]
pub trait AgentTool: Send + Sync {
    /// Unique name of this tool (e.g., "bash", "read_file").
    fn name(&self) -> &str;

    /// Human-readable description shown to the LLM.
    fn description(&self) -> &str;

    /// JSON Schema for the tool's parameters.
    fn parameters(&self) -> Value;

    /// Validate arguments before any execution. Override to add tool-specific
    /// checks: required fields, path policy, file staleness, etc.
    /// Default always succeeds.
    async fn validate(&self, _args: &Value) -> ValidationResult {
        ValidationResult::ok()
    }

    /// Why this call could not run here right now; see
    /// `hq_tool_api::registry::HqTool::cannot_run_now`. Default `None`.
    async fn cannot_run_now(&self, _args: &Value) -> Option<String> {
        None
    }

    /// Execute the tool with the given arguments.
    /// `id` is the tool_call_id from the LLM response.
    /// Only called after `validate` returns `ValidationResult::Ok`.
    async fn execute(&self, id: &str, args: Value) -> Result<ToolResult>;

    /// Category tag for capability-profile filtering (e.g. "browser", "audio").
    /// Matches the same category strings used by `HqTool::category()`.
    fn category(&self) -> &str {
        "general"
    }

    /// Whether this tool performs only read operations (no side effects).
    fn is_read_only(&self) -> bool {
        false
    }

    /// Whether this tool performs destructive/irreversible operations.
    /// Destructive tools get extra confirmation in governed modes.
    fn is_destructive(&self) -> bool {
        false
    }

    /// Excluded from any session not directly driven by a live user turn —
    /// see `hq_tool_api::registry::HqTool::requires_live_user_turn` for the
    /// full rationale; this mirrors it on the native `AgentTool` side so
    /// `hq_agent::governance::ToolGuardian::build_registry` can enforce it
    /// regardless of which trait a tool was originally written against.
    /// Default `false`.
    fn requires_live_user_turn(&self) -> bool {
        false
    }

    /// Short search hint (3-10 words) for deferred tool discovery.
    /// Used by ToolSearch to match user intent without loading full schemas.
    fn search_hint(&self) -> &str {
        self.description()
    }

    /// Visibility policy for this tool. Used by `SessionBuilder` to filter the
    /// tool list to those allowed by the active `SessionProfile`.
    /// Defaults to `Standard` so all existing core tools remain visible in
    /// Standard and Full sessions. Override to `Weak` for tools that should
    /// appear even in lightweight relay sessions.
    fn tool_policy(&self) -> hq_tool_api::registry::ToolPolicy {
        hq_tool_api::registry::ToolPolicy::Standard
    }

    /// Guidance on *how* to use this tool well, injected into the system
    /// prompt rather than sent per-turn. Mirrors `HqTool::behavioral_prompt`.
    /// Default `None` — only tools with non-obvious usage rules need it.
    fn behavioral_prompt(&self) -> Option<&str> {
        None
    }

    /// Cooperative per-call deadline in milliseconds, enforced once by
    /// `GovernedTool::execute` (distilled from DeepSeek Harness's
    /// `tools/execute` timeout middleware: the tool declares the budget, one
    /// shared wrapper enforces it). Default `None` — no deadline.
    ///
    /// This is advisory to the wrapper, not a hard kill: only tools whose
    /// `execute` genuinely forwards a cancellation signal to the work they
    /// await should declare a value, since a tool that ignores cancellation
    /// keeps running after the wrapper gives up and reports `TOOL_TIMEOUT`.
    fn timeout_ms(&self) -> Option<u64> {
        None
    }
}

/// Longest per-tool behavioral note admitted into the prompt or a `tool_search` result.
pub(crate) const MAX_BEHAVIORAL_NOTE_CHARS: usize = 280;

/// Registry holding all available tools for a session.
///
/// Tools are stored behind [`Arc`] so an execution handle can be cloned out of
/// the registry (see [`get_shared`](Self::get_shared)) and awaited *without*
/// holding the registry lock across the await — letting concurrent-safe
/// (read-only) tools actually run in parallel while governance state (call
/// counters, denial tracking) stays shared through the same `Arc`.
pub struct ToolRegistry {
    tools: HashMap<String, Arc<dyn AgentTool>>,
    /// When set, only these tools send their schema every turn; the rest are deferred and
    /// listed by name in the catalog until `tool_search` activates them.
    eager: Option<std::collections::HashSet<String>>,
    /// Tools `tool_search` activated, in the order it did. Their schemas go after the sorted
    /// base block so a load adds to the end of the tools array instead of changing the middle,
    /// and a provider that caches the tools as a prefix reuses everything before it.
    activated: Vec<String>,
}

impl ToolRegistry {
    pub fn new() -> Self {
        Self {
            tools: HashMap::new(),
            eager: None,
            activated: Vec::new(),
        }
    }

    /// Send full schemas only for `names` (and for tools activated later); defer every other
    /// tool. A tool that defers itself stays deferred.
    pub fn keep_eager_only<I: IntoIterator<Item = String>>(&mut self, names: I) {
        self.eager = Some(names.into_iter().collect());
    }

    /// Send `name`'s full schema from now on, once `tool_search` has found it, so a provider
    /// that only accepts calls to declared functions can call it.
    pub fn activate(&mut self, name: &str) {
        if let Some(eager) = self.eager.as_mut()
            && eager.insert(name.to_string())
        {
            self.activated.push(name.to_string());
        }
    }

    /// Whether `name`'s schema is left out of the tool list until something loads it.
    pub(crate) fn is_deferred(&self, name: &str) -> bool {
        self.eager.as_ref().is_some_and(|e| !e.contains(name))
    }

    /// Register a tool. Overwrites any existing tool with the same name.
    pub fn register(&mut self, tool: Box<dyn AgentTool>) {
        let name = tool.name().to_string();
        // Box -> Arc is a pointer move (no re-allocation of the trait object).
        self.tools.insert(name, Arc::from(tool));
    }

    /// Look up a tool by name (borrowing handle, tied to the registry lock).
    pub fn get(&self, name: &str) -> Option<&dyn AgentTool> {
        self.tools.get(name).map(|t| &**t)
    }

    /// Obtain a cloneable, `'static` execution handle for a tool by name.
    ///
    /// Unlike [`get`](Self::get), the returned [`Arc`] outlives the registry
    /// borrow, so callers can release the registry lock *before* awaiting
    /// `execute` — the fix that lets read-only tools run concurrently instead of
    /// serializing on the shared registry mutex. Governance counters and deferred
    /// activation are preserved because the handle points at the same governed
    /// tool instance stored in the registry.
    pub fn get_shared(&self, name: &str) -> Option<Arc<dyn AgentTool>> {
        self.tools.get(name).cloned()
    }

    /// Return tool definitions for LLM function calling.
    ///
    /// Sorted by name: definitions ride in the cached request prefix, and
    /// `HashMap` iteration order is randomized per process, so unsorted
    /// output would invalidate that cache on every restart.
    pub fn definitions(&self) -> Vec<ToolDefinition> {
        let mut out: Vec<ToolDefinition> = self.tools.values().map(definition_of).collect();
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }

    /// Number of registered tools.
    pub fn len(&self) -> usize {
        self.tools.len()
    }

    /// Whether the registry is empty.
    pub fn is_empty(&self) -> bool {
        self.tools.is_empty()
    }

    /// Iterate over tool names.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.tools.keys().map(|s| s.as_str())
    }

    /// Return compact catalog entries (name + search hint) for deferred tools.
    /// Non-deferred tools are excluded since their full schemas are sent directly.
    /// Sorted by name for the same prompt-cache reason as `definitions()`.
    pub fn deferred_catalog(&self) -> Vec<(String, String)> {
        self.deferred_catalog_entries()
            .into_iter()
            .map(|(name, hint, _)| (name, hint))
            .collect()
    }

    /// Name and a short hint of every tool whose schema is sent, for ranking them beside the
    /// deferred ones. Sorted by name.
    pub fn loaded_catalog(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = self
            .tools
            .iter()
            .filter(|(name, _)| !self.is_deferred(name))
            .map(|(name, t)| {
                let hint = t.search_hint();
                let hint = if hint == t.description() {
                    hq_tool_api::registry::derive_search_hint(hint)
                } else {
                    hint.to_string()
                };
                (name.clone(), hint)
            })
            .collect();
        out.sort();
        out
    }

    /// [`Self::deferred_catalog`] with one more field: whether the tool has a search hint of its
    /// own (keywords somebody wrote for it) rather than its description standing in for one. The
    /// catalog in the prompt shortens only the second kind.
    pub fn deferred_catalog_entries(&self) -> Vec<(String, String, bool)> {
        let mut out: Vec<(String, String, bool)> = self
            .tools
            .iter()
            .filter(|(name, _)| self.is_deferred(name))
            .map(|(_, t)| {
                let hint = t.search_hint();
                (
                    t.name().to_string(),
                    hint.to_string(),
                    hint != t.description(),
                )
            })
            .collect();
        out.sort_by(|a, b| a.0.cmp(&b.0));
        out
    }

    /// The ` Did you mean: ...?` suffix for a tool name that is not registered: the closest
    /// registered names with their call shapes, or an empty string when nothing is close.
    pub fn did_you_mean(&self, wanted: &str) -> String {
        let mut defs: Vec<ToolDefinition> = self.tools.values().map(definition_of).collect();
        defs.sort_by(|a, b| a.name.cmp(&b.name));
        let tools: Vec<(&str, &serde_json::Value)> = defs
            .iter()
            .map(|d| (d.name.as_str(), &d.parameters))
            .collect();
        hq_tool_api::registry::did_you_mean(wanted, &tools)
    }

    /// Return the full definition for a single tool by name.
    /// Used by ToolSearch to load schemas on demand.
    pub fn definition_for(&self, name: &str) -> Option<ToolDefinition> {
        self.tools.get(name).map(definition_of)
    }

    /// Return definitions for non-deferred tools only.
    /// Deferred tools should be loaded on demand via `definition_for()`.
    /// The base block is sorted by name for the same prompt-cache reason as `definitions()`;
    /// tools activated mid-session follow it in the order they were loaded, so a load only
    /// appends and never reorders what a cached prefix already holds.
    pub fn active_definitions(&self) -> Vec<ToolDefinition> {
        let mut out: Vec<ToolDefinition> = self
            .tools
            .iter()
            .filter(|(name, _)| !self.is_deferred(name) && !self.activated.contains(name))
            .map(|(_, t)| definition_of(t))
            .collect();
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out.extend(self.activated.iter().filter_map(|name| {
            let tool = self.tools.get(name)?;
            (!self.is_deferred(name)).then(|| definition_of(tool))
        }));
        out
    }

    /// Per-tool usage guidance for the tools that provide it, as a
    /// system-prompt section.
    ///
    /// Sessions get this instead of a name+hint enumeration: their tool
    /// schemas already ship in full every turn, so listing the names again
    /// is pure duplication. Notes are truncated on a char boundary.
    ///
    /// Only tools whose schema is sent get a note here. A deferred tool's note would sit in
    /// the cached system message for a tool the model cannot call yet (on a phone that was
    /// about 2.4 KB on every request); [`behavioral_note_for`](Self::behavioral_note_for)
    /// hands it over in the `tool_search` result instead, when the tool is loaded.
    pub fn behavioral_block(&self, max_chars_per_note: usize) -> String {
        let mut notes: Vec<(&str, &str)> = self
            .tools
            .iter()
            .filter(|(name, _)| !self.is_deferred(name))
            .filter_map(|(_, t)| t.behavioral_prompt().map(|bp| (t.name(), bp)))
            .collect();
        if notes.is_empty() {
            return String::new();
        }
        notes.sort_by(|a, b| a.0.cmp(b.0));

        let mut out = String::with_capacity(notes.len() * (max_chars_per_note + 24) + 64);
        out.push_str("## Tool Usage Notes\n\n");
        for (name, note) in notes {
            out.push_str(&format!(
                "- **{name}**: {}\n",
                hq_tool_api::registry::truncate_note(note, max_chars_per_note)
            ));
        }
        out
    }

    /// The usage note for one tool, cut the way [`behavioral_block`](Self::behavioral_block)
    /// cuts it, for a tool whose note was left out of the system message because its schema
    /// was not loaded.
    pub fn behavioral_note_for(&self, name: &str, max_chars: usize) -> Option<String> {
        let note = self.tools.get(name)?.behavioral_prompt()?;
        Some(hq_tool_api::registry::truncate_note(note, max_chars))
    }

    /// Compact `name: hint` catalog grouped by category.
    ///
    /// Only used for weak sessions, where the tool set is small enough that
    /// enumerating it is cheaper than the schemas it replaces.
    pub fn catalog_block_by_category(&self) -> String {
        let mut visible: Vec<&Arc<dyn AgentTool>> = self.tools.values().collect();
        if visible.is_empty() {
            return String::new();
        }
        visible.sort_by(|a, b| (a.category(), a.name()).cmp(&(b.category(), b.name())));

        let mut out = String::with_capacity(visible.len() * 60 + 128);
        out.push_str(&format!("## Your Tools ({} available)\n", visible.len()));
        let mut current: Option<&str> = None;
        for tool in &visible {
            if current != Some(tool.category()) {
                current = Some(tool.category());
                out.push_str(&format!("\n**{}**\n", tool.category()));
            }
            let hint = hq_tool_api::registry::derive_search_hint(tool.search_hint());
            out.push_str(&format!("- `{}` — {hint}\n", tool.name()));
        }
        out
    }
}

fn definition_of(tool: &Arc<dyn AgentTool>) -> ToolDefinition {
    ToolDefinition {
        name: tool.name().to_string(),
        description: tool.description().to_string(),
        parameters: tool.parameters(),
    }
}

impl Default for ToolRegistry {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod activation_order_tests {
    use super::*;

    struct Stub(&'static str);

    #[async_trait]
    impl AgentTool for Stub {
        fn name(&self) -> &str {
            self.0
        }
        fn description(&self) -> &str {
            "a stub"
        }
        fn parameters(&self) -> Value {
            serde_json::json!({"type": "object", "properties": {}})
        }
        async fn execute(&self, _id: &str, _args: Value) -> Result<ToolResult> {
            unreachable!("not called")
        }
    }

    fn registry() -> ToolRegistry {
        let mut r = ToolRegistry::new();
        for name in ["delta", "alpha", "charlie", "bravo", "echo"] {
            r.register(Box::new(Stub(name)));
        }
        r.keep_eager_only(["alpha".to_string(), "delta".to_string()]);
        r
    }

    fn names(r: &ToolRegistry) -> Vec<String> {
        r.active_definitions().into_iter().map(|d| d.name).collect()
    }

    #[test]
    fn a_loaded_tool_is_appended_after_the_sorted_base_block() {
        let mut r = registry();
        assert_eq!(names(&r), ["alpha", "delta"]);

        // `bravo` sorts before `delta`, but it must not move what a cached prefix already holds.
        r.activate("echo");
        r.activate("bravo");
        assert_eq!(names(&r), ["alpha", "delta", "echo", "bravo"]);
    }

    #[test]
    fn loading_a_tool_twice_or_an_already_eager_one_changes_nothing() {
        let mut r = registry();
        r.activate("charlie");
        r.activate("charlie");
        r.activate("alpha");
        assert_eq!(names(&r), ["alpha", "delta", "charlie"]);
    }

    #[test]
    fn a_loaded_tool_leaves_the_deferred_catalog() {
        let mut r = registry();
        r.activate("echo");
        let deferred: Vec<String> = r.deferred_catalog().into_iter().map(|(n, _)| n).collect();
        assert_eq!(deferred, ["bravo", "charlie"]);
    }

    #[test]
    fn without_a_deferral_set_nothing_is_appended() {
        let mut r = ToolRegistry::new();
        r.register(Box::new(Stub("beta")));
        r.register(Box::new(Stub("alpha")));
        r.activate("beta");
        assert_eq!(names(&r), ["alpha", "beta"]);
    }
}

#[cfg(test)]
mod usage_note_tests {
    use super::*;

    struct Noted(&'static str, &'static str);

    #[async_trait]
    impl AgentTool for Noted {
        fn name(&self) -> &str {
            self.0
        }
        fn description(&self) -> &str {
            "a stub"
        }
        fn parameters(&self) -> Value {
            serde_json::json!({"type": "object", "properties": {}})
        }
        fn behavioral_prompt(&self) -> Option<&str> {
            Some(self.1)
        }
        async fn execute(&self, _id: &str, _args: Value) -> Result<ToolResult> {
            unreachable!("not called")
        }
    }

    fn registry() -> ToolRegistry {
        let mut r = ToolRegistry::new();
        r.register(Box::new(Noted("sent", "note for a sent tool")));
        r.register(Box::new(Noted("held", "note for a held tool")));
        r.keep_eager_only(["sent".to_string()]);
        r
    }

    /// The notes ride in the cached system message, so a note for a tool whose schema is not
    /// sent is bytes on every request for something the model cannot call.
    #[test]
    fn the_system_message_carries_notes_only_for_tools_whose_schema_is_sent() {
        let block = registry().behavioral_block(280);
        assert!(block.contains("**sent**: note for a sent tool"), "{block}");
        assert!(!block.contains("held"), "{block}");
    }

    #[test]
    fn a_tool_that_gets_loaded_keeps_its_note_for_the_tool_search_result() {
        let mut r = registry();
        assert_eq!(
            r.behavioral_note_for("held", 280).as_deref(),
            Some("note for a held tool")
        );
        // Loading it does not change the system message already sent; the next build adds it.
        r.activate("held");
        assert!(r.behavioral_block(280).contains("**held**"));
    }

    #[test]
    fn a_session_with_nothing_eager_has_no_notes_block() {
        let mut r = registry();
        r.keep_eager_only(Vec::new());
        assert!(r.behavioral_block(280).is_empty());
    }
}
