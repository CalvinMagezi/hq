//! The one rule that keeps a helper off the subscription HQ's own brain runs on.
//!
//! HQ's chat answers on a provider (GitHub Copilot, OpenCode Go). A coding helper that draws on
//! the same subscription (the `github-copilot` agent and its profiles, the `opencode` agent) would
//! spend the allowance the brain needs, so such a start is refused (`agent_host.spawn_limits.
//! brain_meter_cap`, on by default) and routing never picks the agent.
//!
//! This file is the only place that decides it, in three questions:
//!
//! * which subscriptions the brain spends: [`brain_meters`], read from the backend chain by what
//!   each backend really calls (kind and endpoint host, not the kind alone: a Gemini or GPT model
//!   Copilot serves is an `openai-compatible` entry at `api.githubcopilot.com`);
//! * which one a helper draws on: [`harness_meter`], read from the program the agent or profile
//!   runs, not from the name it goes by;
//! * what follows: [`refuse`] (the hard stop, called by `launch::launch_session`, which every
//!   start, resume, failover, handoff, handover, delegation and review passes), and
//!   [`reserved_why`] (the routing view of the same fact, so a lane is never offered that the
//!   launch would refuse).
//!
//! `tests/spawn_choke_point.rs` fails when a new code path starts an agent without going through
//! `launch_session`, so the stop cannot be walked around by adding one.

use std::fmt;

use anyhow::Result;
use hq_core::config::{HqConfig, Meter};

/// The refusal, as a type so a walk over lanes can tell it from a lane that is merely down.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub harness: String,
    pub meter: Meter,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "HQ's own brain runs on {label}, and {harness} draws on the same allowance, so this start is refused (agent_host.spawn_limits.brain_meter_cap). Use another agent, or switch HQ's brain to another provider first.",
            label = self.meter.label(),
            harness = self.harness
        )
    }
}

impl std::error::Error for Refusal {}

/// Whether `error` is this refusal (through any context a caller added).
pub fn is_refusal(error: &anyhow::Error) -> bool {
    error.downcast_ref::<Refusal>().is_some()
}

/// The subscriptions HQ's own turns spend right now. A model a paired computer lends, when it is
/// the one in front, answers typed turns for free; the background backend still counts.
pub fn brain_meters(cfg: &HqConfig) -> Vec<Meter> {
    cfg.backends.own_meters(cfg.lent_in_front().is_some())
}

/// The subscription the agent `name` (a built-in agent or a profile) draws on, by the program it
/// runs. A name HQ cannot resolve falls back to the names of the two programs.
pub fn harness_meter(cfg: &HqConfig, name: &str) -> Option<Meter> {
    match super::spec::resolve_in(&cfg.agent_host, name) {
        Ok(h) => match h.spec.kind {
            "copilot" => Some(Meter::Copilot),
            "opencode" => Some(Meter::OpenCode),
            _ => None,
        },
        Err(_) => match super::spec::canonical_name(name) {
            "github-copilot" | "copilot" => Some(Meter::Copilot),
            "opencode" => Some(Meter::OpenCode),
            _ => None,
        },
    }
}

/// The subscription both the brain and the agent `name` spend, when there is one.
pub fn shared(cfg: &HqConfig, name: &str) -> Option<Meter> {
    let meter = harness_meter(cfg, name)?;
    brain_meters(cfg).contains(&meter).then_some(meter)
}

/// The hard cap: a start of an agent that shares the brain's subscription is an error, unless the
/// owner switched the cap off.
pub fn refuse(cfg: &HqConfig, harness: &str) -> Result<()> {
    if !cfg.agent_host.spawn_limits.brain_meter_cap {
        return Ok(());
    }
    match shared(cfg, harness) {
        Some(meter) => Err(Refusal {
            harness: harness.to_string(),
            meter,
        }
        .into()),
        None => Ok(()),
    }
}

/// Why routing holds the agent back, in words, when it shares the brain's subscription. Set
/// whether or not the cap is on: with the cap off the lane is the last resort, with it on it is
/// not offered at all.
pub fn reserved_why(cfg: &HqConfig, name: &str) -> Option<String> {
    shared(cfg, name).map(|_| "reserved for HQ's own brain".to_string())
}

/// The config a guard decision reads. Read again at each start, so switching the brain releases
/// an agent at once. A config that cannot be read decides nothing here (the rest of the start
/// fails on it too), and is logged.
pub fn current_config() -> HqConfig {
    #[cfg(test)]
    if let Some(cfg) = tests::override_config() {
        return cfg;
    }
    HqConfig::load_cached().unwrap_or_else(|e| {
        tracing::warn!(error = %e, "brain guard could not read the config, so it assumes none");
        HqConfig::default()
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::{Mutex, MutexGuard};

    static OVERRIDE: Mutex<Option<HqConfig>> = Mutex::new(None);
    static SERIAL: Mutex<()> = Mutex::new(());

    pub(super) fn override_config() -> Option<HqConfig> {
        OVERRIDE.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Makes `cfg` the config every guard decision in this process reads, until dropped. Tests that
    /// use it run one at a time.
    pub(crate) struct WithConfig(#[allow(dead_code)] MutexGuard<'static, ()>);

    impl WithConfig {
        pub(crate) fn new(cfg: HqConfig) -> Self {
            let guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
            *OVERRIDE.lock().unwrap_or_else(|e| e.into_inner()) = Some(cfg);
            Self(guard)
        }
    }

    impl Drop for WithConfig {
        fn drop(&mut self) {
            *OVERRIDE.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
    }

    /// A config whose brain is `neon`, a Copilot-served Gemini model on the chat wire: the
    /// `openai-compatible` kind at `api.githubcopilot.com`, which is what the owner's chat runs on.
    pub(crate) fn copilot_served_brain() -> HqConfig {
        let mut cfg = HqConfig {
            backends: serde_yaml::from_str(
                "primary: neon\nfallbacks: [router]\nbackground: hydrogen\nbackends:\n  - name: neon\n    kind: openai-compatible\n    endpoint: https://api.githubcopilot.com\n    model: gemini-4-neon\n  - name: hydrogen\n    kind: openai-compatible\n    endpoint: https://api.githubcopilot.com\n    model: gemini-4-hydrogen\n  - name: router\n    kind: openrouter\n",
            )
            .unwrap(),
            ..Default::default()
        };
        cfg.agent_host.harness_profiles.insert(
            "copilot-lean".into(),
            hq_core::config::HarnessProfileConfig {
                base: "github-copilot".into(),
                ..Default::default()
            },
        );
        cfg
    }

    #[test]
    fn a_brain_served_by_copilot_over_the_generic_kind_still_reserves_copilot_helpers() {
        let cfg = copilot_served_brain();
        assert_eq!(brain_meters(&cfg), [Meter::Copilot]);
        for name in ["github-copilot", "copilot", "copilot-lean"] {
            let err = refuse(&cfg, name).unwrap_err();
            assert!(is_refusal(&err), "{name}: {err}");
            assert!(err.to_string().contains("GitHub Copilot"), "{err}");
            assert!(reserved_why(&cfg, name).is_some(), "{name}");
        }
        for name in [
            "claude-code",
            "codex",
            "opencode",
            "antigravity",
            "pi",
            "cursor",
        ] {
            assert!(refuse(&cfg, name).is_ok(), "{name}");
            assert!(reserved_why(&cfg, name).is_none(), "{name}");
        }
    }

    #[test]
    fn the_background_backend_counts_even_when_the_primary_is_elsewhere() {
        let mut cfg = copilot_served_brain();
        cfg.backends.primary = "router".into();
        assert_eq!(brain_meters(&cfg), [Meter::Copilot], "background hydrogen");
        cfg.backends.background = String::new();
        assert!(brain_meters(&cfg).is_empty());
        assert!(refuse(&cfg, "github-copilot").is_ok());
    }

    #[test]
    fn a_profile_is_judged_by_the_program_it_runs_not_by_its_name() {
        let mut cfg = copilot_served_brain();
        cfg.agent_host.harness_profiles.insert(
            "work-agent".into(),
            hq_core::config::HarnessProfileConfig {
                base: "github-copilot".into(),
                ..Default::default()
            },
        );
        cfg.agent_host.harness_profiles.insert(
            "copilot-looking".into(),
            hq_core::config::HarnessProfileConfig {
                base: "codex".into(),
                ..Default::default()
            },
        );
        assert!(refuse(&cfg, "work-agent").is_err());
        assert!(refuse(&cfg, "copilot-looking").is_ok());
    }

    #[test]
    fn opencode_is_reserved_when_the_brain_is_on_opencode_by_kind_or_by_host() {
        for backend in [
            "kind: opencode-go",
            "kind: openai-compatible\n    endpoint: https://opencode.ai/zen/v1",
        ] {
            let cfg = HqConfig {
                backends: serde_yaml::from_str(&format!(
                    "primary: oc\nbackends:\n  - name: oc\n    {backend}\n"
                ))
                .unwrap(),
                ..Default::default()
            };
            assert!(refuse(&cfg, "opencode").is_err(), "{backend}");
            assert!(refuse(&cfg, "github-copilot").is_ok(), "{backend}");
        }
    }

    #[test]
    fn the_cap_switches_off_and_the_lane_stays_reserved_for_routing() {
        let mut cfg = copilot_served_brain();
        cfg.agent_host.spawn_limits.brain_meter_cap = false;
        assert!(refuse(&cfg, "github-copilot").is_ok());
        assert!(reserved_why(&cfg, "github-copilot").is_some());
    }

    #[test]
    fn a_refusal_is_found_through_added_context() {
        let err: anyhow::Error = Refusal {
            harness: "github-copilot".into(),
            meter: Meter::Copilot,
        }
        .into();
        let wrapped = err.context("launching the review");
        assert!(is_refusal(&wrapped));
        assert!(!is_refusal(&anyhow::anyhow!("quota exceeded")));
    }
}
