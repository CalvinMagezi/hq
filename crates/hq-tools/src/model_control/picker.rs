//! The model picker behind the phone's and the web's settings: one list of what the owner can
//! switch to, kept on disk so it works offline and costs next to no data.
//!
//! The list is the Copilot subscription's live `/models` catalog (so a new model shows up without
//! a release) plus every other backend the owner configured. The catalog is cached for
//! [`CACHE_TTL`]; when it cannot be refreshed the last copy is served and marked stale. Nothing
//! here names a model: what is pickable, how big its context is and whether it is a 1M variant all
//! come from the catalog.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Duration, Utc};
use hq_core::config::{
    BackendEntry, BackendKind, HqConfig, SharedBackend, provider_label, read_shared_backends,
};
use hq_llm::chatgpt::{self, Plan, PlanModel};
use hq_llm::copilot_catalog::{CopilotModelInfo, fetch_live_catalog};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::is_copilot_backend;

/// How long a fetched catalog is trusted before the next read refreshes it.
pub const CACHE_TTL: Duration = Duration::hours(6);

/// Marks the list id of a model's long context size: `<model id>@long-context`.
pub const LONG_SUFFIX: &str = "@long-context";

/// A context window of at least this many tokens is shown as a 1M model. A guess at where Copilot's
/// 1M variants sit: they list about a million tokens, nothing else lists half of that.
const MILLION_FLOOR: u64 = 900_000;

#[derive(Debug, Serialize, Deserialize)]
struct CatalogFile {
    fetched_at: DateTime<Utc>,
    models: Vec<CopilotModelInfo>,
}

fn cache_path() -> PathBuf {
    // `v2`: a list saved before HQ read context sizes is fetched again rather than served.
    HqConfig::hq_dir()
        .join("cache")
        .join("copilot-models-v2.json")
}

fn read_cache(path: &Path) -> Option<CatalogFile> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

fn write_cache(path: &Path, file: &CatalogFile) {
    // A cache that cannot be written only costs the next read a fetch.
    let Ok(text) = serde_json::to_string(file) else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let tmp = path.with_extension("json.tmp");
    if hq_core::fs_private::write_private(&tmp, text).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

/// The models the owner can use as the main model: chat models the account may use, shown in
/// Copilot's own picker, that can call tools (HQ is an agent; a model that cannot is no use).
fn pickable(m: &CopilotModelInfo) -> bool {
    m.kind.as_deref().is_none_or(|k| k == "chat")
        && m.policy_state.as_deref().is_none_or(|s| s == "enabled")
        && m.model_picker_enabled
        && m.supports
            .get("tool_calls")
            .and_then(Value::as_bool)
            .unwrap_or(true)
}

/// Where a catalog read came from.
pub struct Catalog {
    pub models: Vec<CopilotModelInfo>,
    pub fetched_at: Option<DateTime<Utc>>,
    /// The copy is older than [`CACHE_TTL`] because the refresh failed.
    pub stale: bool,
    /// Why there is no fresh list, when there is none.
    pub error: Option<String>,
}

/// The catalog from the cache while it is fresh, else live (and cached), else the stale copy.
pub async fn load_catalog(force: bool) -> Catalog {
    let path = cache_path();
    let cached = read_cache(&path);
    if !force
        && let Some(c) = &cached
        && Utc::now() - c.fetched_at < CACHE_TTL
    {
        return Catalog {
            models: c.models.clone(),
            fetched_at: Some(c.fetched_at),
            stale: false,
            error: None,
        };
    }
    match fetch_live_catalog().await {
        Ok((models, _)) => {
            let file = CatalogFile {
                fetched_at: Utc::now(),
                models,
            };
            write_cache(&path, &file);
            Catalog {
                models: file.models,
                fetched_at: Some(file.fetched_at),
                stale: false,
                error: None,
            }
        }
        Err(e) => match cached {
            Some(c) => Catalog {
                models: c.models,
                fetched_at: Some(c.fetched_at),
                stale: true,
                error: Some(e.to_string()),
            },
            None => Catalog {
                models: Vec::new(),
                fetched_at: None,
                stale: false,
                error: Some(e.to_string()),
            },
        },
    }
}

/// What the settings screens show.
#[derive(Debug, Serialize)]
pub struct PickerList {
    pub active_model: String,
    pub active_backend: String,
    pub fetched_at: Option<DateTime<Utc>>,
    pub stale: bool,
    /// Why the Copilot list is missing or old.
    pub note: Option<String>,
    /// Copilot models the account can use, in the order Copilot lists them.
    pub copilot: Vec<Value>,
    /// Every configured backend the Copilot list does not already show.
    pub chain: Vec<Value>,
    /// The models of the owner's ChatGPT plan, when it is connected.
    pub chatgpt: Vec<Value>,
    /// The backend that takes compaction and background turns, and which kinds of work it takes.
    /// `backend` is empty while the primary does everything.
    pub background: Value,
}

/// The models paired computers lend this one, and which of them turns run on first right now.
#[derive(Debug, Default, Clone)]
pub struct Lent {
    /// Every lent model, whether or not the owner has picked another over them.
    pub all: Vec<SharedBackend>,
    /// The one in front of the chain, none when the owner picked something else.
    pub front: Option<SharedBackend>,
}

impl Lent {
    pub fn of(config: &HqConfig) -> Self {
        Self {
            all: read_shared_backends(
                &HqConfig::bridge_dir().join(hq_core::config::SHARED_MODELS_FILE),
            ),
            front: config.lent_in_front(),
        }
    }
}

/// The rows one catalog model gives the list: its usual size, and its long one when it has one.
/// `long_on` says the owner chose the long one.
fn model_rows(
    m: &CopilotModelInfo,
    declared: bool,
    primary: bool,
    background: bool,
    long_on: bool,
) -> Vec<Value> {
    let limits = &m.limits;
    let whole = limits.context_window.or(limits.max_prompt);
    // With sizes listed, the catalog's window is the long one; the usual size is its prompt limit
    // plus the answer it may write.
    let usual = match limits.default_prompt {
        Some(prompt) if limits.long_prompt.is_some() => {
            let total = prompt + limits.max_output.unwrap_or(0);
            Some(whole.map_or(total, |w| w.min(total)))
        }
        _ => whole,
    };
    let name = m.name.clone().unwrap_or_else(|| m.id.clone());
    let row = |id: String, name: String, context: Option<u64>, active: bool, background: bool| {
        json!({
            "id": id,
            "name": name,
            "vendor": m.vendor,
            "context": context,
            "million": context.is_some_and(|c| c >= MILLION_FLOOR),
            "preview": m.preview,
            "declared": declared,
            "active": active,
            "background": background,
        })
    };
    let long_active = primary && long_on && limits.long_prompt.is_some();
    let mut rows = vec![row(
        m.id.clone(),
        name.clone(),
        usual,
        primary && !long_active,
        background,
    )];
    if let Some(long) = limits.long_prompt {
        let note = if limits.long_costs_more {
            "long context, costs more"
        } else {
            "long context"
        };
        rows.push(row(
            format!("{}{LONG_SUFFIX}", m.id),
            format!("{name} ({note})"),
            Some(whole.map_or(long, |w| w.max(long))),
            long_active,
            false,
        ));
    }
    rows
}

/// Build the list from a catalog, the config, the lent models and the models on their long context
/// size. Pure, so the shape is testable.
pub fn build_list(
    config: &HqConfig,
    catalog: &Catalog,
    lent: &Lent,
    long_on: &[String],
) -> PickerList {
    let backends = &config.backends;
    let model_of = |id: &str| {
        backends.backends.iter().find(|b| {
            b.enabled
                && is_copilot_backend(b)
                && b.model
                    .as_deref()
                    .is_some_and(|m| m.eq_ignore_ascii_case(id))
        })
    };
    // A lent model in front means the configured primary is not what turns run on.
    let primary_model = match &lent.front {
        Some(front) => hq_core::model_server::plain_name(&front.model),
        None => backends
            .backend(&backends.primary)
            .and_then(|b| b.model.clone())
            .unwrap_or_default(),
    };
    let background = backends.background_entry();
    let background_model = background.and_then(|b| b.model.clone());
    // A Copilot row is ticked only when Copilot is what runs: another service may serve a model
    // of the same name.
    let primary_is_copilot = backends
        .backend(&backends.primary)
        .is_some_and(is_copilot_backend);
    let background_on_copilot = background.is_some_and(is_copilot_backend);
    let copilot: Vec<Value> = catalog
        .models
        .iter()
        .filter(|m| pickable(m))
        .flat_map(|m| {
            model_rows(
                m,
                model_of(&m.id).is_some(),
                lent.front.is_none()
                    && primary_is_copilot
                    && !primary_model.is_empty()
                    && m.id.eq_ignore_ascii_case(&primary_model),
                background_on_copilot
                    && background_model
                        .as_deref()
                        .is_some_and(|b| m.id.eq_ignore_ascii_case(b)),
                long_on.iter().any(|l| l.eq_ignore_ascii_case(&m.id)),
            )
        })
        .collect();
    let shown: Vec<&str> = catalog
        .models
        .iter()
        .filter(|m| pickable(m))
        .map(|m| m.id.as_str())
        .collect();
    let lent_rows = lent.all.iter().map(|l| {
        json!({
            "backend": l.name,
            "model": hq_core::model_server::plain_name(&l.model),
            "host": "a paired computer",
            "copilot": false,
            "lent": true,
            "active": lent.front.as_ref().is_some_and(|f| f.name == l.name),
        })
    });
    let configured_rows = backends
        .backends
        .iter()
        .filter(|b| b.enabled)
        .filter(|b| {
            let listed = b.model.as_deref().is_some_and(|m| {
                is_copilot_backend(b) && shown.iter().any(|s| s.eq_ignore_ascii_case(m))
            });
            !listed
        })
        .map(|b| {
            json!({
                "backend": b.name,
                "model": b.model,
                "host": b.endpoint.as_deref().map(host_of),
                "service": provider_label(b),
                "plan": b.kind == BackendKind::ChatgptPlan,
                "copilot": is_copilot_backend(b),
                "active": lent.front.is_none() && b.name == backends.primary,
                "background": b.name == backends.background.trim(),
            })
        });
    let chain: Vec<Value> = lent_rows.chain(configured_rows).collect();
    PickerList {
        active_model: match &lent.front {
            Some(front) => hq_core::model_server::plain_name(&front.model),
            None => hq_core::config::resolve_session_model(config),
        },
        active_backend: match &lent.front {
            Some(front) => front.name.clone(),
            None => backends.primary.clone(),
        },
        fetched_at: catalog.fetched_at,
        stale: catalog.stale,
        note: catalog.error.as_ref().map(|e| {
            if catalog.fetched_at.is_some() {
                format!("Showing the last list HQ saved: {e}")
            } else {
                format!("The Copilot list could not be read: {e}")
            }
        }),
        copilot,
        chain,
        chatgpt: Vec::new(),
        background: json!({
            "backend": background.map(|b| b.name.as_str()).unwrap_or_default(),
            "model": background_model,
            "scope": backends.background_scope,
        }),
    }
}

fn host_of(endpoint: &str) -> String {
    endpoint
        .split("://")
        .last()
        .unwrap_or(endpoint)
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default()
        .to_string()
}

/// The list for the settings screens. `refresh` skips the cache.
pub async fn picker_list(refresh: bool) -> PickerList {
    let config = HqConfig::load_cached().unwrap_or_default();
    let catalog = if hq_core::config::copilot_active(&config) {
        load_catalog(refresh).await
    } else {
        // No Copilot behind HQ: nothing to fetch, only the configured backends to show.
        Catalog {
            models: Vec::new(),
            fetched_at: None,
            stale: false,
            error: None,
        }
    };
    let lent = Lent::of(&config);
    let long_on = hq_core::config::read_long_context(&hq_core::config::long_context_path());
    let mut list = build_list(&config, &catalog, &lent, &long_on);
    if let Some(entry) = plan_entry(&config) {
        let offered = plan_models(&Plan::default(), refresh).await;
        list.chatgpt = plan_rows(&config, entry, &offered, lent.front.is_none());
    }
    list
}

fn plan_entry(config: &HqConfig) -> Option<&BackendEntry> {
    config
        .backends
        .backends
        .iter()
        .find(|b| b.enabled && b.kind == BackendKind::ChatgptPlan)
}

/// The plan's models as rows, the one it is set to among them even when the list lacks it.
fn plan_rows(
    config: &HqConfig,
    entry: &BackendEntry,
    offered: &[PlanModel],
    can_be_active: bool,
) -> Vec<Value> {
    let chosen = entry.model.as_deref().unwrap_or_default();
    let leads = can_be_active && config.backends.primary == entry.name;
    let row =
        |id: &str, name: &str| json!({"id": id, "name": name, "active": leads && id == chosen});
    let mut rows: Vec<Value> = offered.iter().map(|m| row(&m.id, &m.name)).collect();
    if !chosen.is_empty() && !offered.iter().any(|m| m.id == chosen) {
        rows.insert(0, row(chosen, chosen));
    }
    rows
}

#[derive(Serialize, Deserialize)]
struct PlanFile {
    fetched_at: DateTime<Utc>,
    models: Vec<PlanModel>,
}

/// Beside the sign-in, so it goes wherever the sign-in goes.
fn plan_cache_path(plan: &Plan) -> PathBuf {
    plan.path.with_file_name("chatgpt-models.json")
}

pub(super) fn save_plan_models(plan: &Plan, models: &[PlanModel]) {
    let file = PlanFile {
        fetched_at: Utc::now(),
        models: models.to_vec(),
    };
    if let Ok(text) = serde_json::to_string(&file) {
        // Losing the cache only costs the next read a fetch.
        let _ = hq_core::fs_private::write_private(&plan_cache_path(plan), text);
    }
}

/// The plan's models from the cache while it is fresh, else live, else the last copy.
async fn plan_models(plan: &Plan, force: bool) -> Vec<PlanModel> {
    let cached: Option<PlanFile> = std::fs::read_to_string(plan_cache_path(plan))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok());
    if !force
        && let Some(c) = &cached
        && Utc::now() - c.fetched_at < CACHE_TTL
    {
        return c.models.clone();
    }
    match chatgpt::list_models(plan).await {
        Ok(models) if !models.is_empty() => {
            save_plan_models(plan, &models);
            models
        }
        _ => cached.map(|c| c.models).unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_core::config::{BackendsConfig, WireApi};
    use hq_llm::copilot_catalog::summarize_catalog;

    fn catalog_body() -> Value {
        json!({"data": [
            {"id": "alpha-1", "name": "Alpha 1", "vendor": "A", "model_picker_enabled": true,
             "policy": {"state": "enabled"},
             "capabilities": {"type": "chat", "limits": {"max_context_window_tokens": 200000},
                              "supports": {"tool_calls": true}}},
            {"id": "alpha-1-1m", "name": "Alpha 1 (1M context)", "vendor": "A", "model_picker_enabled": true,
             "capabilities": {"type": "chat", "limits": {"max_context_window_tokens": 1000000},
                              "supports": {"tool_calls": true}}},
            {"id": "embed-1", "model_picker_enabled": true, "capabilities": {"type": "embeddings"}},
            {"id": "blocked-1", "model_picker_enabled": true, "policy": {"state": "disabled"},
             "capabilities": {"type": "chat"}},
            {"id": "hidden-1", "model_picker_enabled": false, "capabilities": {"type": "chat"}},
            {"id": "no-tools-1", "model_picker_enabled": true,
             "capabilities": {"type": "chat", "supports": {"tool_calls": false}}}
        ]})
    }

    fn entry(name: &str, kind: BackendKind, endpoint: Option<&str>, model: &str) -> BackendEntry {
        BackendEntry {
            name: name.into(),
            kind,
            endpoint: endpoint.map(str::to_string),
            credential_env: None,
            model: Some(model.into()),
            effort: None,
            wire: WireApi::ChatCompletions,
            enabled: true,
            unix_socket: None,
            prompted_tools: false,
        }
    }

    fn config() -> HqConfig {
        HqConfig {
            backends: BackendsConfig {
                primary: "pick".into(),
                fallbacks: vec!["other".into()],
                backends: vec![
                    entry("pick", BackendKind::GithubCopilotApi, None, "alpha-1"),
                    entry(
                        "other",
                        BackendKind::OpenaiCompatible,
                        Some("https://api.example.com/v1"),
                        "other-model",
                    ),
                ],
                ..BackendsConfig::default()
            },
            ..HqConfig::default()
        }
    }

    fn fresh(models: Vec<CopilotModelInfo>) -> Catalog {
        Catalog {
            models,
            fetched_at: Some(Utc::now()),
            stale: false,
            error: None,
        }
    }

    #[test]
    fn only_usable_chat_models_with_tools_are_offered() {
        let list = build_list(
            &config(),
            &fresh(summarize_catalog(&catalog_body())),
            &Lent::default(),
            &[],
        );
        let ids: Vec<&str> = list
            .copilot
            .iter()
            .map(|m| m["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, ["alpha-1", "alpha-1-1m"]);
    }

    #[test]
    fn a_one_million_window_is_flagged_and_a_smaller_one_is_not() {
        let list = build_list(
            &config(),
            &fresh(summarize_catalog(&catalog_body())),
            &Lent::default(),
            &[],
        );
        assert_eq!(list.copilot[0]["million"], json!(false));
        assert_eq!(list.copilot[1]["million"], json!(true));
        assert_eq!(list.copilot[1]["context"], json!(1_000_000));
    }

    #[test]
    fn the_active_model_and_declared_backends_are_marked() {
        let list = build_list(
            &config(),
            &fresh(summarize_catalog(&catalog_body())),
            &Lent::default(),
            &[],
        );
        assert_eq!(list.active_model, "alpha-1");
        assert_eq!(list.copilot[0]["active"], json!(true));
        assert_eq!(list.copilot[0]["declared"], json!(true));
        assert_eq!(list.copilot[1]["declared"], json!(false));
    }

    #[test]
    fn with_the_plan_leading_only_its_row_is_ticked() {
        let mut config = config();
        config
            .backends
            .backends
            .push(entry("chatgpt", BackendKind::ChatgptPlan, None, "alpha-1"));
        config.backends.primary = "chatgpt".into();
        let list = build_list(
            &config,
            &fresh(summarize_catalog(&catalog_body())),
            &Lent::default(),
            &[],
        );
        assert!(list.copilot.iter().all(|m| m["active"] == json!(false)));
        let plan_row = list
            .chain
            .iter()
            .find(|b| b["backend"] == "chatgpt")
            .unwrap();
        assert_eq!(plan_row["active"], json!(true));
        assert_eq!(plan_row["plan"], json!(true));
        assert_eq!(plan_row["service"], json!("ChatGPT"));
        let offered = [PlanModel {
            id: "alpha-2".into(),
            name: "Alpha 2".into(),
        }];
        let entry = plan_entry(&config).unwrap();
        let rows = plan_rows(&config, entry, &offered, true);
        // The model in use is listed even when the account's list lacks it.
        assert_eq!(
            rows[0],
            json!({"id": "alpha-1", "name": "alpha-1", "active": true})
        );
        assert_eq!(rows[1]["active"], json!(false));
    }

    #[test]
    fn other_backends_are_listed_and_a_listed_copilot_one_is_not_repeated() {
        let list = build_list(
            &config(),
            &fresh(summarize_catalog(&catalog_body())),
            &Lent::default(),
            &[],
        );
        let names: Vec<&str> = list
            .chain
            .iter()
            .map(|b| b["backend"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["other"]);
        assert_eq!(list.chain[0]["host"], json!("api.example.com"));
    }

    #[test]
    fn with_no_catalog_the_chain_still_shows_every_backend() {
        let none = Catalog {
            models: Vec::new(),
            fetched_at: None,
            stale: false,
            error: Some("offline".into()),
        };
        let list = build_list(&config(), &none, &Lent::default(), &[]);
        assert!(list.copilot.is_empty());
        assert_eq!(list.chain.len(), 2);
        assert!(list.note.unwrap().contains("could not be read"));
    }

    #[test]
    fn a_lent_model_is_listed_first_and_marks_the_configured_ones_inactive_while_it_leads() {
        // The laptop lends HQ's context copy of the model; the list shows the model's own name.
        let laptop = SharedBackend {
            name: "laptop".into(),
            model: "hq-ctx32768-qwen3:8b".into(),
            socket: "/data/hq/bridge/laptop-llm.sock".into(),
            prompted_tools: false,
        };
        let catalog = fresh(summarize_catalog(&catalog_body()));
        let leading = Lent {
            all: vec![laptop.clone()],
            front: Some(laptop.clone()),
        };
        let list = build_list(&config(), &catalog, &leading, &[]);
        assert_eq!(list.active_model, "qwen3:8b");
        assert_eq!(list.active_backend, "laptop");
        assert_eq!(list.chain[0]["backend"], json!("laptop"));
        assert_eq!(list.chain[0]["lent"], json!(true));
        assert_eq!(list.chain[0]["active"], json!(true));
        assert_eq!(list.copilot[0]["active"], json!(false));
        assert!(
            list.chain[1..]
                .iter()
                .all(|row| row["active"] == json!(false))
        );
        // Picked away from: still offered, no longer active, and the configured primary leads.
        let passed_over = Lent {
            all: vec![laptop],
            front: None,
        };
        let list = build_list(&config(), &catalog, &passed_over, &[]);
        assert_eq!(list.active_model, "alpha-1");
        assert_eq!(list.chain[0]["backend"], json!("laptop"));
        assert_eq!(list.chain[0]["active"], json!(false));
        assert_eq!(list.copilot[0]["active"], json!(true));
    }

    #[test]
    fn a_model_with_two_sizes_gets_a_row_for_each_and_the_chosen_one_is_marked() {
        let models = summarize_catalog(&json!({"data": [{
            "id": "alpha-1", "name": "Alpha 1", "model_picker_enabled": true,
            "capabilities": {"type": "chat", "limits": {"max_context_window_tokens": 1_000_000,
                "max_prompt_tokens": 936_000, "max_output_tokens": 64_000}},
            "billing": {"token_prices": {
                "default": {"max_prompt_tokens": 200_000, "input_price": 200},
                "long_context": {"max_prompt_tokens": 936_000, "input_price": 400}
            }}
        }]}));
        let usual = build_list(&config(), &fresh(models.clone()), &Lent::default(), &[]);
        assert_eq!(usual.copilot.len(), 2);
        assert_eq!(usual.copilot[0]["context"], json!(264_000));
        assert_eq!(usual.copilot[0]["active"], json!(true));
        assert_eq!(usual.copilot[1]["id"], json!("alpha-1@long-context"));
        assert_eq!(
            usual.copilot[1]["name"],
            json!("Alpha 1 (long context, costs more)")
        );
        assert_eq!(usual.copilot[1]["million"], json!(true));
        assert_eq!(usual.copilot[1]["active"], json!(false));
        let long = build_list(
            &config(),
            &fresh(models),
            &Lent::default(),
            &["alpha-1".to_string()],
        );
        assert_eq!(long.copilot[0]["active"], json!(false));
        assert_eq!(long.copilot[1]["active"], json!(true));
    }

    #[test]
    fn a_stale_cache_says_so() {
        let stale = Catalog {
            models: summarize_catalog(&catalog_body()),
            fetched_at: Some(Utc::now() - Duration::days(2)),
            stale: true,
            error: Some("offline".into()),
        };
        let list = build_list(&config(), &stale, &Lent::default(), &[]);
        assert!(list.stale);
        assert!(list.note.unwrap().starts_with("Showing the last list"));
        assert_eq!(list.copilot.len(), 2);
    }

    #[test]
    fn the_cache_round_trips_and_a_broken_one_reads_as_none() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cache").join("copilot-models.json");
        assert!(read_cache(&path).is_none());
        let file = CatalogFile {
            fetched_at: Utc::now(),
            models: summarize_catalog(&catalog_body()),
        };
        write_cache(&path, &file);
        let back = read_cache(&path).unwrap();
        assert_eq!(back.models, file.models);
        std::fs::write(&path, "{ not json").unwrap();
        assert!(read_cache(&path).is_none());
    }
}
