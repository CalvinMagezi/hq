//! `hq config <key> <value>`: one top-level setting changed in the file as text, so its comments and
//! order stay.

use std::path::Path;

use anyhow::{Result, bail};
use serde_yaml::Value;

use super::{HqConfig, known_top_level_keys, safe_write};

impl HqConfig {
    /// Sets one top-level setting in the config file, which is made if it is not there yet. Refuses a
    /// name HQ does not know and a group of settings, and leaves a file alone that would not load.
    pub fn set_key(key: &str, value: &str) -> Result<()> {
        let path = Self::config_file_path();
        let default = top_level_default(key, &path)?;
        let (text, _held) = safe_write::open_for_edit(&path)?;
        let quoted = serde_json::to_string(value)?;
        // Text is always quoted. A number or a switch has to stay bare to load as one.
        let written = match default {
            Value::Bool(_) | Value::Number(_) => value.trim(),
            _ => &quoted,
        };
        safe_write::write_config_text(&path, &with_top_level(&text, key, written))
    }

    /// Whether HQ has a top-level setting called `key`; the error says what to do instead.
    pub fn check_key(key: &str) -> Result<()> {
        top_level_default(key, &Self::config_file_path()).map(|_| ())
    }
}

fn top_level_default(key: &str, path: &Path) -> Result<Value> {
    let Some(known) = known_top_level_keys() else {
        bail!("HQ could not list its own settings");
    };
    match known.get(key) {
        Some(Value::Mapping(_) | Value::Sequence(_) | Value::Tagged(_)) => bail!(
            "`{key}` is a group of settings. Change it in {}",
            path.display()
        ),
        Some(default) => Ok(default.clone()),
        None => {
            let name = key.rsplit('.').next().unwrap_or(key);
            let inside: Vec<String> = known
                .iter()
                .filter(|(_, group)| group.get(name).is_some())
                .filter_map(|(group, _)| Some(format!("`{}.{name}`", group.as_str()?)))
                .collect();
            if inside.is_empty() {
                bail!("HQ has no setting called `{key}`. `hq config` shows the main ones")
            }
            bail!(
                "HQ has no setting called `{key}` that can be set from here. Change {} in {}",
                inside.join(" or "),
                path.display()
            )
        }
    }
}

/// `text` with the line of the top-level `key` replaced, or added at the end. A setting of the same
/// name inside a group is indented, so it is never the one found.
fn with_top_level(text: &str, key: &str, value: &str) -> String {
    let is_it = |line: &str| {
        line.strip_prefix(key)
            .and_then(|rest| rest.strip_prefix(':'))
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
    };
    let new_line = format!("{key}: {value}\n");
    let mut out = String::with_capacity(text.len() + new_line.len());
    let mut done = false;
    for line in text.split_inclusive('\n') {
        if is_it(line) && !done {
            out.push_str(&new_line);
            done = true;
        } else {
            out.push_str(line);
        }
    }
    if !done {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&new_line);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_top_level_line_changes() {
        let text = "agent:\n  name: Ada\n  ws_port: 1\nws_port: 5678 # mine\n";
        assert_eq!(
            with_top_level(text, "ws_port", "5700"),
            "agent:\n  name: Ada\n  ws_port: 1\nws_port: 5700\n"
        );
        assert_eq!(
            with_top_level("default_model: old", "model", "\"new\""),
            "default_model: old\nmodel: \"new\"\n",
            "the end of another name is not this one"
        );
        assert_eq!(with_top_level("", "ws_port", "1"), "ws_port: 1\n");
        assert_eq!(
            with_top_level("# ws_port: 1\na: 1", "ws_port", "2"),
            "# ws_port: 1\na: 1\nws_port: 2\n",
            "a comment is not the setting"
        );
    }

    #[test]
    fn a_name_hq_does_not_know_is_refused_with_the_way_to_the_right_one() {
        let at = Path::new("/etc/hq.yaml");
        let said = |key: &str| top_level_default(key, at).unwrap_err().to_string();
        assert!(said("show").contains("no setting called `show`"));
        assert!(said("discord_enabled").contains("`relay.discord_enabled` in /etc/hq.yaml"));
        assert!(said("relay").contains("group of settings"));
        assert!(top_level_default("ws_port", at).is_ok());
        assert!(top_level_default("openrouter_api_key", at).is_ok());
    }
}
