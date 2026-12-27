//! Backend, utility provider and session config for `SessionBuilder::build`.

use std::sync::Arc;

use anyhow::{Context, Result};
use hq_core::config::HqConfig;
use hq_llm::provider::LlmProvider;
use tracing::info;

use crate::backend::SessionBackend;
use crate::session::SessionConfig;

/// What a session is for, which decides whether the `background` backend takes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TurnKind {
    /// Typed by the owner, or a sub-agent of such a turn: always the primary.
    Live,
    /// Started by HQ to steer coding sessions.
    HqStarted,
    /// Nobody typed it and nobody watches it.
    Background,
}

impl TurnKind {
    pub(super) fn of(config: &SessionConfig, subagent_depth: u32) -> Self {
        if subagent_depth > 0 || config.is_live_user_turn {
            Self::Live
        } else if config.hq_started {
            Self::HqStarted
        } else {
            Self::Background
        }
    }
}

/// The turn-driving chain (when `backends:` is configured) and the utility
/// provider used for compaction and other side calls.
pub(super) struct Backends {
    pub(super) chain: Option<Arc<crate::backend::ProviderChain>>,
    pub(super) provider: Arc<dyn LlmProvider>,
    /// An explicit `.provider(...)` override also takes over turn execution.
    pub(super) has_override: bool,
}

impl Backends {
    /// Opens the connection the turn's first request will use while the session is still being
    /// built. On a mobile link the handshakes take most of a second, and connections are not kept
    /// open between messages.
    pub(super) fn warm(&self) {
        let provider = match &self.chain {
            Some(chain) if !self.has_override => chain.utility_provider(),
            _ => Some(self.provider.clone()),
        };
        if let Some(provider) = provider {
            tokio::spawn(async move { provider.warm().await });
        }
    }
}

pub(super) fn resolve_backends(
    config: &HqConfig,
    provider_override: Option<Arc<dyn LlmProvider>>,
    shared_db: Option<&Arc<hq_db::Database>>,
    turn: TurnKind,
) -> Result<Backends> {
    // Every provider reports to the process-wide ledger and budget gate, so turns driven by a
    // configured backend chain are recorded as well as router calls.
    if let Some(db) = shared_db {
        crate::install_ledger(db.clone());
    }
    // Attached to the legacy router so every LLM call reports its outcome.
    let outcome_sink: Option<hq_llm::SharedSink> = shared_db
        .map(|db| crate::outcome_sink::DbOutcomeSink::new(db.clone()) as hq_llm::SharedSink);
    let unattended = turn != TurnKind::Live;
    // Build the configured backend chain first (if any).
    //
    // An explicit `backends` chain drives turns; its API backend also
    // supplies the utility/compaction provider, so a standalone `backends`
    // config needs no legacy provider at all. A pure-CLI chain has no API
    // provider, in which case compaction is routed through the backend itself
    // via `BackendUtilityProvider`. Building the chain before the provider is
    // what lets a chain-only config skip legacy provider construction
    // entirely (which would otherwise fail with no providers configured).
    let mut background_utility: Option<Arc<dyn LlmProvider>> = None;
    let configured_chain: Option<Arc<crate::backend::ProviderChain>> = if config
        .backends
        .is_configured()
    {
        match crate::backend::BackendRegistry::for_turn(config, unattended).and_then(|registry| {
            let chain = registry.build_chain()?;
            Ok(route_background(config, &registry, turn, chain))
        }) {
            Ok((chain, utility)) => {
                background_utility = utility;
                info!(
                    backends = chain.len(),
                    "SessionBuilder: driving turns through configured backend chain"
                );
                Some(chain)
            }
            // The legacy adapter would reach the plan again.
            Err(e) if config.plan_kept_from_unattended(unattended) => {
                anyhow::bail!(
                    "your ChatGPT plan is kept for your own messages and no other model is ready \
                     for work HQ does on its own: {e}"
                );
            }
            Err(e) => {
                // Non-fatal: fall back to the legacy adapter so a
                // misconfigured chain never bricks the session.
                tracing::warn!(
                    %e,
                    "backends config present but chain unavailable; using legacy provider adapter"
                );
                None
            }
        }
    } else {
        None
    };

    // Resolve the utility/compaction LLM provider.
    //
    // Priority: explicit `.provider(...)` override > a provider derived from
    // the configured chain (its API backend, or the chain itself for a
    // pure-CLI chain) > legacy multi-provider construction. This lets a
    // standalone `backends` config work with no legacy provider while
    // preserving provider overrides and the legacy path for configs without a
    // chain.
    //
    // An explicit override also takes over *turn execution* (see `build`): it
    // is adapted into a single `ApiBackend` and the configured chain is
    // ignored, so `.provider(...)` behaves as documented even when a
    // `backends` config is present.
    let has_provider_override = provider_override.is_some();
    let provider: Arc<dyn LlmProvider> = match provider_override {
        Some(p) => p,
        None => match &configured_chain {
            Some(_) if background_utility.is_some() => background_utility
                .take()
                .unwrap_or_else(|| unreachable!("checked just above")),
            Some(chain) => chain.utility_provider().unwrap_or_else(|| {
                Arc::new(crate::backend::BackendUtilityProvider::new(chain.clone()))
            }),
            None => build_provider_from_config(config, outcome_sink.clone(), shared_db)
                .context("failed to build LLM provider from config")?,
        },
    };

    Ok(Backends {
        chain: configured_chain,
        provider,
        has_override: has_provider_override,
    })
}

/// The turn chain and the utility provider once the `background` backend is taken into account:
/// compaction goes through it when its scope says so, and a turn of a kind in scope is driven by
/// it, with the normal chain behind. Everything else keeps `chain` as built.
fn route_background(
    config: &HqConfig,
    registry: &crate::backend::BackendRegistry,
    turn: TurnKind,
    chain: crate::backend::ProviderChain,
) -> (
    Arc<crate::backend::ProviderChain>,
    Option<Arc<dyn LlmProvider>>,
) {
    let scope = &config.backends.background_scope;
    let background = config
        .backends
        .background_entry()
        .and_then(|e| registry.build_background_chain(&e.name))
        .map(Arc::new);
    let Some(background) = background else {
        return (Arc::new(chain), None);
    };
    let utility = scope
        .compaction
        .then(|| background.utility_provider())
        .flatten();
    let takes_turn = match turn {
        TurnKind::Live => false,
        TurnKind::HqStarted => scope.chat_auto,
        TurnKind::Background => scope.background,
    };
    let turns = if takes_turn {
        background
    } else {
        Arc::new(chain)
    };
    (turns, utility)
}

pub(super) async fn resolve_session_config(
    config: &HqConfig,
    session_config_override: Option<SessionConfig>,
) -> SessionConfig {
    let mut session_config =
        session_config_override.unwrap_or_else(|| session_config_from_hq_config(config));
    // Derive the context window from the model catalog when the config is
    // still on the generic default: a 1M-context model (k3) should not be
    // budgeted (and compacted) as if it had 200K, and a 128K model should
    // not be over-budgeted. An explicit non-default override always wins.
    // Captured before either adjustment below, since the static lookup
    // can itself move the value off the default marker.
    let context_window_was_default =
        session_config.context_window == SessionConfig::default().context_window;
    if context_window_was_default
        && let Some(info) = hq_llm::models::get_model_info(&session_config.model)
    {
        let known = info.context_window as usize;
        if known > 0 && known != session_config.context_window {
            tracing::debug!(
                model = %session_config.model,
                context_window = known,
                "SessionBuilder: derived context window from model catalog"
            );
            session_config.context_window = known;
        }
    }

    // GitHub Copilot enforces its own per-model prompt-token cap,
    // independent of (and sometimes far smaller than) the model's native
    // context window — e.g. Gemini 3.8 Flash: 1M native vs Copilot's
    // live-verified 200K. The static table above can drift from this cap
    // silently (it did: Copilot's own catalog is the only source of
    // truth), so when this model is routed through a Copilot endpoint,
    // a live check refines whatever the static path just set.
    if context_window_was_default {
        let routed_through_copilot = config
            .backends
            .model_routed_through_copilot(&session_config.model);
        if routed_through_copilot
            && let Some(live) = hq_llm::copilot::live_context_window(&session_config.model).await
        {
            let live = live as usize;
            if live > 0 && live != session_config.context_window {
                tracing::debug!(
                    model = %session_config.model,
                    context_window = live,
                    "SessionBuilder: derived context window from Copilot's live model catalog"
                );
                session_config.context_window = live;
            }
        }
    }

    // A background, watch or sub-agent run with no cap of its own gets the owner's per-run
    // ceiling, so a runaway loop cannot drain a month.
    if !session_config.is_live_user_turn
        && let Some(ceiling) = config.budgets.background_run_usd
    {
        session_config.max_budget_usd = Some(
            session_config
                .max_budget_usd
                .map_or(ceiling, |own| own.min(ceiling)),
        );
    }
    session_config
}

/// Build a multi-provider LLM chain from config.
///
/// Sources (in priority order):
/// 1. Config-driven providers (config.providers list — DeepSeek, Novita, SiliconFlow, etc.)
/// 2. Environment-detected providers (Cerebras, Groq, Ollama via LlmRouter::from_env)
/// 3. Legacy OpenRouter key (config.openrouter_api_key — kept as fallback)
///
/// Any model not matched by explicit routes falls through round-robin to all registered providers.
pub(super) fn build_provider_from_config(
    config: &HqConfig,
    outcome_sink: Option<hq_llm::SharedSink>,
    db: Option<&Arc<hq_db::Database>>,
) -> Result<Arc<dyn LlmProvider>> {
    // Start with env-detected providers. When local_only, skip cloud providers
    // and hardware-recommended routes entirely — we add explicit alias routes below.
    let mut router = if config.local_only {
        hq_llm::router::LlmRouter::from_env_local_only()
    } else {
        hq_llm::router::LlmRouter::from_env()
    };
    if let Some(sink) = outcome_sink {
        router.set_outcome_sink(sink);
    }

    if config.local_only {
        // Explicit aliases for the on-disk model roster (M4 MacBook).
        // Overrides hardware-detection routes so we use what's actually pulled.
        router.add_local_route("relay", "ollama", "gemma4:e4b");
        router.add_local_route("plan", "ollama", "gemma4:e4b");
        router.add_local_route("premium", "ollama", "gemma4:e4b");
        router.add_local_route("code", "ollama", "granite4.1:8b");
        router.add_local_route("mid", "ollama", "qwen3.5:9b");
        router.add_local_route("fast", "ollama", "qwen3.5:4b");
        router.add_local_route("bulk", "ollama", "qwen3.5:4b");
        router.add_local_route("verify", "ollama", "qwen3.5:4b");
        router.add_local_route("critic", "ollama", "qwen3.5:4b");
        router.add_local_route("notification", "ollama", "qwen3.5:0.8b");
        router.add_local_route("nudge", "ollama", "qwen3.5:0.8b");
    } else {
        // Add config-driven providers (the primary path for cloud mode)
        for pc in &config.providers {
            if !pc.enabled {
                continue;
            }
            let api_key = std::env::var(&pc.api_key_env).unwrap_or_default();
            if api_key.is_empty() {
                info!(
                    provider = %pc.name,
                    env = %pc.api_key_env,
                    "provider skipped: no API key"
                );
                continue;
            }

            let provider = Arc::new(hq_llm::openai_compat::OpenRouterProvider::new_with_base(
                &api_key,
                &pc.api_base,
            ));
            router.add_provider(&pc.name, provider);

            let cost_tier = match pc.tier {
                0 => hq_llm::router::CostTier::Free,
                1 => hq_llm::router::CostTier::Budget,
                2 => hq_llm::router::CostTier::Standard,
                _ => hq_llm::router::CostTier::Premium,
            };
            for model in &pc.models {
                router.add_route(model, &pc.name, model, cost_tier);
            }

            info!(
                provider = %pc.name,
                tier = pc.tier,
                models = pc.models.len(),
                "provider registered from config"
            );
        }

        // Legacy: add OpenRouter if key is set (backward compat)
        let or_key = config
            .openrouter_api_key
            .clone()
            .filter(|k| !k.is_empty())
            .or_else(|| std::env::var("OPENROUTER_API_KEY").ok())
            .unwrap_or_default();

        if !or_key.is_empty() {
            let or_provider = Arc::new(hq_llm::openai_compat::OpenRouterProvider::new(&or_key));
            router.add_provider("openrouter", or_provider);
            info!("OpenRouter added as fallback provider");
        }
    }

    if router.is_empty() {
        anyhow::bail!(
            "HQ has no model to answer with yet. `hq env` sets one up (an API key such as \
             openrouter_api_key or anthropic_api_key), or run a model on this machine with Ollama \
             (`ollama serve`)."
        );
    }

    // Warm up router health from the last 24h of outcome data in vault.db.
    // Non-fatal: if the DB is unavailable the router starts cold.
    if let Some(db) = db {
        let raw = db.with_conn(|conn| hq_db::task_outcomes::recent_seed_rows(conn, 86_400));
        if let Ok(rows) = raw
            && !rows.is_empty()
        {
            let tuples: Vec<(&str, &str, bool, u64)> = rows
                .iter()
                .map(|r| {
                    (
                        r.provider.as_str(),
                        r.task_hint.as_str(),
                        r.success,
                        r.latency_ms,
                    )
                })
                .collect();
            router.seed_from_outcomes(&tuples);
            tracing::debug!(count = rows.len(), "router health seeded from vault.db");
        }
    }

    info!(
        model = %config.default_model,
        "multi-provider chain ready"
    );

    Ok(Arc::new(router) as Arc<dyn LlmProvider>)
}

/// Derive a `SessionConfig` from `HqConfig`, including budget caps.
pub(super) fn session_config_from_hq_config(config: &HqConfig) -> SessionConfig {
    SessionConfig {
        model: hq_core::config::resolve_session_model(config),
        max_budget_usd: config.budget.session_cap_usd,
        max_total_tokens: config.budget.runaway_token_guard(),
        background_review: config.reviews_skills_in_background(),
        context_meter: config.agent.context_meter,
        ..SessionConfig::default()
    }
}

#[cfg(test)]
mod background_route_tests {
    use super::*;
    use crate::backend::registry::construct_api_backend;
    use hq_core::config::WireApi;

    fn registry() -> crate::backend::BackendRegistry {
        let api = |name: &str, model: &str| -> Arc<dyn SessionBackend> {
            Arc::new(construct_api_backend(
                name,
                "http://localhost/v1",
                "k",
                Some(model.into()),
                None,
                WireApi::ChatCompletions,
            ))
        };
        crate::backend::BackendRegistry::from_backends(
            vec![
                ("neon".into(), api("neon", "gemini-4-neon")),
                ("haiku".into(), api("haiku", "claude-haiku-5.5")),
            ],
            "neon",
        )
    }

    fn config(background: &str) -> HqConfig {
        let mut cfg = HqConfig::default();
        cfg.backends.primary = "neon".into();
        cfg.backends.background = background.into();
        for name in ["neon", "haiku"] {
            cfg.backends.backends.push(hq_core::config::BackendEntry {
                name: name.into(),
                ..serde_yaml::from_str("name: x\nkind: openrouter").unwrap()
            });
        }
        cfg
    }

    fn head(turn: TurnKind, cfg: &HqConfig) -> (String, bool) {
        let reg = registry();
        let chain = reg.build_chain().unwrap();
        let (turns, utility) = route_background(cfg, &reg, turn, chain);
        (turns.backends()[0].name().to_string(), utility.is_some())
    }

    #[test]
    fn a_live_turn_always_stays_on_the_primary() {
        let cfg = config("haiku");
        assert_eq!(head(TurnKind::Live, &cfg).0, "neon");
    }

    #[test]
    fn background_turns_move_and_hq_started_ones_only_when_opted_in() {
        let mut cfg = config("haiku");
        assert_eq!(head(TurnKind::Background, &cfg).0, "haiku");
        assert_eq!(head(TurnKind::HqStarted, &cfg).0, "neon");
        cfg.backends.background_scope.chat_auto = true;
        assert_eq!(head(TurnKind::HqStarted, &cfg).0, "haiku");
        cfg.backends.background_scope.background = false;
        assert_eq!(head(TurnKind::Background, &cfg).0, "neon");
    }

    #[test]
    fn the_primary_stays_behind_the_background_backend_and_nothing_is_set_by_default() {
        let cfg = config("haiku");
        let reg = registry();
        let (turns, _) =
            route_background(&cfg, &reg, TurnKind::Background, reg.build_chain().unwrap());
        let names: Vec<_> = turns
            .backends()
            .iter()
            .map(|b| b.name().to_string())
            .collect();
        assert_eq!(names, ["haiku", "neon"]);
        assert_eq!(
            head(TurnKind::Background, &config("")),
            ("neon".into(), false)
        );
        assert_eq!(
            head(TurnKind::Background, &config("gone")),
            ("neon".into(), false)
        );
    }

    #[test]
    fn compaction_follows_its_own_switch() {
        let mut cfg = config("haiku");
        assert!(head(TurnKind::Live, &cfg).1);
        cfg.backends.background_scope.compaction = false;
        assert!(!head(TurnKind::Live, &cfg).1);
    }
}
