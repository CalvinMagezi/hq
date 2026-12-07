//! The model card: which model every chat runs on.
//!
//! The row's value is the primary backend's name, which is the one thing a switch changes
//! (`hq_tools::model_control::switch_primary`, the same path as the picker and the `model`
//! command). The options are a handful of what the picker lists, the active one always first;
//! the full list stays on the Settings page the card links to.

use hq_core::config::HqConfig;
use hq_core::settings_cards::{Applied, Card, CardView, Change, Choice, Control, Row, Undo};
use hq_tools::model_control::{PickerList, load_catalog, picker_list, switch_primary};
use serde_json::{Value, json};

use super::Refusal;
use crate::WsState;

const KEY: &str = "model";
/// Most options on the card. The Settings page has the rest.
const MAX_OPTIONS: usize = 6;
const MAX_NAME: usize = 200;

/// The card from the config and the picker's list. Pure, so its shape is testable.
pub(super) fn build(config: &HqConfig, list: &PickerList) -> CardView {
    // The backend turns run on first: a model a paired computer lends, or the configured primary.
    let lent_now = list
        .chain
        .iter()
        .find(|r| r["lent"].as_bool() == Some(true) && r["active"].as_bool() == Some(true))
        .and_then(|r| r["backend"].as_str());
    let primary = lent_now.map_or_else(|| config.backends.primary.clone(), str::to_string);
    let mut options: Vec<Choice> = Vec::new();
    let mut push = |value: String, label: String| {
        if options.len() < MAX_OPTIONS && !options.iter().any(|o| o.value == value) {
            options.push(Choice { value, label });
        }
    };
    // The active model first, so the card always shows what is in force.
    let lent_row = |r: &&Value| r["lent"].as_bool().unwrap_or(false);
    let row_label = |r: &Value| {
        format!(
            "{} on {}",
            r["model"].as_str().unwrap_or("Local model"),
            r["backend"].as_str().unwrap_or("a paired computer")
        )
    };
    for r in list.chain.iter().filter(lent_row) {
        if r["active"].as_bool().unwrap_or(false)
            && let Some(name) = r["backend"].as_str()
        {
            push(name.to_string(), row_label(r));
        }
    }
    for b in config
        .backends
        .backends
        .iter()
        .filter(|b| b.name == primary)
    {
        push(b.name.clone(), label_of(b.model.as_deref(), &b.name, list));
    }
    // Then the models paired computers lend, and what is already set up: choosing any of them
    // needs nothing declared.
    for r in list.chain.iter().filter(lent_row) {
        if let Some(name) = r["backend"].as_str() {
            push(name.to_string(), row_label(r));
        }
    }
    for b in config.backends.backends.iter().filter(|b| b.enabled) {
        push(b.name.clone(), label_of(b.model.as_deref(), &b.name, list));
    }
    // Then the rest of what Copilot lists, which a pick declares by itself.
    for m in &list.copilot {
        let (Some(id), declared) = (m["id"].as_str(), m["declared"].as_bool().unwrap_or(false))
        else {
            continue;
        };
        if !declared {
            push(id.to_string(), m["name"].as_str().unwrap_or(id).to_string());
        }
    }
    CardView {
        id: Card::Model.id().into(),
        title: Card::Model.title().into(),
        rows: vec![Row {
            key: KEY.into(),
            label: "Model".into(),
            detail: Some(format!("Now: {}", list.active_model)),
            control: Control::Choice { options },
            value: json!(primary),
        }],
        note: list.note.clone(),
        more: Card::Model.more_link().into(),
    }
}

/// A name for a backend: the catalog's name for its model when Copilot lists one, else the model
/// id, else the backend's own name.
fn label_of(model: Option<&str>, backend: &str, list: &PickerList) -> String {
    let Some(model) = model else {
        return backend.to_string();
    };
    list.copilot
        .iter()
        .find(|m| {
            m["id"]
                .as_str()
                .is_some_and(|id| id.eq_ignore_ascii_case(model))
        })
        .and_then(|m| m["name"].as_str())
        .unwrap_or(model)
        .to_string()
}

pub(super) async fn view(_state: &WsState) -> CardView {
    let config = HqConfig::load().unwrap_or_default();
    build(&config, &picker_list(false).await)
}

pub(super) async fn apply(state: &WsState, change: Change) -> Result<Applied, Refusal> {
    if change.key != KEY {
        return Err(Refusal::UnknownRow);
    }
    let Some(name) = change
        .value
        .as_str()
        .map(str::trim)
        .filter(|n| !n.is_empty() && n.len() <= MAX_NAME && !n.chars().any(char::is_control))
    else {
        return Err(Refusal::BadValue("pick a model from the card".into()));
    };
    let config = HqConfig::load().unwrap_or_default();
    let before = match hq_tools::model_control::Lent::of(&config).front {
        Some(lent) => lent.name,
        None => config.backends.primary,
    };
    if let Some(expect) = &change.expect
        && expect.as_str() != Some(before.as_str())
    {
        return Err(Refusal::Changed(Box::new(view(state).await)));
    }
    // The picker's own cached list, so a slow Copilot does not hold a tap.
    let catalog = load_catalog(false).await;
    let models = (!catalog.models.is_empty()).then_some(catalog.models);
    let out = switch_primary(name, models.as_deref())
        .await
        .map_err(|e| Refusal::Failed(e.to_string()))?;
    if out.changed {
        state.announce_change(crate::CHANGE_SETTINGS);
    }
    let card = view(state).await;
    let undo = out.changed.then(|| Undo {
        key: KEY.into(),
        value: Value::String(out.previous_primary.clone()),
        expect: Value::String(out.backend.clone()),
    });
    Ok(Applied {
        summary: format!("Model: {}", out.active_model),
        card,
        undo,
    })
}
