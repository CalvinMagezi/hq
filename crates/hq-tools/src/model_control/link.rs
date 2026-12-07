//! After a Copilot sign-in: turn the seat into the model HQ answers with. Two halves, so a phone
//! can seal the token between them: [`prepare`] looks at what the seat can use and picks one
//! model (changing nothing), and [`commit`] writes the choice to the config file.

use std::path::Path;

use hq_core::config::{BackendEntry, BackendKind, HqConfig, WireApi};
use hq_llm::copilot_catalog::{CopilotModelInfo, fetch_catalog_for};
use hq_llm::copilot_signin::{Failure, Linked, Reason};

use super::{NeededWire, is_copilot_backend, needed_wire};

/// The credential name every Copilot backend reads. The phone seals the token under it.
pub const TOKEN_ENV: &str = "COPILOT_GITHUB_TOKEN";

/// The model chosen for a seat, waiting to be written.
#[derive(Debug, Clone)]
pub struct Prepared {
    pub model: CopilotModelInfo,
    pub host: Option<String>,
}

/// What a finished link did, for the person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Done {
    /// The model HQ now answers with.
    pub model: String,
    /// False when HQ already had a Copilot backend: the sign-in was renewed and the model the
    /// person had picked was kept.
    pub changed_model: bool,
}

/// A model HQ can chat with: a chat model the seat's policy allows, which calls tools.
fn usable(m: &CopilotModelInfo) -> bool {
    m.kind.as_deref().is_none_or(|k| k == "chat")
        && m.policy_state.as_deref().is_none_or(|s| s == "enabled")
        && m.supports.get("tool_calls").and_then(|v| v.as_bool()) != Some(false)
}

fn multiplier(m: &CopilotModelInfo) -> f64 {
    m.billing
        .as_ref()
        .and_then(|b| b.get("multiplier"))
        .and_then(|v| v.as_f64())
        .unwrap_or(1.0)
}

/// The first of `preference` the seat can use; with none of them, the cheapest usable model
/// (the catalog's own order breaks a tie), so a seat that lacks the preferred names still works.
pub fn choose_model<'a>(
    catalog: &'a [CopilotModelInfo],
    preference: &[String],
) -> Option<&'a CopilotModelInfo> {
    for want in preference {
        let want = want.trim().to_ascii_lowercase();
        if let Some(m) = catalog
            .iter()
            .find(|m| usable(m) && m.id.to_ascii_lowercase() == want)
        {
            return Some(m);
        }
    }
    catalog
        .iter()
        .filter(|m| usable(m) && m.model_picker_enabled)
        .min_by(|a, b| multiplier(a).total_cmp(&multiplier(b)))
}

/// Look at the seat and choose a model. Writes nothing.
pub async fn prepare(linked: &Linked, preference: &[String]) -> Result<Prepared, Failure> {
    let catalog = fetch_catalog_for(&linked.endpoints, &linked.token)
        .await
        .map_err(|e| Failure::with(Reason::Unreachable, e.to_string()))?;
    let model = choose_model(&catalog, preference)
        .ok_or_else(|| Failure::new(Reason::NoModel))?
        .clone();
    Ok(Prepared {
        model,
        host: linked.endpoints.host_setting().map(str::to_string),
    })
}

fn fresh_entry(chain: &[BackendEntry], model: &CopilotModelInfo) -> BackendEntry {
    let wire = needed_wire(model);
    let name = if chain.iter().any(|b| b.name == "copilot") {
        format!("{}-copilot", model.id)
    } else {
        "copilot".to_string()
    };
    BackendEntry {
        name,
        kind: if wire == NeededWire::Messages {
            BackendKind::GithubCopilotApi
        } else {
            BackendKind::OpenaiCompatible
        },
        endpoint: (wire != NeededWire::Messages)
            .then(|| hq_llm::copilot::COPILOT_BASE_URL.to_string()),
        credential_env: Some(TOKEN_ENV.to_string()),
        model: Some(model.id.clone()),
        effort: None,
        wire: if wire == NeededWire::Responses {
            WireApi::Responses
        } else {
            WireApi::ChatCompletions
        },
        enabled: true,
        unix_socket: None,
        prompted_tools: false,
    }
}

/// Make the seat the model HQ answers with. A config that already has a Copilot backend keeps it
/// and the model picked there: signing in again renews access, it does not undo a choice. A
/// config with none gets one, first in the chain, with the old primary kept as the first fallback.
pub fn apply(config: &mut HqConfig, prepared: &Prepared) -> bool {
    config.github_copilot.host = prepared.host.clone();
    config.apply_cloud_key_flip(true);
    let existing = config.backends.backends.iter().position(is_copilot_backend);
    let name = match existing {
        Some(i) => {
            let was_enabled = config.backends.backends[i].enabled;
            config.backends.backends[i].enabled = true;
            if was_enabled {
                return false;
            }
            config.backends.backends[i].name.clone()
        }
        None => {
            let entry = fresh_entry(&config.backends.backends, &prepared.model);
            let name = entry.name.clone();
            config.backends.backends.push(entry);
            name
        }
    };
    let old_primary = std::mem::replace(&mut config.backends.primary, name.clone());
    let mut fallbacks: Vec<String> = Vec::new();
    for n in std::iter::once(old_primary).chain(config.backends.fallbacks.drain(..)) {
        let exists = config.backends.backends.iter().any(|b| b.name == n);
        if exists && n != name && !fallbacks.contains(&n) {
            fallbacks.push(n);
        }
    }
    config.backends.fallbacks = fallbacks;
    if config.default_model == "relay" || config.default_model.starts_with("ollama/") {
        config.default_model = prepared.model.id.clone();
    }
    true
}

/// Write the choice to the config file.
pub fn commit(config_path: &Path, prepared: &Prepared) -> Result<Done, Failure> {
    let mut changed = true;
    let saved = HqConfig::save_patch_to_path(config_path, |c| changed = apply(c, prepared))
        .map_err(|e| Failure::with(Reason::NotSaved, format!("{e:#}")))?;
    hq_llm::copilot_signin::forget_cached();
    let model = saved
        .backends
        .backend(&saved.backends.primary)
        .and_then(|b| b.model.clone())
        .unwrap_or_else(|| prepared.model.id.clone());
    Ok(Done {
        model,
        changed_model: changed,
    })
}

/// For a Mac or server, which keep the token in a file (a phone seals it in its key store and
/// uses [`commit`] alone): store the token, then write the config. If the config cannot be
/// written the token goes back to what it was, so "nothing changed" stays true.
pub fn store_and_commit(
    config_path: &Path,
    token: &str,
    prepared: &Prepared,
) -> Result<Done, Failure> {
    use hq_llm::copilot_signin::store;
    let previous = store::read_stored();
    store::write_stored(token).map_err(|e| Failure::with(Reason::NotSaved, e.to_string()))?;
    commit(config_path, prepared).inspect_err(|_| {
        let _ = match &previous {
            Some(old) => store::write_stored(old),
            None => store::clear_stored().map(|_| ()),
        };
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_llm::copilot_catalog::summarize_entry;
    use serde_json::json;

    fn model(id: &str, ep: &[&str], mult: f64, enabled: bool, kind: &str) -> CopilotModelInfo {
        summarize_entry(&json!({
            "id": id, "model_picker_enabled": true,
            "policy": {"state": if enabled {"enabled"} else {"disabled"}},
            "billing": {"multiplier": mult},
            "capabilities": {"type": kind, "supports": {"tool_calls": true}},
            "supported_endpoints": ep
        }))
        .unwrap()
    }

    fn prepared(m: CopilotModelInfo, host: Option<&str>) -> Prepared {
        Prepared {
            model: m,
            host: host.map(str::to_string),
        }
    }

    fn catalog() -> Vec<CopilotModelInfo> {
        vec![
            model("big", &["/chat/completions"], 3.0, true, "chat"),
            model("gpt-6-luna", &["/responses"], 0.5, false, "chat"),
            model(
                "claude-haiku-5.5",
                &["/v1/messages", "/chat/completions"],
                0.33,
                true,
                "chat",
            ),
            model("embed", &[], 0.0, true, "embeddings"),
            model("small", &["/chat/completions"], 0.1, true, "chat"),
        ]
    }

    #[test]
    fn the_first_preferred_model_the_policy_allows_wins() {
        let prefs = vec!["gpt-6-luna".to_string(), "claude-haiku-5.5".to_string()];
        let cat = catalog();
        // gpt-6-luna is turned off for this seat, so the next preference is used.
        assert_eq!(choose_model(&cat, &prefs).unwrap().id, "claude-haiku-5.5");
    }

    #[test]
    fn with_no_preferred_model_the_cheapest_usable_one_is_chosen() {
        let cat = catalog();
        assert_eq!(
            choose_model(&cat, &["nope".to_string()]).unwrap().id,
            "small"
        );
        assert!(choose_model(&[], &[]).is_none());
        let only_off = vec![model("x", &[], 1.0, false, "chat")];
        assert!(choose_model(&only_off, &[]).is_none());
    }

    #[test]
    fn a_fresh_config_gets_a_copilot_backend_first_and_keeps_the_old_one_as_fallback() {
        let mut config = HqConfig::default();
        config.backends.primary = "or".into();
        config.backends.backends.push(BackendEntry {
            name: "or".into(),
            kind: BackendKind::Openrouter,
            endpoint: None,
            credential_env: None,
            model: Some("x/y".into()),
            effort: None,
            wire: WireApi::ChatCompletions,
            enabled: true,
            unix_socket: None,
            prompted_tools: false,
        });
        let cat = catalog();
        let p = prepared(cat[2].clone(), Some("acme.ghe.com"));
        assert!(apply(&mut config, &p));
        assert_eq!(config.backends.primary, "copilot");
        assert_eq!(config.backends.fallbacks, ["or"]);
        let e = config.backends.backend("copilot").unwrap();
        assert_eq!(e.kind, BackendKind::GithubCopilotApi);
        assert_eq!(e.credential_env.as_deref(), Some(TOKEN_ENV));
        assert_eq!(e.model.as_deref(), Some("claude-haiku-5.5"));
        assert_eq!(config.github_copilot.host.as_deref(), Some("acme.ghe.com"));
        assert_eq!(config.default_model, "claude-haiku-5.5");
    }

    #[test]
    fn a_responses_only_model_gets_the_compat_entry_on_the_responses_wire() {
        let mut config = HqConfig::default();
        let m = model("gpt-6-luna", &["/responses"], 0.5, true, "chat");
        assert!(apply(&mut config, &prepared(m, None)));
        let e = config.backends.backend("copilot").unwrap();
        assert_eq!(e.kind, BackendKind::OpenaiCompatible);
        assert_eq!(e.wire, WireApi::Responses);
        assert_eq!(e.endpoint.as_deref(), Some("https://api.githubcopilot.com"));
        assert_eq!(config.github_copilot.host, None);
    }

    #[test]
    fn signing_in_again_keeps_the_model_the_person_picked() {
        let mut config = HqConfig::default();
        let cat = catalog();
        apply(&mut config, &prepared(cat[2].clone(), None));
        config.backends.backends[0].model = Some("picked-by-hand".into());
        assert!(!apply(
            &mut config,
            &prepared(cat[4].clone(), Some("acme.ghe.com"))
        ));
        assert_eq!(config.backends.backends.len(), 1);
        assert_eq!(
            config.backends.backends[0].model.as_deref(),
            Some("picked-by-hand")
        );
        assert_eq!(config.github_copilot.host.as_deref(), Some("acme.ghe.com"));
    }

    #[test]
    fn commit_writes_the_file_and_reports_the_model() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        let cat = catalog();
        let done = commit(&path, &prepared(cat[2].clone(), None)).unwrap();
        assert_eq!(done.model, "claude-haiku-5.5");
        assert!(done.changed_model);
        let back = HqConfig::load_from_path(&path).unwrap();
        assert_eq!(back.backends.primary, "copilot");
        assert!(back.backends.is_configured());
    }
}
