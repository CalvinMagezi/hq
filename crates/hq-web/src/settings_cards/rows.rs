//! Building blocks the cards share: rows read from the config file or the owner's preferences,
//! and the one-line summary a change collapses to.

use hq_core::settings_cards::{Choice, Control, Row};
use hq_tools::config_edit;
use serde_json::{Value, json};

/// A switch row.
pub(super) fn switch(key: &str, label: &str, detail: Option<String>, on: bool) -> Row {
    Row {
        key: key.into(),
        label: label.into(),
        detail,
        control: Control::Switch,
        value: json!(on),
    }
}

/// A row that picks one of a few named values.
pub(super) fn choice(
    key: &str,
    label: &str,
    detail: Option<String>,
    options: &[(&str, &str)],
    value: &str,
) -> Row {
    Row {
        key: key.into(),
        label: label.into(),
        detail,
        control: Control::Choice {
            options: options
                .iter()
                .map(|(v, l)| Choice {
                    value: (*v).into(),
                    label: (*l).into(),
                })
                .collect(),
        },
        value: json!(value),
    }
}

/// A whole number the owner moves up and down.
pub(super) fn stepper(
    key: &str,
    label: &str,
    detail: Option<String>,
    (min, max, step): (i64, i64, i64),
    unit: &str,
    value: i64,
) -> Row {
    Row {
        key: key.into(),
        label: label.into(),
        detail,
        control: Control::Stepper {
            min,
            max,
            step,
            unit: unit.into(),
        },
        value: json!(value),
    }
}

/// What a `config_edit` key does, as a sentence for under a label.
pub(super) fn what_of(path: &str) -> Option<String> {
    let what = config_edit::key(path)?.what;
    let mut chars = what.chars();
    let first = chars.next()?.to_uppercase().collect::<String>();
    Some(format!("{first}{}.", chars.as_str()))
}

/// The row with words for the owner under its label. The key's own line in `config_edit` is written
/// for the model that changes settings, and says how a thing works rather than what it does for them.
pub(super) fn said(row: Option<Row>, words: &str) -> Option<Row> {
    row.map(|r| Row {
        detail: Some(words.into()),
        ..r
    })
}

/// A listed config key as a switch row. A key that is not listed or not a bool is left out, so a
/// card can never offer a setting the chat tool may not change.
pub(super) fn config_switch(path: &str, label: &str) -> Option<Row> {
    let key = config_edit::key(path)?;
    matches!(key.ty, config_edit::Ty::Bool).then(|| {
        switch(
            path,
            label,
            what_of(path),
            config_edit::read_key(key).as_bool().unwrap_or(false),
        )
    })
}

/// A listed config key that takes one of a few words, as a choice row.
pub(super) fn config_choice(path: &str, label: &str, labels: &[(&str, &str)]) -> Option<Row> {
    let key = config_edit::key(path)?;
    let config_edit::Ty::Choice(allowed) = key.ty else {
        return None;
    };
    // Only words the key accepts, so a label table cannot offer one it would refuse.
    let options: Vec<(&str, &str)> = labels
        .iter()
        .copied()
        .filter(|(v, _)| allowed.contains(v))
        .collect();
    let now = config_edit::read_key(key);
    Some(choice(
        path,
        label,
        what_of(path),
        &options,
        now.as_str().unwrap_or_default(),
    ))
}

/// A listed whole-number config key as a stepper row.
pub(super) fn config_stepper(path: &str, label: &str, step: i64, unit: &str) -> Option<Row> {
    let key = config_edit::key(path)?;
    let config_edit::Ty::Int(min, max) = key.ty else {
        return None;
    };
    let now = config_edit::read_key(key).as_i64().unwrap_or(min);
    Some(stepper(
        path,
        label,
        what_of(path),
        (min, max, step),
        unit,
        now,
    ))
}

/// The one line a change collapses to: "Daily brief on", "Memory recall: Only what fits".
pub(super) fn summary(row: &Row, value: &Value) -> String {
    match &row.control {
        Control::Switch => format!(
            "{} {}",
            row.label,
            if value.as_bool() == Some(true) {
                "on"
            } else {
                "off"
            }
        ),
        Control::Choice { options } => {
            let shown = value
                .as_str()
                .and_then(|v| options.iter().find(|o| o.value == v))
                .map_or_else(|| value.to_string(), |o| o.label.clone());
            format!("{}: {shown}", row.label)
        }
        Control::Stepper { unit, .. } => format!("{}: {value} {unit}", row.label),
    }
}
