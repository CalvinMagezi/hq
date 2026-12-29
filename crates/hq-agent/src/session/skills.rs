//! Skill hooks around a session turn: auto-loading, reminders, and review.

use anyhow::Result;
use hq_core::types::{SessionResult, ToolCall};
use hq_tool_api::traits::{self, Trait};

use super::AgentSession;

/// Argument bytes scanned per tool call for skill hints, so a huge payload stays cheap.
const MAX_HINT_SCAN_BYTES: usize = 2_000;
impl AgentSession {
    /// Nudge toward a catalog skill whose hint shows up in a tool call the
    /// agent made without loading it. At most once per skill per session.
    pub(super) fn skill_reminders(&mut self, tool_calls: &[ToolCall]) -> Vec<String> {
        let Some(index) = self.skill_index.clone() else {
            return Vec::new();
        };
        let mut reminders = Vec::new();
        for tc in tool_calls {
            if tc.name == "load_skill"
                && let Some(name) = tc.arguments.get("name").and_then(|v| v.as_str())
            {
                self.skills_in_play.insert(name.to_string());
            }
            if traits::has(tc.name.as_str(), Trait::SkillTool) {
                continue;
            }
            let args = tc.arguments.to_string();
            let end = args.floor_char_boundary(MAX_HINT_SCAN_BYTES);
            let text = format!("{} {}", tc.name, &args[..end]).to_lowercase();
            for name in index.matching(&text) {
                if self.skills_in_play.insert(name.to_string()) {
                    reminders.push(format!(
                        "Skill {name} covers this; call load_skill before continuing"
                    ));
                }
            }
        }
        reminders
    }

    /// Review the session for skill improvements: always after enough tool
    /// calls, and after a short turn when a skill was loaded recently.
    pub(super) fn review_skills_async(&mut self) {
        let since = self.tool_call_count.saturating_sub(self.skill_review_mark);
        let (agent, enabled) = (&self.config.agent_name, self.config.background_review);
        let full = crate::skill_review::due(agent, enabled, since);
        if !full && !crate::skill_review::light_due(agent, enabled, since) {
            return;
        }
        let Some(vault_path) = self.vault_path.clone() else {
            return;
        };
        // Only the full path resets, so skipped light reviews still add up to one.
        if full {
            self.skill_review_mark = self.tool_call_count;
        }
        let session_id = self.session_id.clone();
        let messages: Vec<_> = self
            .messages
            .iter()
            .filter(|m| !hq_core::types::is_context_meter_message(m))
            .cloned()
            .collect();
        let db = self.telemetry_db.clone();
        // Taken now: anything the turn read from outside is already in the transcript.
        let tainted = self.taint.as_ref().is_none_or(|t| t.is_tainted());
        tokio::spawn(async move {
            let run = crate::skill_review::run(
                &vault_path,
                &session_id,
                &messages,
                db.as_deref(),
                full,
                tainted,
            );
            match run.await {
                Ok(applied) => {
                    for a in applied {
                        tracing::info!(skill = %a.name, change = ?a.change, held = a.held, "skill review made a change");
                    }
                }
                Err(e) => tracing::warn!(%e, "skill review skipped"),
            }
        });
    }

    /// Score this session's skill loads by how it ended; a later review verdict overrides it.
    pub(super) fn record_skill_outcome(&self, result: &Result<SessionResult>) {
        let (Some(db), Ok(result)) = (self.telemetry_db.clone(), result) else {
            return;
        };
        let Some(score) = crate::skill_review::outcome_score(result) else {
            return;
        };
        let session_id = self.session_id.clone();
        tokio::spawn(async move {
            let source = crate::skill_review::OUTCOME_SOURCE_SESSION;
            let updated = db.with_conn(|c| {
                hq_db::skill_invocations::update_outcome_by_session(c, &session_id, score, source)
            });
            if let Err(e) = updated {
                tracing::warn!(%e, "failed to record skill outcome");
            }
        });
    }

    /// What goes in this message's note about skills: the bodies of the ones it auto-loads
    /// (once per session) and a line naming the others that fit it.
    ///
    /// Both stay out of the system prompt. It is the cached prefix, and text that depends on
    /// the message would make the model read everything after it again on the next one.
    pub(super) fn skill_note(&mut self, instruction: &str) -> Option<String> {
        let index = self.skill_index.clone()?;
        if instruction.trim().is_empty() {
            return None;
        }
        let loaded = self.auto_load_matching_skills(&index, instruction);
        // A report a helper sent is not an ask: naming skills after its words only adds noise.
        let typed = self.taint.as_ref().is_none_or(|t| t.owner_started());
        let fitting = typed
            .then(|| index.suggestion_line(instruction, &self.skills_in_play))
            .flatten();
        let parts: Vec<String> = [loaded, fitting].into_iter().flatten().collect();
        (!parts.is_empty()).then(|| parts.join("\n"))
    }

    /// Auto-load skills whose hints match this instruction, once per session.
    ///
    /// Skill matching needs the user's instruction, which does not exist when
    /// `SessionBuilder` assembles the prompt, so it runs here.
    fn auto_load_matching_skills(
        &mut self,
        index: &hq_tools::skills::SkillHintIndex,
        instruction: &str,
    ) -> Option<String> {
        if self.skills_enriched {
            return None;
        }
        self.skills_enriched = true;

        let (content, loaded) = index.matched_content(instruction, Some(self.max_skill_tokens));
        if loaded.is_empty() {
            return None;
        }
        tracing::debug!(skills = ?loaded, "auto-loaded skills for this session");
        self.skills_in_play.extend(loaded.iter().cloned());

        // Record the auto-loads. Only explicit `load_skill` calls were ever
        // logged, so `skill_invocations` could not answer which skills were
        // actually earning their place in the catalog.
        if let Some(db) = self.telemetry_db.clone() {
            let session_id = self.session_id.clone();
            let skills_dir = self.vault_path.as_deref().map(hq_core::skills_dir);
            let leases = self
                .held_leases
                .lock()
                .map(|l| l.clone())
                .unwrap_or_default();
            tokio::spawn(async move {
                // The task is the one the session's live leases agree on; with none, it is unknown.
                let task_id = hq_tools::provenance::task_for_leases(&db, &leases);
                for name in &loaded {
                    let result = match &skills_dir {
                        Some(dir) => hq_tools::skills::log_skill_load(
                            &db,
                            dir,
                            name,
                            &session_id,
                            hq_db::skill_invocations::InvocationTrigger::AutoLoad,
                            task_id.as_deref(),
                        ),
                        None => db.with_conn(|conn| {
                            hq_db::skill_invocations::log_invocation(
                                conn,
                                name,
                                &session_id,
                                hq_db::skill_invocations::InvocationTrigger::AutoLoad,
                            )
                        }),
                    };
                    if let Err(e) = result {
                        tracing::warn!(%e, skill = %name, "failed to log skill auto-load");
                    }
                }
            });
        }
        Some(content)
    }
}
