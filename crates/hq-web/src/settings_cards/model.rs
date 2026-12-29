//! The model card: which model every chat runs on.
//!
//! The row's value is the primary backend's name, which is the one thing a switch changes
//! (`hq_tools::model_control::switch_primary`, the same path as the picker and the `model`
//! command). The options are a handful of what the picker lists, the active one always first;
//! the full list stays on the Settings page the card links to.

use hq_core::config::{BackendEntry, BackendKind, HqConfig};
use hq_core::settings_cards::{Applied, Card, CardView, Change, Choice, Control, Row, Undo};
use hq_tools::model_control::{
    PickerList, load_catalog, picker_list, set_background, switch_primary,
};
use serde_json::{Value, json};

use super::Refusal;
use crate::WsState;

const KEY: &str = "model";
const BG_MODEL: &str = "background_model";
const BG_COMPACTION: &str = "background_compaction";
const BG_BACKGROUND: &str = "background_turns";
const BG_CHAT_AUTO: &str = "background_hq_started";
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
        push(b.name.clone(), entry_label(b, list));
    }
    // Then the models paired computers lend, and what is already set up: choosing any of them
    // needs nothing declared.
    for r in list.chain.iter().filter(lent_row) {
        if let Some(name) = r["backend"].as_str() {
            push(name.to_string(), row_label(r));
        }
    }
    for b in config.backends.backends.iter().filter(|b| b.enabled) {
        push(b.name.clone(), entry_label(b, list));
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
    let scope = &config.backends.background_scope;
    let mut background_options = vec![Choice {
        value: String::new(),
        label: "Same as the main model".into(),
    }];
    background_options.extend(options.iter().cloned());
    let background = config.backends.background.trim();
    let split = !background.is_empty();
    let switch = |key: &str, label: &str, detail: &str, on: bool| Row {
        key: key.into(),
        label: label.into(),
        detail: Some(detail.into()),
        control: Control::Switch,
        value: json!(on),
    };
    let mut rows = vec![
        Row {
            key: KEY.into(),
            label: "Model".into(),
            detail: Some(format!("Now: {}", list.active_model)),
            control: Control::Choice { options },
            value: json!(primary),
        },
        Row {
            key: BG_MODEL.into(),
            label: "Background model".into(),
            detail: Some(
                "A cheaper model for work nobody is watching live. The main model stays behind it if it fails."
                    .into(),
            ),
            control: Control::Choice {
                options: background_options,
            },
            value: json!(background),
        },
    ];
    if split {
        rows.push(switch(
            BG_COMPACTION,
            "Summaries of long chats",
            "Compaction of old messages runs on the background model.",
            scope.compaction,
        ));
        rows.push(switch(
            BG_BACKGROUND,
            "Scheduled and memory work",
            "Turns nobody typed run on the background model.",
            scope.background,
        ));
        rows.push(switch(
            BG_CHAT_AUTO,
            "Turns HQ starts itself",
            "Steering coding sessions on its own. Off keeps these on the main model.",
            scope.chat_auto,
        ));
    }
    CardView {
        id: Card::Model.id().into(),
        title: Card::Model.title().into(),
        rows,
        note: list.note.clone(),
        more: Card::Model.more_link().into(),
    }
}

/// A configured backend's label. The ChatGPT plan says so: Copilot can serve the same model.
fn entry_label(b: &BackendEntry, list: &PickerList) -> String {
    let label = label_of(b.model.as_deref(), &b.name, list);
    match b.kind {
        BackendKind::ChatgptPlan => format!("{label} · ChatGPT"),
        _ => label,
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
    let config = HqConfig::load_cached().unwrap_or_default();
    build(&config, &picker_list(false).await)
}

pub(super) async fn apply(state: &WsState, change: Change) -> Result<Applied, Refusal> {
    if matches!(
        change.key.as_str(),
        BG_MODEL | BG_COMPACTION | BG_BACKGROUND | BG_CHAT_AUTO
    ) {
        return apply_background(state, change).await;
    }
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
    let config = HqConfig::load_cached().unwrap_or_default();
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

/// One of the background rows: the model that takes it, or one of the three kinds of work.
async fn apply_background(state: &WsState, change: Change) -> Result<Applied, Refusal> {
    let config = HqConfig::load_cached().unwrap_or_default();
    let current = config.backends.background.trim().to_string();
    let mut scope = config.backends.background_scope.clone();
    let (name, before, summary): (Option<String>, Value, String) = match change.key.as_str() {
        BG_MODEL => {
            let Some(value) = change
                .value
                .as_str()
                .map(str::trim)
                .filter(|n| n.len() <= MAX_NAME && !n.chars().any(char::is_control))
            else {
                return Err(Refusal::BadValue("pick a model from the card".into()));
            };
            (
                Some(value.to_string()),
                json!(current),
                format!(
                    "Background model: {}",
                    if value.is_empty() { "off" } else { value }
                ),
            )
        }
        key => {
            let Some(on) = change.value.as_bool() else {
                return Err(Refusal::BadValue("this row is a switch".into()));
            };
            let slot = match key {
                BG_COMPACTION => &mut scope.compaction,
                BG_BACKGROUND => &mut scope.background,
                _ => &mut scope.chat_auto,
            };
            let was = *slot;
            *slot = on;
            (
                None,
                json!(was),
                format!("{key}: {}", if on { "on" } else { "off" }),
            )
        }
    };
    if let Some(expect) = &change.expect
        && *expect != before
    {
        return Err(Refusal::Changed(Box::new(view(state).await)));
    }
    let catalog = load_catalog(false).await;
    let models = (!catalog.models.is_empty()).then_some(catalog.models);
    let out = set_background(name.as_deref(), Some(scope), models.as_deref())
        .await
        .map_err(|e| Refusal::Failed(e.to_string()))?;
    state.announce_change(crate::CHANGE_SETTINGS);
    let after = match change.key.as_str() {
        BG_MODEL => json!(out.backend),
        BG_COMPACTION => json!(out.scope.compaction),
        BG_BACKGROUND => json!(out.scope.background),
        _ => json!(out.scope.chat_auto),
    };
    Ok(Applied {
        summary,
        card: view(state).await,
        undo: (before != after).then(|| Undo {
            key: change.key.clone(),
            value: before,
            expect: after,
        }),
    })
}
