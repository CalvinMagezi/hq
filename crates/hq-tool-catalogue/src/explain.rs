//! `explain_tool_visibility`: why a tool is or is not where a caller expects it.
//!
//! A debug call for the owner and for a thread chasing "why can't this key call that tool" or "why
//! did my phone not ship that schema". It answers from the same sources the policy code reads: the
//! catalogue (which group builds the tool for which surface) and the traits table.

use std::sync::Arc;

use async_trait::async_trait;
use hq_core::config::{HqConfig, Profile};
use hq_core::self_management::Provenance;
use hq_db::Database;
use hq_tool_api::registry::HqTool;
use hq_tool_api::traits::{self, Trait};
use hq_tools_coding::file_edit::{FileHistory, FileStateCache};
use hq_vault::VaultClient;
use serde_json::{Value, json};

use crate::{ChatTurn, FileState, ToolServices};

/// A group id and the tool's category, when a surface builds the tool.
type Found = Option<(&'static str, String)>;

pub const NAME: &str = "explain_tool_visibility";

pub(crate) struct ExplainTool {
    vault: Arc<VaultClient>,
    db: Arc<Database>,
    config: Option<HqConfig>,
}

impl ExplainTool {
    pub(crate) fn new(
        vault: Arc<VaultClient>,
        db: Arc<Database>,
        config: Option<&HqConfig>,
    ) -> Self {
        Self {
            vault,
            db,
            config: config.cloned(),
        }
    }

    /// The group that builds `tool` on each surface, found by building both surfaces once.
    fn find(&self, tool: &str) -> (Found, Found) {
        let dir = self.vault.vault_path().to_path_buf();
        let mcp = ToolServices::mcp(
            self.vault.clone(),
            self.db.clone(),
            hq_core::skills_dir(&dir),
            dir.join("Agents"),
            self.config.as_ref(),
        );
        let in_mcp = crate::find_tool(&mcp, tool);
        let fallback = HqConfig::default();
        let chat = ToolServices::chat(
            &dir,
            Some(self.db.clone()),
            self.config.as_ref().unwrap_or(&fallback),
            ChatTurn {
                identity: None,
                provenance: Provenance::OwnerTyped,
                allowed: Vec::new(),
            },
            "explain",
            FileState {
                cache: FileStateCache::default(),
                history: FileHistory::default(),
            },
        );
        (in_mcp, crate::find_tool(&chat, tool))
    }
}

#[async_trait]
impl HqTool for ExplainTool {
    fn name(&self) -> &str {
        NAME
    }

    fn description(&self) -> &str {
        "Say why a tool is or is not available to a caller: which group builds it for the MCP server and for the chat, which scoped keys reach it, whether it needs the owner's approval, whether its result taints a session, whether a phone ships its schema, and which kinds of turn it is withheld from. Debug call."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "tool": {"type": "string", "description": "The tool name, old names included."}
            },
            "required": ["tool"]
        })
    }

    fn category(&self) -> &str {
        "system"
    }

    fn is_read_only(&self) -> bool {
        true
    }

    fn checks_arguments(&self) -> bool {
        true
    }

    async fn execute(&self, args: Value) -> anyhow::Result<Value> {
        let asked = args
            .get("tool")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("tool is required"))?
            .to_string();
        let name = hq_tool_api::aliases::canonical(&asked).to_string();
        let traits_of = traits::traits_of(&name);
        let (mcp, chat) = self.find(&name);
        let has = |t: Trait| traits::has(&name, t);
        let keys: Vec<&str> = [
            (Trait::KeyRead, "read"),
            (Trait::KeyPresence, "presence"),
            (Trait::KeyHandoff, "handoff"),
            (Trait::KeyTasks, "tasks"),
            (Trait::KeyNotes, "notes"),
            (Trait::KeyAgent, "agent"),
            (Trait::KeySession, "session (a launched helper)"),
            (
                Trait::KeyDesktopSession,
                "desktop session (an agent in a pane)",
            ),
        ]
        .into_iter()
        .filter(|(t, _)| has(*t))
        .map(|(_, label)| label)
        .collect();
        let approval = if has(Trait::ZoneC) {
            "zone C: the owner's tap, on the owner's own turn only"
        } else if has(Trait::ZoneB) {
            "zone B: the owner's tap"
        } else if has(Trait::ConnectorConfirm) {
            "a connector call waits for the owner's approval"
        } else {
            "none"
        };
        let withheld: Vec<&str> = [
            (Provenance::Automated, "a turn HQ started itself"),
            (Provenance::Ask, "an ask another program made"),
            (Provenance::SubAgent, "a helper's turn"),
        ]
        .into_iter()
        .filter(|(p, _)| hq_core::self_management::is_withheld(&name, *p))
        .map(|(_, label)| label)
        .collect();
        let phone = if !has(Trait::EagerPhone) {
            "deferred: listed by name, loaded with tool_search"
        } else {
            "eager: its schema goes out every turn"
        };
        let mut out = json!({
            "tool": name,
            "asked_as": asked,
            "declared": traits_of.is_some(),
            "category": mcp.as_ref().or(chat.as_ref()).map(|(_, c)| c.clone()),
            "built_for_mcp_by": mcp.as_ref().map(|(g, _)| *g),
            "built_for_chat_by": chat.as_ref().map(|(g, _)| *g),
            "traits": traits_of.map(|t| t.iter().map(Trait::label).collect::<Vec<_>>()),
            "scoped_keys_that_reach_it": keys,
            "owner_approval": approval,
            "result_taints_a_session": has(Trait::UntrustedSource),
            "phone_schema": phone,
            "withheld_from": withheld,
            "dropped_on_a_phone_install": mcp
                .as_ref()
                .or(chat.as_ref())
                .is_some_and(|(_, category)| Profile::Mobile.drops_tool_category(category)),
        });
        if let Some(reason) = hq_tool_api::aliases::retired_reason(&asked) {
            out["retired"] = json!(reason);
        }
        if mcp.is_none() && chat.is_none() {
            out["note"] = json!(
                "no group of the catalogue builds this name on either surface (it may need a \
                 cargo feature or a config switch, or it is not a tool)"
            );
        }
        Ok(out)
    }
}
