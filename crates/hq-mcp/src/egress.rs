//! The folder rules (`egress.rules`) at the gateway: what an outside agent or a helper may not
//! read is refused or cut from the result, and each note it was given or refused is written to the
//! agent ledger (`hq_tools::egress_gate`, `docs/security/EGRESS.md`).

use hq_core::config::{Audience, EgressConfig, agent_audience};
use hq_tools::egress_gate::{self, Screen, Screened, Who, carries_notes};
use serde_json::Value;
use std::path::PathBuf;

use crate::gateway::Caller;

/// The rules as they apply to one call, and what it read under them.
pub(crate) struct Door {
    rules: EgressConfig,
    audience: Audience,
    screened: Screened,
    /// Where notes are read from to see which are private; `None` only in tests of the rules.
    vault: Option<PathBuf>,
}

impl Door {
    pub(crate) fn new(caller: &Caller<'_>) -> Self {
        let mut door = Self::with_rules(egress_gate::current_rules(), caller);
        door.vault = hq_core::config::HqConfig::load_cached()
            .ok()
            .map(|c| c.vault_path.clone());
        door
    }

    fn with_rules(rules: EgressConfig, caller: &Caller<'_>) -> Self {
        // A connector's name is proved by its grant. The others are the client's own word.
        let client = caller
            .connector
            .or_else(|| caller.origin.and_then(|o| o.client.as_deref()))
            .or(caller.client_name);
        Self {
            rules,
            audience: agent_audience(caller.actor.or(caller.principal), client),
            screened: Screened::default(),
            vault: None,
        }
    }

    /// Before a read: `Some` is why it may not run.
    pub(crate) fn refuse(&mut self, read_only: bool, args: &Value) -> Option<String> {
        if !read_only {
            return None;
        }
        let Self {
            rules,
            audience,
            screened,
            ..
        } = self;
        Screen {
            rules,
            audience,
            vault_root: None,
        }
        .refuse_args(args, screened)
    }

    /// After a read: take out of the result what this caller may not see.
    pub(crate) fn screen(&mut self, read_only: bool, args: &Value, result: &mut Value) {
        if !read_only {
            return;
        }
        let Self {
            rules,
            audience,
            screened,
            vault,
        } = self;
        if let Some(vault) = vault {
            screened
                .withheld
                .extend(egress_gate::hold_private(vault, args, result));
        }
        Screen {
            rules,
            audience,
            vault_root: None,
        }
        .value(result, screened);
    }

    /// Write the call's rows, on the connection the rest of its telemetry uses.
    pub(crate) fn record(
        &self,
        conn: &hq_db::Connection,
        who: &Who<'_>,
        category: &str,
    ) -> anyhow::Result<()> {
        egress_gate::record(
            conn,
            who,
            &self.audience,
            &self.screened,
            carries_notes(who.tool, category),
            Some(&egress_gate::recent()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rules() -> EgressConfig {
        EgressConfig {
            rules: vec!["Finances = anthropic".into()],
        }
    }

    fn found() -> Value {
        json!({"results": [
            {"path": "Notebooks/Finances/cash.md", "snippet": "balance"},
            {"path": "Notebooks/Projects/plan.md", "snippet": "ship it"},
        ]})
    }

    #[test]
    fn an_outside_agent_is_held_to_the_folder_rules_by_the_name_it_goes_by() {
        let chatgpt = Caller {
            connector: Some("ChatGPT"),
            ..Caller::default()
        };
        let mut door = Door::with_rules(rules(), &chatgpt);
        assert!(
            door.refuse(true, &json!({"path": "Notebooks/Finances/cash.md"}))
                .is_some()
        );
        let mut result = found();
        door.screen(true, &json!({}), &mut result);
        let text = result.to_string();
        assert!(
            !text.contains("balance") && text.contains("ship it"),
            "{text}"
        );

        let claude = Caller {
            client_name: Some("claude-code"),
            ..Caller::default()
        };
        let mut result = found();
        Door::with_rules(rules(), &claude).screen(true, &json!({}), &mut result);
        assert_eq!(result, found());

        // Nothing says who this is, so it is not on any list.
        let mut result = found();
        Door::with_rules(rules(), &Caller::default()).screen(true, &json!({}), &mut result);
        assert!(!result.to_string().contains("balance"));
    }

    #[test]
    fn each_note_given_or_refused_is_one_ledger_row() {
        let db = hq_db::Database::open_memory().unwrap();
        let caller = Caller {
            connector: Some("ChatGPT"),
            ..Caller::default()
        };
        let mut door = Door::with_rules(rules(), &caller);
        door.screen(true, &json!({}), &mut found());
        let who = Who {
            actor: "pr_test",
            trace_id: "t",
            tool: "vault_search",
        };
        let rows = db
            .with_conn(|c| {
                door.record(c, &who, "vault")?;
                door.record(c, &who, "vault")?;
                hq_db::ledger::egress_since(c, "2000-01-01T00:00:00.000Z")
            })
            .unwrap();
        let seen: Vec<_> = rows
            .iter()
            .map(|r| (r.to.as_str(), r.path.as_str(), r.withheld, r.times))
            .collect();
        assert_eq!(seen.len(), 2, "{seen:?}");
        assert!(
            rows.iter().all(|r| r.to == "openai" && r.times == 1),
            "{seen:?}"
        );
        assert!(
            rows.iter()
                .any(|r| r.withheld && r.path.ends_with("cash.md"))
        );
    }

    #[test]
    fn a_private_note_is_held_back_from_every_outside_read_unless_named() {
        let dir = tempfile::tempdir().unwrap();
        let notes = dir.path().join("Notebooks");
        std::fs::create_dir_all(&notes).unwrap();
        std::fs::write(
            notes.join("costs.md"),
            "---\naudience: private\n---\nlantern costs\n",
        )
        .unwrap();
        let mut door = Door::with_rules(EgressConfig::default(), &Caller::default());
        door.vault = Some(dir.path().to_path_buf());

        let found = json!({"results": [{"path": "Notebooks/costs.md", "snippet": "lantern"}]});
        let mut result = found.clone();
        door.screen(true, &json!({"query": "lantern"}), &mut result);
        assert!(!result.to_string().contains("costs"), "{result}");
        assert_eq!(result["held_back_private"], 1);

        let mut result = found.clone();
        door.screen(true, &json!({"path": "Notebooks/costs.md"}), &mut result);
        assert_eq!(result, found);
    }
}
