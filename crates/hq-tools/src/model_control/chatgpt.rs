//! ChatGPT as a model HQ answers with: what the config says after a sign-in, a sign-out and a
//! change to one of the switches on the connect screen. The web routes and `hq chatgpt` share it.

use std::path::Path;

use anyhow::{Result, bail};
use hq_core::config::{BackendEntry, BackendKind, HqConfig, WireApi, set_lent_off};
use hq_llm::chatgpt::{self, Failure, Plan, PlanModel, store};

use super::{SWITCH_LOCK, picker, release_previous};

/// Where the plan stands, as a screen or the terminal shows it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Status {
    /// Signed in, and HQ has the plan in its model list.
    pub connected: bool,
    /// The signed-in account's address, when OpenAI gave one.
    pub email: Option<String>,
    pub model: Option<String>,
    /// HQ answers the owner's messages with the plan.
    pub answering: bool,
    /// The plan is also used for work HQ does on its own.
    pub background: bool,
}

fn position(config: &HqConfig) -> Option<usize> {
    config
        .backends
        .backends
        .iter()
        .position(|b| b.kind == BackendKind::ChatgptPlan)
}

fn entry(config: &HqConfig) -> Option<&BackendEntry> {
    position(config).map(|i| &config.backends.backends[i])
}

/// The status for `config` and the stored sign-in of `plan`.
pub fn status(config: &HqConfig, plan: &Plan) -> Status {
    let account = store::read(&plan.path);
    let entry = entry(config).filter(|e| e.enabled);
    Status {
        connected: entry.is_some() && account.tokens.is_some(),
        email: account.email,
        model: entry.and_then(|e| e.model.clone()),
        answering: entry.is_some_and(|e| e.name == config.backends.primary),
        background: config.chatgpt.background,
    }
}

/// Add the plan to the model list, or renew it. The model already picked for it is kept while the
/// account still offers it. `answer` makes it the model HQ answers with, the old one staying
/// behind it as the first fallback; with nothing else to answer with, it does so anyway.
pub fn connect(config: &mut HqConfig, offered: &[PlanModel], answer: bool, background: bool) {
    let nothing_else = position(config).is_none() && !config.has_model();
    config.chatgpt.background = background;
    let choice = chatgpt::choose_model(offered);
    let name = match position(config) {
        Some(i) => {
            let entry = &mut config.backends.backends[i];
            entry.enabled = true;
            let kept = entry
                .model
                .as_ref()
                .is_some_and(|m| offered.is_empty() || offered.iter().any(|o| &o.id == m));
            if !kept {
                entry.model = Some(choice.clone());
            }
            entry.name.clone()
        }
        None => {
            let mut name = chatgpt::BACKEND_NAME.to_string();
            while config.backends.backends.iter().any(|b| b.name == name) {
                name.push_str("-plan");
            }
            config.backends.backends.push(BackendEntry {
                name: name.clone(),
                kind: BackendKind::ChatgptPlan,
                endpoint: None,
                credential_env: None,
                model: Some(choice.clone()),
                effort: None,
                wire: WireApi::Responses,
                enabled: true,
                unix_socket: None,
                prompted_tools: false,
            });
            name
        }
    };
    if answer || nothing_else {
        lead(config, &name);
    }
}

/// Put backend `name` first, keeping the old primary as the first fallback.
fn lead(config: &mut HqConfig, name: &str) {
    config.apply_cloud_key_flip(true);
    let old = std::mem::replace(&mut config.backends.primary, name.to_string());
    let mut fallbacks: Vec<String> = Vec::new();
    for n in std::iter::once(old).chain(config.backends.fallbacks.drain(..)) {
        let exists = config.backends.backends.iter().any(|b| b.name == n);
        if exists && n != name && !fallbacks.contains(&n) {
            fallbacks.push(n);
        }
    }
    config.backends.fallbacks = fallbacks;
    let model = config.backends.backend(name).and_then(|b| b.model.clone());
    if let Some(model) = model
        && (config.default_model == "relay" || config.default_model.starts_with("ollama/"))
    {
        config.default_model = model;
    }
}

/// Take `name` out of the chain, the first other enabled backend leading if it did.
fn step_down(config: &mut HqConfig, name: &str) {
    config.backends.fallbacks.retain(|n| n != name);
    if config.backends.primary != name {
        return;
    }
    let usable = |n: &str| {
        n != name
            && config
                .backends
                .backends
                .iter()
                .any(|b| b.name == n && b.enabled)
    };
    let next = config
        .backends
        .fallbacks
        .iter()
        .find(|n| usable(n))
        .cloned()
        .or_else(|| {
            config
                .backends
                .backends
                .iter()
                .find(|b| usable(&b.name))
                .map(|b| b.name.clone())
        })
        .unwrap_or_default();
    config.backends.fallbacks.retain(|n| *n != next);
    config.backends.primary = next;
}

/// A default model name that only the plan served means nothing without it.
fn forget_default(config: &mut HqConfig, model: Option<&str>) {
    let served_elsewhere = config
        .backends
        .backends
        .iter()
        .any(|b| b.kind != BackendKind::ChatgptPlan && b.model.as_deref() == model);
    if model == Some(config.default_model.as_str()) && !served_elsewhere {
        config.default_model = HqConfig::default().default_model;
    }
}

/// Take the plan out of the model list.
pub fn disconnect(config: &mut HqConfig) {
    let Some(i) = position(config) else {
        return;
    };
    let name = config.backends.backends[i].name.clone();
    step_down(config, &name);
    let gone = config.backends.backends.remove(i);
    if config.backends.background == name {
        config.backends.background.clear();
    }
    forget_default(config, gone.model.as_deref());
}

/// Change the model, whether HQ answers with the plan, or background use. `None` leaves a setting.
pub fn change(
    config: &mut HqConfig,
    model: Option<&str>,
    answer: Option<bool>,
    background: Option<bool>,
) -> Result<()> {
    let Some(i) = position(config) else {
        bail!("ChatGPT is not connected. Connect it first.");
    };
    let name = config.backends.backends[i].name.clone();
    if let Some(model) = model.map(str::trim).filter(|m| !m.is_empty()) {
        let old = config.backends.backends[i].model.replace(model.to_string());
        if old.as_deref() == Some(config.default_model.as_str()) {
            config.default_model = model.to_string();
        }
    }
    match answer {
        Some(true) if config.backends.primary != name => lead(config, &name),
        Some(false) if config.backends.primary == name => {
            let mut without = config.clone();
            disconnect(&mut without);
            if !without.has_model() {
                bail!("ChatGPT is the only model HQ has. Add another one before turning it off.");
            }
            step_down(config, &name);
            let model = config.backends.backends[i].model.clone();
            forget_default(config, model.as_deref());
        }
        _ => {}
    }
    if let Some(background) = background {
        config.chatgpt.background = background;
    }
    Ok(())
}

/// Write `patch` to the config file, and let go of a model that stops being used because of it.
async fn save<T>(
    config_path: &Path,
    takes_over: bool,
    patch: impl FnOnce(&mut HqConfig) -> Result<T>,
) -> Result<(HqConfig, T)> {
    let _one_at_a_time = SWITCH_LOCK.lock().await;
    let before = HqConfig::load_from_path(config_path)?;
    let lent = picker::Lent::of(&before);
    // Tried on a copy first, so a refused change writes nothing.
    let mut trial = before.clone();
    let out = patch(&mut trial)?;
    let saved = HqConfig::save_patch_to_path(config_path, |c| {
        c.backends = trial.backends.clone();
        c.chatgpt = trial.chatgpt.clone();
        c.default_model = trial.default_model.clone();
        c.local_only = trial.local_only;
    })?;
    // A model a paired computer lends would still answer in front of the plan.
    if takes_over && lent.front.is_some() {
        set_lent_off(&HqConfig::bridge_dir(), true)?;
    }
    if before.backends.primary != saved.backends.primary {
        release_previous(&before, &lent, &saved).await;
    }
    Ok((saved, out))
}

/// After a finished sign-in: ask what the account offers and write the plan into the config.
pub async fn commit(
    config_path: &Path,
    plan: &Plan,
    answer: bool,
    background: bool,
) -> std::result::Result<Status, Failure> {
    // Without a list the default model is used, which the first message then proves.
    let offered = chatgpt::list_models(plan).await.unwrap_or_else(|error| {
        tracing::warn!(%error, "could not read the ChatGPT plan's models");
        Vec::new()
    });
    if !offered.is_empty() {
        picker::save_plan_models(plan, &offered);
    }
    let (saved, ()) = save(config_path, answer, |c| {
        connect(c, &offered, answer, background);
        Ok(())
    })
    .await
    .map_err(|e| Failure::NotSaved(format!("{e:#}")))?;
    Ok(status(&saved, plan))
}

/// Change a setting of a connected plan.
pub async fn update(
    config_path: &Path,
    plan: &Plan,
    model: Option<&str>,
    answer: Option<bool>,
    background: Option<bool>,
) -> Result<Status> {
    let (saved, ()) = save(config_path, answer == Some(true), |c| {
        change(c, model, answer, background)
    })
    .await?;
    Ok(status(&saved, plan))
}

/// Forget the sign-in and take the plan out of the model list. Returns whether OpenAI confirmed
/// that the sign-in was withdrawn; if not, the owner can do it in ChatGPT's settings.
pub async fn sign_out(config_path: &Path, plan: &Plan) -> Result<bool> {
    save(config_path, false, |c| {
        disconnect(c);
        Ok(())
    })
    .await?;
    chatgpt::sign_out(plan)
        .await
        .map_err(|e| anyhow::anyhow!(e.to_string()))
}

#[cfg(test)]
mod tests;
