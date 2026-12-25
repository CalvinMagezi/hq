//! `settings_show`: HQ puts a settings card under its reply (`docs/SETTINGS_CARDS.md`).
//!
//! The tool writes nothing and reads nothing private. It names a card by id; the id is checked
//! against `hq_core::settings_cards::Card`, so the model cannot ask for anything the server did
//! not define. The web layer sees the result on `ToolEnd` and saves the id as
//! `meta.settings_cards` on the reply ([`cards_in_result`]); the app then asks the server for the
//! card's rows and current value, and a tap on the card is what changes the setting.
//!
//! With no `setting` it answers "what can I change?": the list of cards, in a few words each.
//!
//! The tool is on the owner's own typed turn only (`hq_core::self_management`): an automated,
//! helper, outside or guest turn does not have it, so none of them can put a card in the chat.

use anyhow::Result;
use async_trait::async_trait;
use hq_core::settings_cards::{Card, MAX_PER_REPLY};
use serde_json::{Value, json};

use hq_tool_api::registry::HqTool;

pub const TOOL: &str = "settings_show";

pub fn create_settings_show_tools() -> Vec<Box<dyn HqTool>> {
    vec![Box::new(SettingsShowTool)]
}

pub struct SettingsShowTool;

/// The list for "what can I change?".
fn list() -> Value {
    let settings: Vec<Value> = Card::ALL
        .iter()
        .map(|c| json!({ "setting": c.id(), "what": c.what() }))
        .collect();
    json!({
        "settings": settings,
        "note": "Call settings_show with one of these to put its card under your reply. Keys, \
                 tokens and anything that widens what HQ may do are in Settings, not here.",
    })
}

#[async_trait]
impl HqTool for SettingsShowTool {
    fn name(&self) -> &str {
        TOOL
    }

    fn description(&self) -> &str {
        "Show a settings card under your reply so the owner can change a setting with a tap. \
         Changes nothing itself. Omit `setting` to list what has a card."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "setting": {
                    "type": "string",
                    "enum": Card::ALL.iter().map(|c| c.id()).collect::<Vec<_>>(),
                    "description": "The card to show. Omit to list them."
                }
            }
        })
    }

    fn checks_arguments(&self) -> bool {
        true
    }

    fn category(&self) -> &str {
        "config"
    }

    fn search_hint(&self) -> Option<&str> {
        Some("show a settings card to change a setting; what can I change")
    }

    fn is_read_only(&self) -> bool {
        true
    }

    fn requires_live_user_turn(&self) -> bool {
        true
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let Some(asked) = args.get("setting").and_then(Value::as_str) else {
            return Ok(list());
        };
        match Card::from_id(asked) {
            Some(card) => Ok(json!({
                "settings_card": card.id(),
                "note": "The card is under your reply with its current value. Say in one short \
                         line what it changes; do not list its options.",
            })),
            None => Ok(json!({
                "error": "there is no card for that. Call settings_show with no setting to see the list",
            })),
        }
    }
}

/// The card ids one `settings_show` result asks for, checked against the known cards. Only this
/// tool's own result counts, plus `pdf_sign` asking for the signature pad, and at most
/// [`MAX_PER_REPLY`] are kept across the reply (`already` is how many the reply has).
pub fn cards_in_result(tool: &str, result: &str, already: &[String]) -> Option<String> {
    let signing = tool == crate::pdf_form::SIGN_TOOL;
    if (tool != TOOL && !signing) || already.len() >= MAX_PER_REPLY {
        return None;
    }
    let value: Value = serde_json::from_str(result).ok()?;
    let id = value.get("settings_card")?.as_str()?;
    let card = Card::from_id(id)?;
    if signing && card != Card::Signature {
        return None;
    }
    (!already.iter().any(|a| a == card.id())).then(|| card.id().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn with_no_setting_it_lists_every_card() {
        let out = SettingsShowTool.execute(json!({})).await.unwrap();
        let listed: Vec<&str> = out["settings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["setting"].as_str().unwrap())
            .collect();
        let all: Vec<&str> = Card::ALL.iter().map(|c| c.id()).collect();
        assert_eq!(listed, all);
    }

    #[tokio::test]
    async fn a_known_card_is_named_and_an_unknown_one_is_refused() {
        let out = SettingsShowTool
            .execute(json!({"setting": "model"}))
            .await
            .unwrap();
        assert_eq!(out["settings_card"], "model");
        let out = SettingsShowTool
            .execute(json!({"setting": "provider_keys"}))
            .await
            .unwrap();
        assert!(out.get("settings_card").is_none());
        assert!(out["error"].as_str().unwrap().contains("no card"));
    }

    #[tokio::test]
    async fn the_tool_changes_nothing_and_takes_no_value() {
        let t = SettingsShowTool;
        assert!(t.is_read_only());
        let props = t.parameters()["properties"].clone();
        assert_eq!(props.as_object().unwrap().len(), 1, "only the card's id");
    }

    #[test]
    fn only_this_tools_result_makes_a_card() {
        let result = json!({"settings_card": "model"}).to_string();
        assert_eq!(
            cards_in_result(TOOL, &result, &[]),
            Some("model".to_string())
        );
        // A page or another tool that happens to print the same words is not this tool.
        assert_eq!(cards_in_result("web_fetch", &result, &[]), None);
        assert_eq!(cards_in_result("history_restore", &result, &[]), None);
        // Signing may ask for the signature pad and nothing else.
        assert_eq!(cards_in_result("pdf_sign", &result, &[]), None);
        let pad = json!({"settings_card": "signature"}).to_string();
        assert_eq!(
            cards_in_result("pdf_sign", &pad, &[]),
            Some("signature".to_string())
        );
    }

    #[test]
    fn an_unknown_id_a_repeat_and_a_crowd_are_dropped() {
        let unknown = json!({"settings_card": "provider_keys"}).to_string();
        assert_eq!(cards_in_result(TOOL, &unknown, &[]), None);
        let model = json!({"settings_card": "model"}).to_string();
        assert_eq!(cards_in_result(TOOL, &model, &["model".to_string()]), None);
        let full: Vec<String> = (0..MAX_PER_REPLY).map(|i| format!("x{i}")).collect();
        assert_eq!(cards_in_result(TOOL, &model, &full), None);
        assert_eq!(cards_in_result(TOOL, "not json", &[]), None);
        assert_eq!(cards_in_result(TOOL, &json!({}).to_string(), &[]), None);
    }
}
