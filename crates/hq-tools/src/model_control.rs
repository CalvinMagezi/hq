//! Model control for HQ's own session: read the Copilot subscription's live catalog, and switch
//! the primary backend the way the chat `model` command does.

use anyhow::{Result, bail};
use async_trait::async_trait;
use hq_core::config::model_switch::{
    ModelResolution, declare_backend, resolve_model_arg, set_primary_backend,
};
use hq_core::config::{BackendEntry, BackendKind, WireApi, resolve_session_model};
use hq_core::config::{HqConfig, copilot_active, set_lent_off};
use hq_llm::copilot_catalog::{CopilotModelInfo, fetch_live_catalog};
use serde_json::{Value, json};

use crate::copilot_credits;
use hq_tool_api::registry::HqTool;

mod link;
pub use link::{
    Done as LinkDone, Prepared as LinkPrepared, TOKEN_ENV as COPILOT_TOKEN_ENV,
    apply as apply_copilot_link, choose_model, commit as commit_copilot_link,
    prepare as prepare_copilot_link, store_and_commit as store_and_commit_copilot_link,
};
pub mod chatgpt;
mod picker;
pub use picker::{Catalog, LONG_SUFFIX, Lent, PickerList, load_catalog, picker_list};

pub fn create_model_tools() -> Vec<Box<dyn HqTool>> {
    vec![Box::new(CopilotModelsTool), Box::new(ModelSwitchTool)]
}

fn backend_view(entry: &BackendEntry, primary: &str) -> Value {
    json!({
        "name": entry.name,
        "kind": serde_json::to_value(entry.kind).unwrap_or(Value::Null),
        "model": entry.model,
        "effort": entry.effort,
        "enabled": entry.enabled,
        "primary": entry.name == primary,
    })
}

fn declared_backend<'a>(config: &'a HqConfig, model_id: &str) -> Option<&'a BackendEntry> {
    let id = model_id.to_lowercase();
    config
        .backends
        .backends
        .iter()
        .find(|b| b.model.as_deref().is_some_and(|m| m.to_lowercase() == id))
}

fn matches_filter(m: &CopilotModelInfo, model: Option<&str>, kind: Option<&str>) -> bool {
    let model_ok = model.is_none_or(|needle| {
        let n = needle.to_lowercase();
        m.id.to_lowercase().contains(&n)
            || m.name
                .as_deref()
                .is_some_and(|x| x.to_lowercase().contains(&n))
    });
    let kind_ok = kind.is_none_or(|k| m.kind.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(k)));
    model_ok && kind_ok
}

pub struct CopilotModelsTool;

#[async_trait]
impl HqTool for CopilotModelsTool {
    fn name(&self) -> &str {
        "copilot_models"
    }

    fn description(&self) -> &str {
        "List the models the GitHub Copilot subscription behind HQ can see right now, fetched live \
         from Copilot's /models endpoint: id, name, vendor, family, kind, preview flag, policy \
         state, context and output limits, capability flags (tools, vision, streaming), supported \
         wire endpoints and billing. Each model is cross-checked against HQ's backend chain \
         (`declared_backend`): a model in the catalog can only be used by HQ once a backend entry \
         serves it. Filter with `model` (id or name substring) or `kind`; `detail` adds the raw \
         catalog entry."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "model": { "type": "string", "description": "Only models whose id or name contains this" },
                "kind": { "type": "string", "description": "Only this capability type, e.g. chat or embeddings" },
                "detail": { "type": "boolean", "description": "Include each model's raw catalog entry" }
            }
        })
    }

    fn category(&self) -> &str {
        "config"
    }

    fn is_read_only(&self) -> bool {
        true
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let filter_model = args.get("model").and_then(Value::as_str);
        let filter_kind = args.get("kind").and_then(Value::as_str);
        let detail = args.get("detail").and_then(Value::as_bool).unwrap_or(false);
        let (summaries, raw) = match fetch_live_catalog().await {
            Ok(pair) => pair,
            Err(e) => bail!(
                "could not read the Copilot catalog: {e}. This needs a Copilot token \
                 (COPILOT_GITHUB_TOKEN, GH_TOKEN or GITHUB_TOKEN, or an authenticated gh) on the machine HQ runs on."
            ),
        };
        let config = HqConfig::load_cached().unwrap_or_default();
        let primary = config.backends.primary.clone();
        let total = summaries.len();
        let models: Vec<Value> = summaries
            .iter()
            .zip(raw.iter().chain(std::iter::repeat(&Value::Null)))
            .filter(|(m, _)| matches_filter(m, filter_model, filter_kind))
            .map(|(m, entry)| {
                let backend = declared_backend(&config, &m.id);
                let mut view = serde_json::to_value(m).unwrap_or(Value::Null);
                view["declared_backend"] = json!(backend.map(|b| &b.name));
                view["backend_enabled"] = json!(backend.map(|b| b.enabled));
                view["is_primary"] = json!(backend.is_some_and(|b| b.name == primary));
                if detail {
                    view["raw"] = entry.clone();
                }
                view
            })
            .collect();
        Ok(json!({
            "source": "live GET /models on the Copilot API",
            "checked_at": chrono::Utc::now().to_rfc3339(),
            "catalog_size": total,
            "returned": models.len(),
            "active_model": resolve_session_model(&config),
            "backend_chain": config.backends.backends.iter().map(|b| backend_view(b, &primary)).collect::<Vec<_>>(),
            "models": models,
        }))
    }
}

pub struct CopilotCreditsTool;

#[async_trait]
impl HqTool for CopilotCreditsTool {
    fn name(&self) -> &str {
        "copilot_credits"
    }

    fn description(&self) -> &str {
        "Show the Copilot credit balance for the account HQ runs on: identity (login, plan, sku), \
         credits left, total, used, percent, reset date, and the burn rate (1h, 6h, 24h), projected \
         use at reset and projected exhaustion from stored samples. `refresh` (default true) reads \
         the live balance and stores a sample first. A `note` says when the token is not a metered \
         plan or the read failed; no numbers are invented in that case."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "refresh": { "type": "boolean", "description": "Fetch and store a fresh sample first (default true)" }
            }
        })
    }

    fn category(&self) -> &str {
        "config"
    }

    fn is_read_only(&self) -> bool {
        true
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let refresh = args.get("refresh").and_then(Value::as_bool).unwrap_or(true);
        let config = HqConfig::load_cached().unwrap_or_default();
        if !copilot_active(&config) {
            return Ok(
                json!({ "active": false, "note": "No Copilot backend is enabled in the backend chain." }),
            );
        }
        let db = hq_db::Database::open(&config.db_path())?;
        let fetched = if refresh {
            copilot_credits::sample_now(&db).await
        } else {
            hq_llm::copilot_usage::fetch_quota()
                .await
                .map_err(|e| anyhow::anyhow!("{e}"))
        };
        let quota = match fetched {
            Ok(q) => q,
            Err(e) => {
                return Ok(
                    json!({ "active": true, "note": format!("Could not read the Copilot balance: {e}. No numbers are shown.") }),
                );
            }
        };
        Ok(credits_json(&db, &quota)?)
    }
}

fn credits_json(
    db: &hq_db::Database,
    quota: &hq_llm::copilot_usage::CopilotQuota,
) -> Result<Value> {
    let identity = json!({ "login": quota.login, "plan": quota.plan, "sku": quota.sku });
    if !quota.is_metered() {
        return Ok(
            json!({ "active": true, "account": identity, "note": copilot_credits::NOT_METERED_NOTE }),
        );
    }
    let view = copilot_credits::burn_view(db, quota, chrono::Utc::now(), 0)?;
    Ok(json!({
        "active": true,
        "account": identity,
        "credits_left": quota.remaining,
        "credits_total": quota.entitlement,
        "credits_used": quota.credits_used,
        "percent_remaining": quota.percent_remaining,
        "reset_at": quota.reset_at,
        "overage_permitted": quota.overage_permitted,
        "checked_at": quota.fetched_at,
        "burn": view.burn,
    }))
}

const COPILOT_HOST: &str = "githubcopilot.com";

pub(crate) fn is_copilot_backend(entry: &BackendEntry) -> bool {
    entry.kind == BackendKind::GithubCopilotApi
        || entry
            .endpoint
            .as_deref()
            .is_some_and(|e| e.contains(COPILOT_HOST))
}

/// Which wire a catalog model needs, from the endpoints Copilot says it accepts.
fn needed_wire(model: &CopilotModelInfo) -> NeededWire {
    let has = |p: &str| model.supported_endpoints.iter().any(|e| e.ends_with(p));
    if has("/v1/messages") {
        NeededWire::Messages
    } else if has("/responses") && !has("/chat/completions") {
        NeededWire::Responses
    } else {
        NeededWire::Chat
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum NeededWire {
    Messages,
    Responses,
    Chat,
}

/// A new backend for a catalog model, cloned from an existing Copilot-backed entry so it reuses that
/// entry's endpoint and credential. A Claude model speaks Copilot's Messages wire, which only the
/// native Copilot kind does: with no such entry yet, one is made from any other Copilot entry.
/// `None` when the chain has no Copilot entry at all.
fn backend_for_catalog_model(
    chain: &[BackendEntry],
    model: &CopilotModelInfo,
) -> Option<BackendEntry> {
    let wire = needed_wire(model);
    let template = match wire {
        NeededWire::Messages => chain
            .iter()
            .find(|b| b.kind == BackendKind::GithubCopilotApi && b.enabled)
            .or_else(|| chain.iter().find(|b| is_copilot_backend(b) && b.enabled)),
        NeededWire::Responses | NeededWire::Chat => {
            let want = if wire == NeededWire::Responses {
                WireApi::Responses
            } else {
                WireApi::ChatCompletions
            };
            let copilot = || {
                chain.iter().filter(|b| {
                    b.kind == BackendKind::OpenaiCompatible && is_copilot_backend(b) && b.enabled
                })
            };
            copilot()
                .find(|b| b.wire == want)
                .or_else(|| copilot().next())
        }
    }?;
    let mut entry = template.clone();
    let taken = |name: &str| chain.iter().any(|b| b.name == name);
    let mut name = model.id.clone();
    if taken(&name) {
        name = format!("{}-copilot", model.id);
    }
    let mut n = 2;
    while taken(&name) {
        name = format!("{}-copilot-{n}", model.id);
        n += 1;
    }
    entry.name = name;
    entry.model = Some(model.id.clone());
    entry.effort = None;
    entry.enabled = true;
    if wire == NeededWire::Messages {
        entry.kind = BackendKind::GithubCopilotApi;
        entry.endpoint = None;
        entry.wire = WireApi::ChatCompletions;
        entry.prompted_tools = false;
    } else if entry.kind == BackendKind::OpenaiCompatible {
        entry.wire = if wire == NeededWire::Responses {
            WireApi::Responses
        } else {
            WireApi::ChatCompletions
        };
    }
    Some(entry)
}

/// Declare `name` from the catalog when it is enabled there and the chain can carry it. `catalog`
/// is a list the caller already holds (the picker's cached one); `None` reads the live catalog.
async fn declare_from_catalog(
    config: &HqConfig,
    name: &str,
    catalog: Option<&[CopilotModelInfo]>,
) -> Result<BackendEntry> {
    let fetched;
    let models: &[CopilotModelInfo] = match catalog {
        Some(models) => models,
        None => {
            fetched = fetch_live_catalog()
                .await
                .map_err(|e| anyhow::anyhow!("no backend matches `{name}` and the Copilot catalog could not be read to declare one: {e}"))?
                .0;
            &fetched
        }
    };
    let needle = name.to_lowercase();
    let Some(model) = models.iter().find(|m| m.id.to_lowercase() == needle) else {
        bail!(
            "`{name}` is neither a declared backend nor in the live Copilot catalog. Run copilot_models to see what exists."
        );
    };
    if model
        .policy_state
        .as_deref()
        .is_some_and(|s| s != "enabled")
    {
        bail!(
            "`{}` is in the catalog but its policy state is {:?}, so this subscription cannot use it.",
            model.id,
            model.policy_state
        );
    }
    if model.kind.as_deref().is_some_and(|k| k != "chat") {
        bail!(
            "`{}` is a {:?} model, not a chat model.",
            model.id,
            model.kind
        );
    }
    backend_for_catalog_model(&config.backends.backends, model).ok_or_else(|| {
        anyhow::anyhow!(
            "`{}` is available (endpoints {:?}) but the backend chain has no Copilot entry to reuse for it. Declare one Copilot backend first.",
            model.id, model.supported_endpoints
        )
    })
}

pub struct ModelSwitchTool;

#[async_trait]
impl HqTool for ModelSwitchTool {
    fn name(&self) -> &str {
        "model_switch"
    }

    fn description(&self) -> &str {
        "Show HQ's backend chain, or switch the primary backend by backend name or model id (the \
         same as the chat `model <name>` command). The switch is global and applies from the next \
         message; switching back is the same call with the previous name. The model must already \
         be a declared backend, or a chat model that `copilot_models` lists as enabled: then a backend \
         is declared for it automatically by reusing an existing Copilot backend's endpoint and \
         credential (the config is backed up first). `background` instead sets the cheaper model that \
         takes compaction and unattended background turns (a backend name or model id; \"off\" turns the \
         split off), with optional `compaction`, `background` and `chat_auto` switches for what it takes; \
         it never touches the primary. Only use it when the user asks for a model change; a change \
         waits for the owner's approval."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "model": { "type": "string", "description": "Backend name or model id. Omit to list the chain." },
                "background": { "type": "string", "description": "Backend name or model id for compaction and background turns, or \"off\". Leaves the primary alone." },
                "compaction": { "type": "boolean", "description": "With `background`: the cheaper model also compacts context." },
                "background_turns": { "type": "boolean", "description": "With `background`: it takes turns nobody typed." },
                "chat_auto": { "type": "boolean", "description": "With `background`: it takes turns HQ started to steer coding sessions." }
            }
        })
    }

    fn category(&self) -> &str {
        "config"
    }

    fn requires_live_user_turn(&self) -> bool {
        true
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        if let Some(wanted) = background_arg(&args) {
            crate::owner_attestation::require(&args)?;
            return apply_background(wanted, &args).await;
        }
        let config = HqConfig::load_cached().unwrap_or_default();
        let before = resolve_session_model(&config);
        let chain: Vec<Value> = config
            .backends
            .backends
            .iter()
            .map(|b| backend_view(b, &config.backends.primary))
            .collect();
        let Some(name) = args
            .get("model")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|n| !n.is_empty())
        else {
            return Ok(
                json!({ "active_model": before, "primary": config.backends.primary, "chain": chain }),
            );
        };
        // Only after the owner approved this exact call (the approval layer sets the secret).
        crate::owner_attestation::require(&args)?;
        let out = switch_primary(name, None).await?;
        if !out.changed {
            return Ok(
                json!({ "changed": false, "primary": out.backend, "active_model": out.previous_model }),
            );
        }
        Ok(json!({
            "changed": true,
            "previous_primary": out.previous_primary,
            "previous_model": out.previous_model,
            "primary": out.backend,
            "model": out.model,
            "active_model": out.active_model,
            "applies": "globally, from the next message",
            "declared_new_backend": out.declared,
        }))
    }
}

/// The `background` argument when the call sets it; an empty string or "off" turns the split off.
pub fn background_arg(args: &Value) -> Option<&str> {
    let wanted = args.get("background").and_then(Value::as_str)?.trim();
    Some(if wanted.eq_ignore_ascii_case("off") {
        ""
    } else {
        wanted
    })
}

async fn apply_background(wanted: &str, args: &Value) -> Result<Value> {
    let flag = |key: &str| args.get(key).and_then(Value::as_bool);
    let current = HqConfig::load_cached()
        .unwrap_or_default()
        .backends
        .background_scope;
    let scope = hq_core::config::BackgroundScope {
        compaction: flag("compaction").unwrap_or(current.compaction),
        background: flag("background_turns").unwrap_or(current.background),
        chat_auto: flag("chat_auto").unwrap_or(current.chat_auto),
    };
    let out = set_background(Some(wanted), Some(scope), None).await?;
    Ok(json!({
        "changed": true,
        "background": out.backend,
        "model": out.model,
        "takes": {
            "compaction": out.scope.compaction,
            "background_turns": out.scope.background,
            "chat_auto": out.scope.chat_auto,
        },
        "applies": "globally, from the next turn",
        "declared_new_backend": out.declared,
    }))
}

/// What a `model_switch` call would do, for the owner's approval card.
pub fn describe_switch(args: &Value) -> Option<String> {
    if let Some(wanted) = background_arg(args) {
        return Some(if wanted.is_empty() {
            "If approved, it turns off the cheaper background model: compaction and background turns \
             run on the primary model again. The config file is backed up first."
                .to_string()
        } else {
            format!(
                "If approved, `{wanted}` takes context compaction and turns nobody is watching \
                 (the primary model still answers you). The config file is backed up first; turning \
                 it off is the same call with `off`."
            )
        });
    }
    let name = args.get("model").and_then(Value::as_str)?.trim();
    if name.is_empty() {
        return None;
    }
    let config = HqConfig::load_cached().unwrap_or_default();
    let before = resolve_session_model(&config);
    Some(format!(
        "If approved, it makes `{name}` HQ's primary model for every chat from the next message \
         (now `{before}`). The config file is backed up first; switching back is the same call with \
         the previous name."
    ))
}

/// What a switch did.
#[derive(Debug, Clone)]
pub struct SwitchOutcome {
    pub changed: bool,
    /// The backend that is primary now.
    pub backend: String,
    pub previous_primary: String,
    pub previous_model: String,
    /// The primary backend's declared model.
    pub model: Option<String>,
    /// What `resolve_session_model` reports after the switch.
    pub active_model: String,
    /// The backend declared for a catalog model that had none, when one was.
    pub declared: Option<Value>,
}

/// The backend a name means. A pick from the Copilot list (`catalog` holds it) means Copilot,
/// even when another service, such as the ChatGPT plan, serves a model of the same name.
fn resolve_pick(
    backends: &hq_core::config::BackendsConfig,
    name: &str,
    catalog: Option<&[CopilotModelInfo]>,
) -> ModelResolution {
    let found = resolve_model_arg(backends, name);
    let listed = catalog.is_some_and(|c| c.iter().any(|m| m.id.eq_ignore_ascii_case(name)));
    let ModelResolution::Backend(backend) = &found else {
        return found;
    };
    let named = backends
        .backends
        .iter()
        .any(|e| e.name.eq_ignore_ascii_case(name));
    if !listed || named || backends.backend(backend).is_some_and(is_copilot_backend) {
        return found;
    }
    let copilot = backends.backends.iter().find(|e| {
        e.enabled
            && is_copilot_backend(e)
            && e.model
                .as_deref()
                .is_some_and(|m| m.eq_ignore_ascii_case(name))
    });
    match copilot {
        Some(entry) => ModelResolution::Backend(entry.name.clone()),
        None => ModelResolution::NoMatch(name.to_string()),
    }
}

/// Two switches at once would each edit the same file from the same starting text.
static SWITCH_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Make `name` (a backend name, a model id, or a model id with [`LONG_SUFFIX`] for its long
/// context size) the primary backend, declaring a backend for a catalog model that has none. The one path the chat command, the `model_switch` tool and the
/// owner's settings routes share. `catalog` is a list the caller already holds, else it is read live.
pub async fn switch_primary(
    name: &str,
    catalog: Option<&[CopilotModelInfo]>,
) -> Result<SwitchOutcome> {
    let _one_at_a_time = SWITCH_LOCK.lock().await;
    let config = HqConfig::load_cached().unwrap_or_default();
    let lent = picker::Lent::of(&config);
    // What turns run on now: a model a paired computer lends leads the chain while it is on.
    let before = match &lent.front {
        Some(front) => hq_core::model_server::plain_name(&front.model),
        None => resolve_session_model(&config),
    };
    let previous_primary = match &lent.front {
        Some(front) => front.name.clone(),
        None => config.backends.primary.clone(),
    };
    let asked_long = name.trim().strip_suffix(LONG_SUFFIX);
    let name = asked_long.unwrap_or(name).trim();
    if asked_long.is_some()
        && let Some(models) = catalog
        && !models
            .iter()
            .any(|m| m.id.eq_ignore_ascii_case(name) && m.limits.long_prompt.is_some())
    {
        bail!("`{name}` has no long context size on this Copilot subscription.");
    }
    let resolution = match resolve_pick(&config.backends, name, catalog) {
        // Switched off, but the catalog offers the model: declare a fresh entry for it.
        ModelResolution::Backend(b)
            if config.backends.backend(&b).is_some_and(|e| {
                !e.enabled && is_copilot_backend(e) && e.model.as_deref() == Some(name)
            }) =>
        {
            ModelResolution::NoMatch(name.to_string())
        }
        other => other,
    };
    // A lent model has no entry in `config.yaml` (it is never written there), so picking it is
    // turning the lent models back on.
    if matches!(resolution, ModelResolution::NoMatch(_))
        && let Some(picked) = lent_named(&lent, name)
    {
        let was_off = lent.front.is_none();
        if was_off {
            set_lent_off(&HqConfig::bridge_dir(), false)?;
            // The model the owner left stays where it is until its own idle time runs out.
        }
        return Ok(SwitchOutcome {
            changed: was_off,
            backend: picked.name.clone(),
            previous_primary,
            previous_model: before,
            model: Some(hq_core::model_server::plain_name(&picked.model)),
            active_model: hq_core::model_server::plain_name(&picked.model),
            declared: None,
        });
    }
    let mut declared = None;
    let backend = match resolution {
        ModelResolution::Backend(b) => b,
        ModelResolution::NoMatch(_) => {
            let entry = declare_from_catalog(&config, name, catalog).await?;
            declare_backend(&entry)?;
            declared = Some(json!({
                "name": entry.name,
                "kind": serde_json::to_value(entry.kind).unwrap_or(Value::Null),
                "wire": serde_json::to_value(entry.wire).unwrap_or(Value::Null),
                "endpoint": entry.endpoint,
            }));
            entry.name
        }
    };
    let leaving_lent = lent.front.is_some();
    // The context size is chosen by model: the long row turns it on, the model's plain row off.
    let model_id = HqConfig::load_cached()
        .unwrap_or_default()
        .backends
        .backend(&backend)
        .and_then(|b| b.model.clone());
    let want_long = model_id.as_deref().and_then(|id| {
        if asked_long.is_some() {
            Some(true)
        } else {
            id.eq_ignore_ascii_case(name).then_some(false)
        }
    });
    let resized = match (want_long, model_id.as_deref()) {
        (Some(on), Some(id)) => {
            hq_core::config::long_context_on(&hq_core::config::long_context_path(), id) != on
        }
        _ => false,
    };
    let keep_size = |changed: bool| -> Result<()> {
        if changed && let (Some(on), Some(id)) = (want_long, model_id.as_deref()) {
            hq_core::config::set_long_context(&hq_core::config::long_context_path(), id, on)?;
        }
        Ok(())
    };
    if backend == config.backends.primary && !leaving_lent {
        keep_size(resized)?;
        if resized {
            return Ok(SwitchOutcome {
                changed: true,
                backend,
                previous_primary: config.backends.primary.clone(),
                previous_model: before.clone(),
                model: model_id.clone(),
                active_model: before,
                declared,
            });
        }
        return Ok(SwitchOutcome {
            changed: false,
            backend,
            previous_primary: config.backends.primary.clone(),
            previous_model: before.clone(),
            model: None,
            active_model: before,
            declared,
        });
    }
    let model = if backend == config.backends.primary {
        // The configured primary was already the pick; only the lent model in front of it goes.
        config
            .backends
            .backend(&backend)
            .and_then(|b| b.model.clone())
    } else {
        set_primary_backend(&backend)?.0
    };
    if leaving_lent {
        set_lent_off(&HqConfig::bridge_dir(), true)?;
    }
    keep_size(resized)?;
    let after_config = HqConfig::load_cached().unwrap_or_default();
    let after = resolve_session_model(&after_config);
    // Let go of the local model that was in use, so a computer does not hold it for nobody.
    release_previous(&config, &lent, &after_config).await;
    Ok(SwitchOutcome {
        changed: true,
        backend,
        previous_primary,
        previous_model: before,
        model,
        active_model: after,
        declared,
    })
}

pub struct BackgroundOutcome {
    /// The backend that takes background work now; empty when the split is off.
    pub backend: String,
    pub model: Option<String>,
    pub scope: hq_core::config::BackgroundScope,
    /// The backend declared for a catalog model that had none, when one was.
    pub declared: Option<Value>,
}

/// Set which backend takes compaction and background turns (`name`: a backend or a catalog model
/// id, declaring a backend for one that has none; `None` leaves it as it is, empty turns the split
/// off) and what it takes (`scope`: `None` leaves it). Never touches the primary or the fallbacks.
pub async fn set_background(
    name: Option<&str>,
    scope: Option<hq_core::config::BackgroundScope>,
    catalog: Option<&[CopilotModelInfo]>,
) -> Result<BackgroundOutcome> {
    let _one_at_a_time = SWITCH_LOCK.lock().await;
    let config = HqConfig::load_cached().unwrap_or_default();
    let scope = scope.unwrap_or_else(|| config.backends.background_scope.clone());
    let mut declared = None;
    // The size is a property of the model, set where the main model is picked.
    let backend = match name.map(|n| n.trim().trim_end_matches(LONG_SUFFIX)) {
        None => config.backends.background.trim().to_string(),
        Some("") => String::new(),
        Some(wanted) => match resolve_pick(&config.backends, wanted, catalog) {
            ModelResolution::Backend(b) => b,
            ModelResolution::NoMatch(_) => {
                let entry = declare_from_catalog(&config, wanted, catalog).await?;
                declare_backend(&entry)?;
                declared = Some(json!({"name": entry.name, "endpoint": entry.endpoint}));
                entry.name
            }
        },
    };
    hq_core::config::model_switch::set_background_backend(&backend, &scope)?;
    let after = HqConfig::load_cached().unwrap_or_default();
    let model = after
        .backends
        .background_entry()
        .and_then(|b| b.model.clone());
    Ok(BackgroundOutcome {
        backend,
        model,
        scope,
        declared,
    })
}

/// The lent model `name` names (its computer's name or its model), if any.
fn lent_named<'a>(
    lent: &'a picker::Lent,
    name: &str,
) -> Option<&'a hq_core::config::SharedBackend> {
    let needle = name.trim();
    lent.all.iter().find(|l| {
        l.name.eq_ignore_ascii_case(needle)
            || l.model.eq_ignore_ascii_case(needle)
            || hq_core::model_server::plain_name(&l.model).eq_ignore_ascii_case(needle)
    })
}

/// After a switch away from a model that runs on an Ollama (lent by a paired computer, or local),
/// ask that server to unload it now. The server not answering is no error: the model leaves by
/// itself within the hour (`hq_core::config::KEEP_LOADED`).
async fn release_previous(before: &HqConfig, lent: &picker::Lent, after: &HqConfig) {
    let still_leads = |entry: &BackendEntry| {
        after
            .lent_in_front()
            .is_some_and(|front| entry.unix_socket.as_deref() == Some(front.socket.as_path()))
            || (entry.name == after.backends.primary && after.lent_in_front().is_none())
    };
    let previous: Option<BackendEntry> = match &lent.front {
        Some(front) => Some(front.entry(front.name.clone())),
        None => before.backends.backend(&before.backends.primary).cloned(),
    };
    if let Some(entry) = previous
        && !still_leads(&entry)
    {
        hq_llm::hold::release(&entry).await;
    }
    // The router's own `ollama/` models, on installs with no backends chain.
    let old = resolve_session_model(before);
    if old.starts_with("ollama/") && !resolve_session_model(after).starts_with("ollama/") {
        let _ = hq_llm::ollama::unload_ollama_model(&old).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_llm::copilot_catalog::summarize_entry;

    fn info(id: &str, name: &str, kind: &str) -> CopilotModelInfo {
        summarize_entry(&json!({"id": id, "name": name, "capabilities": {"type": kind}})).unwrap()
    }

    #[test]
    fn filters_match_id_or_name_and_kind_case_insensitively() {
        let astra = info("gpt-6-astra", "GPT-6 Astra", "chat");
        let embed = info("text-embedding-3", "Embedding", "embeddings");
        assert!(matches_filter(&astra, Some("ASTRA"), None));
        assert!(matches_filter(&astra, Some("gpt-6"), Some("Chat")));
        assert!(!matches_filter(&embed, None, Some("chat")));
        assert!(!matches_filter(&astra, Some("claude"), None));
        assert!(matches_filter(&embed, None, None));
    }

    #[test]
    fn background_is_read_from_the_call_and_off_means_empty() {
        assert_eq!(background_arg(&json!({})), None);
        assert_eq!(
            background_arg(&json!({"background": " haiku "})),
            Some("haiku")
        );
        assert_eq!(background_arg(&json!({"background": "OFF"})), Some(""));
        assert!(
            describe_switch(&json!({"background": "haiku"}))
                .unwrap()
                .contains("`haiku`")
        );
        assert!(
            describe_switch(&json!({"background": "off"}))
                .unwrap()
                .contains("turns off")
        );
    }

    #[test]
    fn a_background_change_without_the_owners_approval_is_refused() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let out = rt.block_on(ModelSwitchTool.execute(json!({"background": "haiku"})));
        assert!(out.is_err());
    }

    #[test]
    fn model_switch_lists_the_chain_when_given_no_model() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let out = rt.block_on(ModelSwitchTool.execute(json!({}))).unwrap();
        assert!(out.get("active_model").is_some() && out["chain"].is_array());
    }

    fn chain() -> Vec<BackendEntry> {
        let entry =
            |name: &str, kind: BackendKind, endpoint: Option<&str>, wire: WireApi, model: &str| {
                BackendEntry {
                    name: name.into(),
                    kind,
                    endpoint: endpoint.map(str::to_string),
                    credential_env: Some("COPILOT_GITHUB_TOKEN".into()),
                    model: Some(model.into()),
                    effort: Some("high".into()),
                    wire,
                    enabled: true,
                    unix_socket: None,
                    prompted_tools: false,
                }
            };
        vec![
            entry(
                "copilot",
                BackendKind::GithubCopilotApi,
                None,
                WireApi::ChatCompletions,
                "claude-sonnet-5",
            ),
            entry(
                "luna",
                BackendKind::OpenaiCompatible,
                Some("https://api.githubcopilot.com"),
                WireApi::Responses,
                "gpt-6-luna",
            ),
            entry(
                "deepseek",
                BackendKind::OpenaiCompatible,
                Some("https://api.deepseek.com/v1"),
                WireApi::ChatCompletions,
                "deepseek-flash",
            ),
        ]
    }

    fn catalog_model(id: &str, endpoints: &[&str]) -> CopilotModelInfo {
        summarize_entry(
            &json!({"id": id, "supported_endpoints": endpoints, "capabilities": {"type": "chat"}}),
        )
        .unwrap()
    }

    /// The ChatGPT plan and Copilot can serve a model of the same name.
    #[test]
    fn a_pick_from_the_copilot_list_never_lands_on_the_plan() {
        use hq_core::config::BackendsConfig;
        let mut backends = chain();
        let mut plan = backends[0].clone();
        plan.name = "chatgpt".into();
        plan.kind = BackendKind::ChatgptPlan;
        plan.model = Some("gamma-3".into());
        backends.insert(0, plan);
        let mut config = BackendsConfig {
            primary: "chatgpt".into(),
            backends,
            ..BackendsConfig::default()
        };
        let listed = [catalog_model("gamma-3", &["/responses"])];
        let pick = |config: &BackendsConfig, name: &str| resolve_pick(config, name, Some(&listed));
        // No Copilot entry serves it yet: one is declared, rather than taking the plan's.
        assert!(matches!(
            pick(&config, "gamma-3"),
            ModelResolution::NoMatch(_)
        ));
        // The plan named by its own entry is still the plan.
        assert!(matches!(pick(&config, "chatgpt"), ModelResolution::Backend(n) if n == "chatgpt"));
        let mut copilot = config.backends[1].clone();
        copilot.name = "gamma".into();
        copilot.model = Some("gamma-3".into());
        config.backends.push(copilot);
        assert!(matches!(pick(&config, "gamma-3"), ModelResolution::Backend(n) if n == "gamma"));
    }

    #[test]
    fn a_responses_only_gpt_model_clones_the_copilot_openai_entry_with_the_responses_wire() {
        let astra = catalog_model("gpt-6-astra", &["/responses"]);
        let entry = backend_for_catalog_model(&chain(), &astra).unwrap();
        assert_eq!(entry.name, "gpt-6-astra");
        assert_eq!(entry.model.as_deref(), Some("gpt-6-astra"));
        assert_eq!(entry.kind, BackendKind::OpenaiCompatible);
        assert_eq!(entry.wire, WireApi::Responses);
        assert_eq!(
            entry.endpoint.as_deref(),
            Some("https://api.githubcopilot.com")
        );
        assert_eq!(
            entry.credential_env.as_deref(),
            Some("COPILOT_GITHUB_TOKEN")
        );
        assert_eq!(
            entry.effort, None,
            "the template's effort setting is not inherited"
        );
    }

    #[test]
    fn a_messages_model_clones_the_copilot_api_entry_and_never_a_non_copilot_one() {
        let sonnet = catalog_model("claude-opus-5", &["/v1/messages", "/chat/completions"]);
        let entry = backend_for_catalog_model(&chain(), &sonnet).unwrap();
        assert_eq!(entry.kind, BackendKind::GithubCopilotApi);
        let only_deepseek = vec![chain().remove(2)];
        assert!(
            backend_for_catalog_model(
                &only_deepseek,
                &catalog_model("gpt-6-astra", &["/responses"])
            )
            .is_none()
        );
    }

    #[test]
    fn a_name_that_is_taken_gets_a_suffix() {
        let mut existing = chain();
        existing[2].name = "gpt-6-astra".into();
        let entry =
            backend_for_catalog_model(&existing, &catalog_model("gpt-6-astra", &["/responses"]))
                .unwrap();
        assert_eq!(entry.name, "gpt-6-astra-copilot");
    }

    /// One test owns the process env (`HQ_CONFIG_PATH`), as the web setup test does.
    #[tokio::test]
    async fn a_pick_from_the_list_declares_the_model_once_and_keeps_the_fallback_order() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(
            &path,
            "default_model: x\nbackends:\n  version: 1\n  primary: copilot\n  fallbacks:\n    - luna\n  backends:\n  - name: copilot\n    kind: github-copilot-api\n    model: claude-sonnet-5\n    enabled: true\n  - name: luna\n    kind: openai-compatible\n    endpoint: https://api.githubcopilot.com\n    wire: responses\n    model: gpt-6-luna\n    enabled: true\n",
        )
        .unwrap();
        unsafe { std::env::set_var("HQ_CONFIG_PATH", &path) };
        // The bridge directory is under the home directory, so a lent model of this test stays in
        // the temporary one.
        let home = dir.path().join("home");
        unsafe { std::env::set_var("HOME", &home) };
        let catalog = vec![catalog_model(
            "claude-sonnet-5-1m",
            &["/v1/messages", "/chat/completions"],
        )];

        let first = switch_primary("claude-sonnet-5-1m", Some(&catalog))
            .await
            .unwrap();
        assert!(first.changed && first.declared.is_some());
        assert_eq!(first.backend, "claude-sonnet-5-1m");
        let saved = HqConfig::load_cached().unwrap();
        assert_eq!(saved.backends.primary, "claude-sonnet-5-1m");
        assert_eq!(saved.backends.fallbacks, ["copilot", "luna"]);
        assert_eq!(resolve_session_model(&saved), "claude-sonnet-5-1m");

        let again = switch_primary("claude-sonnet-5-1m", Some(&catalog))
            .await
            .unwrap();
        assert!(!again.changed, "picking what is in use changes nothing");
        assert_eq!(
            HqConfig::load_cached().unwrap().backends.backends.len(),
            3,
            "a repeat pick does not declare it again"
        );

        let back = switch_primary("copilot", Some(&catalog)).await.unwrap();
        assert!(back.changed && back.declared.is_none());
        assert_eq!(HqConfig::load_cached().unwrap().backends.primary, "copilot");

        let err = switch_primary("not-a-model", Some(&catalog))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("neither a declared backend"));
        assert_eq!(HqConfig::load_cached().unwrap().backends.primary, "copilot");

        // A model a paired computer lends leads the chain until the owner picks another one.
        let bridge = HqConfig::bridge_dir();
        std::fs::create_dir_all(&bridge).unwrap();
        std::fs::write(
            bridge.join(hq_core::config::SHARED_MODELS_FILE),
            serde_json::to_vec(&[hq_core::config::SharedBackend {
                name: "laptop".into(),
                model: "qwen3:8b".into(),
                socket: bridge.join("laptop-llm.sock"),
                prompted_tools: false,
            }])
            .unwrap(),
        )
        .unwrap();
        let lent = || picker::Lent::of(&HqConfig::load_cached().unwrap());
        assert_eq!(lent().front.unwrap().name, "laptop");

        // Picking the configured primary while the lent model leads turns the lent model off,
        // though the config's own primary does not change.
        let off = switch_primary("copilot", Some(&catalog)).await.unwrap();
        assert!(
            off.changed,
            "the lent model was in front, so this is a change"
        );
        assert_eq!(
            (off.previous_primary.as_str(), off.previous_model.as_str()),
            ("laptop", "qwen3:8b")
        );
        assert_eq!(off.active_model, "claude-sonnet-5");
        assert!(lent().front.is_none() && lent().all.len() == 1);
        assert_eq!(HqConfig::load_cached().unwrap().backends.primary, "copilot");
        let same = switch_primary("copilot", Some(&catalog)).await.unwrap();
        assert!(!same.changed);

        // Picking the lent model again, by its computer's name or its model, turns it back on.
        let on = switch_primary("laptop", Some(&catalog)).await.unwrap();
        assert!(on.changed && on.model.as_deref() == Some("qwen3:8b"));
        assert_eq!(on.active_model, "qwen3:8b");
        assert_eq!(lent().front.unwrap().name, "laptop");
        let again = switch_primary("qwen3:8b", Some(&catalog)).await.unwrap();
        assert!(!again.changed);

        // Picking another configured model while it leads moves the primary and turns it off.
        let moved = switch_primary("luna", Some(&catalog)).await.unwrap();
        assert!(moved.changed);
        assert_eq!(HqConfig::load_cached().unwrap().backends.primary, "luna");
        assert!(lent().front.is_none());
    }

    #[tokio::test]
    async fn opencode_go_appears_in_picker_and_switches_freely_with_copilot_catalog() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(
            &path,
            concat!(
                "default_model: x\n",
                "backends:\n",
                "  version: 1\n",
                "  primary: opencode-go\n",
                "  fallbacks:\n",
                "    - copilot\n",
                "  backends:\n",
                "  - name: opencode-go\n",
                "    kind: opencode-go\n",
                "    model: deepseek-v4.1-flash\n",
                "    enabled: true\n",
                "  - name: copilot\n",
                "    kind: github-copilot-api\n",
                "    model: claude-sonnet-5\n",
                "    enabled: true\n",
            ),
        )
        .unwrap();
        unsafe { std::env::set_var("HQ_CONFIG_PATH", &path) };
        let home = dir.path().join("home");
        unsafe { std::env::set_var("HOME", &home) };
        let catalog = vec![catalog_model(
            "claude-sonnet-5-1m",
            &["/v1/messages", "/chat/completions"],
        )];

        // Appears in GET /api/models (picker::build_list) and is active.
        let cfg = HqConfig::load_cached().unwrap();
        let list = picker::build_list(
            &cfg,
            &picker::Catalog {
                models: catalog.clone(),
                fetched_at: None,
                stale: false,
                error: None,
            },
            &picker::Lent::default(),
            &[],
        );
        assert_eq!(list.active_backend, "opencode-go");
        assert!(list.chain.iter().any(|row| {
            row["backend"] == "opencode-go"
                && row["model"] == "deepseek-v4.1-flash"
                && row["active"] == true
        }));

        // Picking a Copilot catalog model still works when opencode-go is primary.
        let to_copilot = switch_primary("claude-sonnet-5-1m", Some(&catalog))
            .await
            .unwrap();
        assert!(to_copilot.changed);
        assert_eq!(to_copilot.backend, "claude-sonnet-5-1m");
        assert_eq!(
            HqConfig::load_cached().unwrap().backends.primary,
            "claude-sonnet-5-1m"
        );

        // Picking opencode-go again switches primary back cleanly.
        let back = switch_primary("opencode-go", Some(&catalog)).await.unwrap();
        assert!(back.changed);
        assert_eq!(back.backend, "opencode-go");
        assert_eq!(
            HqConfig::load_cached().unwrap().backends.primary,
            "opencode-go"
        );
        assert_eq!(back.active_model, "deepseek-v4.1-flash");

        // A seat signed in on a GPT model has only an OpenAI-shaped Copilot entry. A Claude model
        // still switches: its native entry is made from that one.
        std::fs::write(
            &path,
            concat!(
                "default_model: x\n",
                "backends:\n",
                "  version: 1\n",
                "  primary: copilot\n",
                "  fallbacks: []\n",
                "  backends:\n",
                "  - name: copilot\n",
                "    kind: openai-compatible\n",
                "    endpoint: https://api.githubcopilot.com\n",
                "    credential_env: COPILOT_GITHUB_TOKEN\n",
                "    wire: responses\n",
                "    model: gpt-6-luna\n",
                "    enabled: true\n",
                "  - name: claude-sonnet-5.5\n",
                "    kind: github-copilot-api\n",
                "    model: claude-sonnet-5.5\n",
                "    enabled: false\n",
            ),
        )
        .unwrap();
        let sonnet = summarize_entry(&json!({
            "id": "claude-sonnet-5.5",
            "supported_endpoints": ["/v1/messages", "/chat/completions"],
            "capabilities": {"type": "chat"},
            "billing": {"token_prices": {
                "default": {"max_prompt_tokens": 200_000},
                "long_context": {"max_prompt_tokens": 936_000}
            }}
        }))
        .unwrap();
        let catalog = vec![sonnet];
        let picked = switch_primary("claude-sonnet-5.5", Some(&catalog))
            .await
            .unwrap();
        assert!(picked.changed);
        assert_eq!(picked.backend, "claude-sonnet-5.5-copilot");
        let cfg = HqConfig::load_cached().unwrap();
        let entry = cfg.backends.backend(&picked.backend).unwrap();
        assert_eq!(entry.kind, BackendKind::GithubCopilotApi);
        assert_eq!(entry.endpoint, None);
        assert_eq!(
            entry.credential_env.as_deref(),
            Some("COPILOT_GITHUB_TOKEN")
        );

        // The long row is the same entry with the long size on; the plain row turns it off.
        let long_file = hq_core::config::long_context_path();
        let long = switch_primary("claude-sonnet-5.5@long-context", Some(&catalog))
            .await
            .unwrap();
        assert!(long.changed, "only the size changed");
        assert_eq!(long.backend, picked.backend);
        assert!(hq_core::config::long_context_on(
            &long_file,
            "claude-sonnet-5.5"
        ));
        let same = switch_primary("claude-sonnet-5.5@long-context", Some(&catalog))
            .await
            .unwrap();
        assert!(!same.changed);
        // Naming the backend keeps the size; naming the model picks the usual one.
        let kept = switch_primary(&picked.backend, Some(&catalog))
            .await
            .unwrap();
        assert!(!kept.changed);
        let usual = switch_primary("claude-sonnet-5.5", Some(&catalog))
            .await
            .unwrap();
        assert!(usual.changed);
        assert!(!hq_core::config::long_context_on(
            &long_file,
            "claude-sonnet-5.5"
        ));
        assert!(
            switch_primary("gpt-6-luna@long-context", Some(&catalog))
                .await
                .is_err(),
            "a model with one size has no long row"
        );
    }

    #[test]
    fn the_switch_tool_needs_a_live_user_turn_and_the_catalog_tool_is_read_only() {
        assert!(ModelSwitchTool.requires_live_user_turn());
        assert!(CopilotModelsTool.is_read_only());
        assert!(!ModelSwitchTool.is_read_only());
    }
}
