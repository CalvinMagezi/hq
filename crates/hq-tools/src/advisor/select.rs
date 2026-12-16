//! Which backend answers: one from a different model family than the one running the turn.

use std::sync::Arc;

use hq_core::config::HqConfig;
use hq_llm::LlmProvider;
use hq_llm::backend_chain::{ConfigCredentials, api_provider, backend_class};
use hq_llm::cost::ProviderClass;

use crate::tasks::verify::reviewer::family_of;

/// Most backends tried for one call before giving up.
pub const MAX_ATTEMPTS: usize = 3;

/// One backend the advisor could ask, with the model it would run.
#[derive(Clone)]
pub struct Candidate {
    pub backend: String,
    pub model: String,
    /// Costs nothing per call (local or flat-rate), so a spent daily budget does not rule it out.
    pub free: bool,
    pub provider: Arc<dyn LlmProvider>,
}

impl Candidate {
    pub fn family(&self) -> String {
        family_of(&self.model)
    }
}

/// The enabled backends of `backends:` in chain order, each with its configured model. An entry
/// with no model or no credential is left out, as the chain does.
pub fn from_config(config: &HqConfig) -> Vec<Candidate> {
    let creds = ConfigCredentials::from_config(config);
    let backends = config.backends_in_force();
    let mut out = Vec::new();
    for name in backends.chain_order() {
        let Some(entry) = backends.backend(&name).filter(|e| e.enabled) else {
            continue;
        };
        let Some(model) = entry
            .model
            .as_deref()
            .map(str::trim)
            .filter(|m| !m.is_empty())
        else {
            continue;
        };
        match api_provider(entry, &creds) {
            Ok(Some(provider)) => out.push(Candidate {
                backend: entry.name.clone(),
                model: model.to_string(),
                free: backend_class(entry) != ProviderClass::Metered,
                provider,
            }),
            Ok(None) => {}
            Err(e) => {
                tracing::debug!(backend = %entry.name, error = %e, "advisor: backend skipped")
            }
        }
    }
    out
}

/// What is known about the model running the turn.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Active {
    pub family: Option<String>,
    pub model: Option<String>,
}

impl Active {
    /// From the turn's backend name and the model it resolved to. When the model is not known, the
    /// backend's configured model stands in for it.
    pub fn resolve(backend: &str, model: &str, candidates: &[Candidate]) -> Self {
        let model = Some(model.trim())
            .filter(|m| !m.is_empty())
            .map(str::to_string)
            .or_else(|| {
                candidates
                    .iter()
                    .find(|c| c.backend == backend.trim())
                    .map(|c| c.model.clone())
            });
        let family = model.as_deref().map(family_of).or_else(|| {
            Some(backend.trim())
                .filter(|b| !b.is_empty())
                .map(family_of)
        });
        Self { family, model }
    }
}

/// One backend to try, and whether it shares the turn's family.
pub struct Pick<'a> {
    pub candidate: &'a Candidate,
    pub same_family: bool,
}

/// How strong a model is, from its name: 0 small, 1 ordinary, 2 large. The repository keeps no
/// table of models, so this reads the words that vendors put in them.
pub fn tier(model: &str) -> u8 {
    let lower = model.to_ascii_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let has = |names: &[&str]| words.iter().any(|w| names.contains(w));
    if has(&[
        "mini", "flash", "haiku", "lite", "nano", "small", "instant", "8b", "7b",
    ]) {
        0
    } else if has(&[
        "opus", "pro", "ultra", "max", "sol", "large", "405b", "thinking", "reasoner",
    ]) {
        2
    } else {
        1
    }
}

/// The backends to try, in order, at most [`MAX_ATTEMPTS`]. Different-family backends come first in
/// chain order (strongest first when `deep`); a distinct model of the same family is the fallback.
/// `usable` is false for a backend that is cooling off after a failure. With `free_only`, only a
/// backend that costs nothing per call is offered.
pub fn plan<'a>(
    candidates: &'a [Candidate],
    active: &Active,
    deep: bool,
    free_only: bool,
    usable: &dyn Fn(&Candidate) -> bool,
) -> Vec<Pick<'a>> {
    let same_model = |c: &Candidate| {
        active
            .model
            .as_deref()
            .is_some_and(|m| m.eq_ignore_ascii_case(&c.model))
    };
    let mut other = Vec::new();
    let mut same = Vec::new();
    for c in candidates
        .iter()
        .filter(|c| (!free_only || c.free) && usable(c))
    {
        if active.family.is_none() || active.family.as_deref() != Some(c.family().as_str()) {
            other.push(Pick {
                candidate: c,
                same_family: false,
            });
        } else if !same_model(c)
            && !same
                .iter()
                .any(|p: &Pick| p.candidate.model.eq_ignore_ascii_case(&c.model))
        {
            same.push(Pick {
                candidate: c,
                same_family: true,
            });
        }
    }
    if deep {
        other.sort_by_key(|p| std::cmp::Reverse(tier(&p.candidate.model)));
        same.sort_by_key(|p| std::cmp::Reverse(tier(&p.candidate.model)));
    }
    other.extend(same);
    other.truncate(MAX_ATTEMPTS);
    other
}
