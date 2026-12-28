//! Promote a declared backend to primary in `~/.hq/config.yaml`. Shared by the relay `model`
//! command and the agent's `model_switch` tool.

use super::HqConfig;

/// Result of resolving a user-typed `/model <name>` argument against the
/// configured backend chain.
pub enum ModelResolution {
    /// `name` matched a backend's `name` or its declared `model` string —
    /// promote that backend to primary.
    Backend(String),
    /// Nothing in the chain matched; carries the trimmed input for the reply.
    NoMatch(String),
}

/// Resolve a `/model <name>` argument against the configured backend chain,
/// matching either a backend's `name` (e.g. `deepseek`) or its declared
/// `model` string (e.g. `deepseek-v4-flash`), case-insensitively.
pub fn resolve_model_arg(backends: &super::BackendsConfig, name: &str) -> ModelResolution {
    let needle = name.trim().to_lowercase();
    // An entry that is switched on wins over a switched off one naming the same model.
    let enabled = backends.backends.iter().filter(|e| e.enabled);
    for entry in enabled.chain(backends.backends.iter().filter(|e| !e.enabled)) {
        let name_match = entry.name.to_lowercase() == needle;
        let model_match = entry
            .model
            .as_deref()
            .map(|m| m.to_lowercase() == needle)
            .unwrap_or(false);
        if name_match || model_match {
            return ModelResolution::Backend(entry.name.clone());
        }
    }
    ModelResolution::NoMatch(name.trim().to_string())
}

/// The config text with `primary:` set to `name` and the chain's `fallbacks:` replaced by
/// `fallbacks`, every other line as it was. The result is parsed back and must name `name` as the
/// primary and list exactly `fallbacks`, so a pick can never leave a file HQ cannot load.
///
/// A list may sit at the key's own indent (`serde_yaml` writes it that way) or deeper; both are
/// replaced whole, since a stray old item left behind makes the file unreadable.
fn rewrite_primary(content: &str, name: &str, fallbacks: &[String]) -> anyhow::Result<String> {
    let mut lines: Vec<String> = content.lines().map(|l| l.to_string()).collect();
    let mut replaced_primary = false;
    let mut fallback_start: Option<usize> = None;
    let mut fallback_end = 0usize;

    for i in 0..lines.len() {
        let line = lines[i].clone();
        let t = line.trim_start();
        let indent = line.len() - t.len();
        if t.starts_with("primary:") && indent == 2 {
            lines[i] = format!("{}primary: {}", " ".repeat(indent), name);
            replaced_primary = true;
        } else if t.starts_with("fallbacks:") && indent == 2 {
            fallback_start = Some(i);
            // Consume the existing `- item` lines, at the key's indent or deeper.
            let mut j = i + 1;
            while j < lines.len() {
                let lt = lines[j].trim_start();
                let lindent = lines[j].len() - lt.len();
                if lindent >= indent && lt.starts_with("- ") {
                    j += 1;
                } else {
                    break;
                }
            }
            fallback_end = j;
        }
    }

    if !replaced_primary {
        anyhow::bail!("could not locate `primary:` line");
    }

    if let Some(start) = fallback_start {
        let indent = lines[start].len() - lines[start].trim_start().len();
        let mut replacement = vec![format!("{}fallbacks:", " ".repeat(indent))];
        if fallbacks.is_empty() {
            replacement[0].push_str(" []");
        }
        for f in fallbacks {
            replacement.push(format!("{}- {}", " ".repeat(indent + 2), f));
        }
        lines.splice(start..fallback_end, replacement);
    }

    let updated = lines.join("\n") + "\n";
    let parsed: serde_yaml::Value = serde_yaml::from_str(&updated)
        .map_err(|e| anyhow::anyhow!("the edited config would not parse: {e}"))?;
    let chain = &parsed["backends"];
    let listed: Vec<&str> = chain["fallbacks"]
        .as_sequence()
        .map(|items| items.iter().filter_map(|i| i.as_str()).collect())
        .unwrap_or_default();
    let fallbacks_ok = fallback_start.is_none()
        || listed == fallbacks.iter().map(String::as_str).collect::<Vec<_>>();
    if chain["primary"].as_str() != Some(name) || !fallbacks_ok {
        anyhow::bail!(
            "the edited config does not name the new primary and fallbacks; nothing was written"
        );
    }
    Ok(updated)
}

/// Promote a declared backend to primary in `~/.hq/config.yaml`, moving the
/// old primary into the fallbacks (order otherwise preserved), and realign
/// `default_model` to the new primary's model so legacy paths don't drift.
///
/// Line-based, not serde: `HqConfig::save` rewrites the whole file and strips
/// comments, so we surgically replace only the two touched lines.
///
/// Returns `(new_primary_model, default_model_realigned)` on success.
pub fn set_primary_backend(name: &str) -> anyhow::Result<(Option<String>, bool)> {
    let path = HqConfig::config_file_path();
    let (content, held) = super::safe_write::open_for_edit(&path)?;
    let config = HqConfig::load()?;

    // Validate the target exists and is enabled before touching the file.
    let entry = config
        .backends
        .backend(name)
        .ok_or_else(|| anyhow::anyhow!("no backend named '{name}' in the chain"))?;
    if !entry.enabled {
        anyhow::bail!("backend '{name}' is disabled in config");
    }
    let new_model = entry.model.clone();

    // New fallbacks: old primary + remaining fallbacks, minus the promoted one.
    let mut fallbacks: Vec<String> = std::iter::once(config.backends.primary.clone())
        .chain(config.backends.fallbacks.iter().cloned())
        // A config that never named a primary (a fresh web setup) has nothing to demote.
        .filter(|n| n != name && !n.trim().is_empty())
        .collect();
    fallbacks.dedup();

    let updated = rewrite_primary(&content, name, &fallbacks)
        .map_err(|e| anyhow::anyhow!("{e} in {}", path.display()))?;
    // Keep the file a copy of what it was, so a pick that goes wrong can be undone by hand.
    crate::fs_private::write_private(&path.with_extension("yaml.bak-model-switch"), &content)?;
    super::safe_write::write_config_text(&path, &updated)?;
    drop(held);

    // Realign default_model so non-chain paths (status, legacy provider
    // construction, tool presets) resolve to the same model the chain runs.
    let mut realigned = false;
    if let Some(ref m) = new_model {
        HqConfig::set_key("default_model", m)?;
        realigned = true;
    }

    Ok((new_model, realigned))
}

fn indent_of(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

/// The indent of the list items under the key at `key`, when the list has any: the first
/// meaningful line after the key must be an item at the key's indent or deeper.
fn first_item_indent(lines: &[&str], key: usize) -> Option<usize> {
    let line = lines[(key + 1)..]
        .iter()
        .find(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))?;
    (line.trim_start().starts_with("- ") && indent_of(line) >= indent_of(lines[key]))
        .then(|| indent_of(line))
}

/// Add `entry` to the `backends.backends` list of a config file's text, matching the list's own
/// indentation and leaving everything else, comments included, untouched. An empty list, which
/// is how a config written by web setup starts (`backends: []`), becomes a block list.
pub fn insert_backend(content: &str, entry: &super::BackendEntry) -> anyhow::Result<String> {
    let lines: Vec<&str> = content.lines().collect();
    let top = lines
        .iter()
        .position(|l| l.starts_with("backends:"))
        .ok_or_else(|| anyhow::anyhow!("no top-level `backends:` section in the config"))?;
    let list_key = (top + 1..lines.len())
        .find(|&i| indent_of(lines[i]) == 2 && lines[i].trim_start().starts_with("backends:"))
        .ok_or_else(|| anyhow::anyhow!("no `backends:` list inside the backends section"))?;
    let after_key = lines[list_key].trim_start()["backends:".len()..]
        .split('#')
        .next()
        .unwrap_or("")
        .trim();
    let empty = match after_key {
        "[]" => true,
        "" => first_item_indent(&lines, list_key).is_none(),
        _ => anyhow::bail!(
            "the backends list is written on one line; edit it by hand to add a model"
        ),
    };
    let dash_indent = if empty {
        indent_of(lines[list_key]) + 2
    } else {
        first_item_indent(&lines, list_key).expect("a non-empty list has an item")
    };
    let mut last = list_key;
    if !empty {
        for (i, line) in lines.iter().enumerate().skip(list_key + 1) {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            let indent = indent_of(line);
            let belongs = indent > dash_indent
                || (indent == dash_indent && line.trim_start().starts_with("- "));
            if !belongs {
                break;
            }
            last = i;
        }
    }
    let body = serde_yaml::to_string(entry)?;
    let pad = " ".repeat(dash_indent);
    let mut block = Vec::new();
    for (n, field) in body.lines().enumerate() {
        block.push(if n == 0 {
            format!("{pad}- {field}")
        } else {
            format!("{pad}  {field}")
        });
    }
    let mut out: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
    if empty {
        out[list_key] = format!("{}backends:", " ".repeat(indent_of(lines[list_key])));
    }
    out.splice(last + 1..last + 1, block);
    Ok(out.join("\n") + "\n")
}

/// Declare a new backend in `~/.hq/config.yaml`. The result is parsed back to confirm the entry
/// is there before the file is replaced, and the previous file is kept next to it.
pub fn declare_backend(entry: &super::BackendEntry) -> anyhow::Result<()> {
    declare_backend_at(&HqConfig::config_file_path(), entry)
}

/// Declare a new backend in the config file at `path`.
pub fn declare_backend_at(
    path: &std::path::Path,
    entry: &super::BackendEntry,
) -> anyhow::Result<()> {
    let (content, _held) = super::safe_write::open_for_edit(path)?;
    let updated = insert_backend(&content, entry)?;
    let parsed: serde_yaml::Value = serde_yaml::from_str(&updated)
        .map_err(|e| anyhow::anyhow!("the edited config would not parse: {e}"))?;
    let present = parsed["backends"]["backends"]
        .as_sequence()
        .is_some_and(|items| {
            items
                .iter()
                .any(|i| i["name"].as_str() == Some(entry.name.as_str()))
        });
    if !present {
        anyhow::bail!("the new backend did not land in the config; nothing was written");
    }
    let backup = path.with_extension("yaml.bak-model-switch");
    crate::fs_private::write_private(&backup, &content)?;
    super::safe_write::write_config_text(path, &updated)?;
    Ok(())
}

/// The config text with `backends.background` set to `name` (empty clears it) and
/// `backends.background_scope` set to `scope`, every other line as it was. The result is parsed
/// back and must carry exactly those values, so a change can never leave a file HQ cannot load.
fn rewrite_background(
    content: &str,
    name: &str,
    scope: &super::BackgroundScope,
) -> anyhow::Result<String> {
    let lines: Vec<&str> = content.lines().collect();
    let top = lines
        .iter()
        .position(|l| l.starts_with("backends:"))
        .ok_or_else(|| anyhow::anyhow!("the config has no `backends:` section"))?;
    let end = lines[top + 1..]
        .iter()
        .position(|l| !l.trim().is_empty() && indent_of(l) == 0)
        .map_or(lines.len(), |n| top + 1 + n);
    // Whole lines of the keys being replaced, at the section's own indent (2), with the nested
    // lines of `background_scope` going with it.
    let mut out: Vec<String> = Vec::with_capacity(lines.len() + 5);
    let mut skipping_scope = false;
    let mut anchor = None;
    for (i, line) in lines.iter().enumerate() {
        let inside = i > top && i < end;
        let key_line = inside && indent_of(line) == 2;
        if skipping_scope && inside && (line.trim().is_empty() || indent_of(line) > 2) {
            continue;
        }
        skipping_scope = false;
        if key_line && line.trim_start().starts_with("background_scope:") {
            skipping_scope = true;
            continue;
        }
        if key_line && line.trim_start().starts_with("background:") {
            continue;
        }
        out.push((*line).to_string());
        if key_line && line.trim_start().starts_with("primary:") {
            anchor = Some(out.len());
        }
    }
    let at = anchor.unwrap_or(top + 1);
    let block = [
        format!("  background: \"{name}\""),
        "  background_scope:".to_string(),
        format!("    compaction: {}", scope.compaction),
        format!("    background: {}", scope.background),
        format!("    chat_auto: {}", scope.chat_auto),
    ];
    out.splice(at..at, block);
    let updated = out.join("\n") + "\n";
    let parsed: serde_yaml::Value = serde_yaml::from_str(&updated)
        .map_err(|e| anyhow::anyhow!("the edited config would not parse: {e}"))?;
    let b = &parsed["backends"];
    let landed = b["background"].as_str() == Some(name)
        && b["background_scope"]["compaction"].as_bool() == Some(scope.compaction)
        && b["background_scope"]["background"].as_bool() == Some(scope.background)
        && b["background_scope"]["chat_auto"].as_bool() == Some(scope.chat_auto);
    if !landed {
        anyhow::bail!("the background setting did not land in the config; nothing was written");
    }
    Ok(updated)
}

/// Set the backend that takes background work, and what it takes, in `~/.hq/config.yaml`. An empty
/// `name` turns the split off. The backend must be declared and enabled.
pub fn set_background_backend(name: &str, scope: &super::BackgroundScope) -> anyhow::Result<()> {
    set_background_backend_at(&HqConfig::config_file_path(), name, scope)
}

pub fn set_background_backend_at(
    path: &std::path::Path,
    name: &str,
    scope: &super::BackgroundScope,
) -> anyhow::Result<()> {
    let (content, _held) = super::safe_write::open_for_edit(path)?;
    if !name.is_empty() {
        let config = HqConfig::load_from_path(path)?;
        match config.backends.backend(name) {
            Some(e) if e.enabled => {}
            Some(_) => anyhow::bail!("backend '{name}' is disabled in config"),
            None => anyhow::bail!("no backend named '{name}' in the chain"),
        }
    }
    let updated = rewrite_background(&content, name, scope)?;
    crate::fs_private::write_private(&path.with_extension("yaml.bak-model-switch"), &content)?;
    super::safe_write::write_config_text(path, &updated)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::{BackendEntry, BackendKind, WireApi};
    use super::*;

    const CONFIG: &str = "default_model: x\nbackends:\n  version: 1\n  primary: copilot\n  fallbacks:\n    - luna\n  backends:\n  - name: copilot\n    kind: github-copilot-api\n    model: claude-sonnet-5\n    enabled: true\n  # keep this comment\n  - name: luna\n    kind: openai-compatible\n    endpoint: https://api.githubcopilot.com\n    wire: responses\n    model: gpt-6-luna\n    enabled: true\nrelay:\n  model: null\n";

    fn entry() -> BackendEntry {
        BackendEntry {
            name: "gpt-6-astra".into(),
            kind: BackendKind::OpenaiCompatible,
            endpoint: Some("https://api.githubcopilot.com".into()),
            credential_env: None,
            model: Some("gpt-6-astra".into()),
            effort: None,
            wire: WireApi::Responses,
            enabled: true,
            unix_socket: None,
            prompted_tools: false,
        }
    }

    #[test]
    fn the_background_setting_is_written_replaced_and_cleared_without_touching_the_rest() {
        let scope = super::super::BackgroundScope::default();
        let once = rewrite_background(CONFIG, "luna", &scope).unwrap();
        assert!(once.contains("# keep this comment") && once.contains("relay:\n  model: null"));
        let cfg: super::super::BackendsConfig = serde_yaml::from_value(
            serde_yaml::from_str::<serde_yaml::Value>(&once).unwrap()["backends"].clone(),
        )
        .unwrap();
        assert_eq!(
            (cfg.background.as_str(), cfg.primary.as_str()),
            ("luna", "copilot")
        );
        assert!(cfg.background_scope.compaction && !cfg.background_scope.chat_auto);
        let flipped = super::super::BackgroundScope {
            compaction: false,
            background: true,
            chat_auto: true,
        };
        let twice = rewrite_background(&once, "copilot", &flipped).unwrap();
        assert_eq!(
            twice.matches("background:").count(),
            2,
            "one name line, one scope flag: {twice}"
        );
        let cleared = rewrite_background(&twice, "", &scope).unwrap();
        assert!(cleared.contains("background: \"\""));
        assert_eq!(cleared.matches("background_scope:").count(), 1);
    }

    #[test]
    fn a_new_entry_lands_after_the_last_one_and_the_rest_is_untouched() {
        let out = insert_backend(CONFIG, &entry()).unwrap();
        assert!(out.contains("# keep this comment"));
        assert!(out.contains("relay:\n  model: null"));
        let parsed: serde_yaml::Value = serde_yaml::from_str(&out).unwrap();
        let names: Vec<&str> = parsed["backends"]["backends"]
            .as_sequence()
            .unwrap()
            .iter()
            .map(|i| i["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["copilot", "luna", "gpt-6-astra"]);
        assert_eq!(
            parsed["backends"]["backends"][2]["wire"].as_str(),
            Some("responses")
        );
        assert_eq!(parsed["relay"]["model"], serde_yaml::Value::Null);
    }

    fn names(text: &str) -> Vec<String> {
        let parsed: serde_yaml::Value = serde_yaml::from_str(text).unwrap();
        parsed["backends"]["backends"]
            .as_sequence()
            .unwrap()
            .iter()
            .map(|i| i["name"].as_str().unwrap().to_string())
            .collect()
    }

    #[test]
    fn an_empty_list_takes_a_first_entry_even_with_other_lists_after_it() {
        // The shape web setup writes: `backends: []`, and lists in sections further down.
        let text = "default_model: x\nbackends:\n  version: 1\n  primary: ''\n  fallbacks: []\n  backends: [] # none yet\nweb_allowed_origins:\n- https://example.com\n";
        let out = insert_backend(text, &entry()).unwrap();
        assert_eq!(names(&out), ["gpt-6-astra"]);
        assert!(out.contains("web_allowed_origins:\n- https://example.com"));
        // A second entry lands after the first.
        let again = insert_backend(
            &out,
            &BackendEntry {
                name: "two".into(),
                ..entry()
            },
        )
        .unwrap();
        assert_eq!(names(&again), ["gpt-6-astra", "two"]);
    }

    #[test]
    fn a_list_key_with_nothing_under_it_is_filled_not_confused_with_a_later_list() {
        let text = "backends:\n  primary: ''\n  backends:\nother:\n  - a\n";
        let out = insert_backend(text, &entry()).unwrap();
        assert_eq!(names(&out), ["gpt-6-astra"]);
    }

    #[test]
    fn a_list_written_on_one_line_is_refused_not_mangled() {
        let text = "backends:\n  backends: [{name: a, kind: openrouter}]\n";
        assert!(insert_backend(text, &entry()).is_err());
    }

    #[test]
    fn a_config_without_a_backends_list_is_refused() {
        assert!(insert_backend("default_model: x\n", &entry()).is_err());
    }
    /// What `serde_yaml` writes: the list items sit at the key's own indent.
    const SAVED: &str = "default_model: x\nbackends:\n  version: 1\n  primary: copilot\n  fallbacks:\n  - luna\n  - astra\n  backends:\n  - name: copilot\n    kind: github-copilot-api\n";

    #[test]
    fn a_list_written_at_the_keys_own_indent_is_replaced_whole() {
        let out = rewrite_primary(SAVED, "luna", &["copilot".into(), "astra".into()]).unwrap();
        let parsed: serde_yaml::Value = serde_yaml::from_str(&out).unwrap();
        assert_eq!(parsed["backends"]["primary"].as_str(), Some("luna"));
        let listed: Vec<&str> = parsed["backends"]["fallbacks"]
            .as_sequence()
            .unwrap()
            .iter()
            .map(|i| i.as_str().unwrap())
            .collect();
        assert_eq!(listed, ["copilot", "astra"]);
        assert_eq!(
            parsed["backends"]["backends"][0]["name"].as_str(),
            Some("copilot")
        );
    }

    #[test]
    fn a_deeper_list_and_an_empty_list_both_survive_a_pick() {
        let out = rewrite_primary(CONFIG, "luna", &["copilot".into()]).unwrap();
        assert!(out.contains("# keep this comment"));
        let parsed: serde_yaml::Value = serde_yaml::from_str(&out).unwrap();
        assert_eq!(parsed["backends"]["primary"].as_str(), Some("luna"));
        let none = rewrite_primary(
            "backends:\n  primary: a\n  fallbacks: []\n  backends: []\n",
            "b",
            &[],
        )
        .unwrap();
        assert!(serde_yaml::from_str::<serde_yaml::Value>(&none).is_ok());
    }

    #[test]
    fn a_config_with_no_primary_line_is_refused() {
        assert!(rewrite_primary("default_model: x\n", "luna", &[]).is_err());
    }
}
