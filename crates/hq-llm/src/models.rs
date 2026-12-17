use serde::{Deserialize, Serialize};

/// Known model information for context window sizes and cost estimation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelInfo {
    pub id: &'static str,
    pub context_window: u32,
    pub input_cost_per_million: f64,
    pub output_cost_per_million: f64,
    /// Cost per million tokens for prompt cache reads (typically 10% of input cost).
    /// Zero for providers that don't support prompt caching.
    pub cache_read_cost_per_million: f64,
    /// Cost per million tokens for prompt cache writes (typically 125% of input cost).
    /// Zero for providers that don't support prompt caching.
    pub cache_write_cost_per_million: f64,
}

/// Get model info by ID. Returns None for unknown models.
///
/// Resolves through an ordered list of [`pricing_candidates`]: the raw id, a
/// date-stripped snapshot, the historical bare-`claude-*` canonicalization, and
/// — for first-party vendors (`openai/`, `anthropic/`, `google/`) — the id with
/// its provider prefix added or removed. This lets a provider-qualified id such
/// as `openai/gpt-5.4` price identically to its bare registry key (`gpt-5.4`)
/// and vice versa, while OpenRouter community ids (e.g. `qwen/…`, `moonshotai/…`)
/// keep their prefix as the canonical key. Genuinely unknown ids still return
/// `None` (priced at zero).
pub fn get_model_info(model_id: &str) -> Option<ModelInfo> {
    pricing_candidates(model_id)
        .iter()
        .find_map(|candidate| KNOWN_MODELS.iter().find(|m| m.id == candidate).cloned())
}

/// First-party model vendors whose `vendor/model` id and bare `model` id denote
/// the *same* underlying model, so pricing lookups may fall back between the two
/// forms (add or strip the prefix) for them.
///
/// OpenRouter community vendors (e.g. `qwen/`, `moonshotai/`, `minimax/`,
/// `novita/`, `siliconflow/`) are deliberately excluded: their prefixed id IS
/// the canonical registry key and must never be deprefixed, or a community model
/// could collide with an unrelated first-party entry. Extending this list is the
/// intended way to onboard another first-party namespace.
const CANONICAL_VENDORS: &[&str] = &["openai", "anthropic", "google"];

/// Ordered, de-duplicated registry keys to try when pricing `model_id`, from
/// most to least specific. The first candidate that matches [`KNOWN_MODELS`]
/// wins (see [`get_model_info`]).
///
/// Candidates, in order: the raw id; its date-stripped form; the historical
/// bare-`claude-*` → `anthropic/claude-*` canonicalization ([`normalize_model_id`]);
/// then, for [`CANONICAL_VENDORS`] only, the prefix-removed form (when the id is
/// `vendor/model`) or each prefix-added form (when the id is bare). Community
/// `vendor/model` ids fall through with only their raw form, so they never
/// deprefix.
fn pricing_candidates(model_id: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let push = |out: &mut Vec<String>, candidate: String| {
        if !candidate.is_empty() && !out.iter().any(|existing| existing == &candidate) {
            out.push(candidate);
        }
    };

    push(&mut out, model_id.to_string());
    push(&mut out, strip_date_snapshot_suffix(model_id).to_string());
    // Preserve the historical bare-`claude-*` canonicalization exactly.
    push(&mut out, normalize_model_id(model_id));

    match model_id.split_once('/') {
        Some((vendor, rest)) if CANONICAL_VENDORS.contains(&vendor) => {
            // Provider-qualified first-party id: also try the bare form so
            // `openai/gpt-5.4` resolves to the bare `gpt-5.4` registry entry.
            push(&mut out, rest.to_string());
            push(&mut out, strip_date_snapshot_suffix(rest).to_string());
        }
        Some(_) => {
            // Community `vendor/model` id (OpenRouter et al.): the prefix is
            // canonical — never strip it. Only the raw form above is tried.
        }
        None => {
            // Bare id: also try each first-party prefix so a bare `o3` /
            // `gemini-2.5-pro` still resolves to its `openai/`/`google/` entry.
            let dated = strip_date_snapshot_suffix(model_id);
            for vendor in CANONICAL_VENDORS {
                push(&mut out, format!("{vendor}/{model_id}"));
                push(&mut out, format!("{vendor}/{dated}"));
            }
        }
    }
    // The Messages API reports `claude-haiku-5-5` for the model the registry keys as
    // `anthropic/claude-haiku-5.5`.
    let dotted: Vec<String> = out
        .iter()
        .filter_map(|c| dotted_claude_version(c))
        .collect();
    for candidate in dotted {
        push(&mut out, candidate);
    }
    out
}

/// `anthropic/claude-haiku-5-5` as `anthropic/claude-haiku-5.5`; `None` when the id does not end
/// in a two-part numeric version.
fn dotted_claude_version(id: &str) -> Option<String> {
    let numeric = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let (head, minor) = id.rsplit_once('-')?;
    let (_, major) = head.rsplit_once('-')?;
    (id.starts_with("anthropic/claude-") && numeric(major) && numeric(minor))
        .then(|| format!("{head}.{minor}"))
}

/// Normalize a provider-reported model id into the registry's pricing-canonical
/// form so cost lookups succeed for snapshotted or unprefixed ids.
///
/// The Anthropic Messages API reports the concrete model it served — often a
/// dated snapshot like `claude-sonnet-4-6-20260514` and without the
/// `anthropic/` routing prefix the registry keys on. This maps those bare
/// `claude-*` ids to `anthropic/claude-*` and strips a trailing `-YYYYMMDD`
/// date snapshot so they line up with [`KNOWN_MODELS`] and, in turn, with
/// [`calculate_cost_with_cache`]'s usage assumptions.
///
/// Ids that already carry a `provider/` prefix, or that aren't Anthropic
/// `claude-*` ids, are returned unchanged.
pub fn normalize_model_id(model_id: &str) -> String {
    // Already provider-qualified (e.g. `anthropic/…`, `openai/…`): leave as-is.
    if model_id.contains('/') {
        return model_id.to_string();
    }
    // Only Anthropic bare ids need canonicalization here.
    let Some(rest) = model_id.strip_prefix("claude-") else {
        return model_id.to_string();
    };
    let base = strip_date_snapshot_suffix(rest);
    format!("anthropic/claude-{base}")
}

/// Strip a trailing `-YYYYMMDD` (8 ASCII digit) date snapshot segment, if present.
/// `sonnet-4-6-20260514` -> `sonnet-4-6`; `sonnet-4-6` -> `sonnet-4-6`.
fn strip_date_snapshot_suffix(name: &str) -> &str {
    match name.rsplit_once('-') {
        Some((head, tail)) if tail.len() == 8 && tail.bytes().all(|b| b.is_ascii_digit()) => head,
        _ => name,
    }
}

/// Vision-capable model ids (FR-017). A standalone allowlist rather than a
/// `ModelInfo` field: `KNOWN_MODELS` has dozens of literal entries with no
/// capability metadata today, and adding a required field to all of them
/// would be far more invasive than this list. Extend as providers add
/// vision support and it's verified against their docs.
pub fn model_supports_vision(model_id: &str) -> bool {
    const VISION_MODELS: &[&str] = &[
        // Per DeepSeek's API docs: deepseek-flash accepts images alongside
        // text (screenshots, charts, photos). This is the default model.
        "deepseek-flash",
    ];
    VISION_MODELS.contains(&model_id)
}

/// Whether a model can be shown the pictures a tool returned (a rendered slide, a screenshot).
///
/// Separate from [`model_supports_vision`] on purpose: that list gates the photos the owner
/// attaches, which are read on the device first and sent as pictures only to a model they were
/// verified on. A picture HQ itself rendered from the owner's files goes to the chat model that
/// already reads the same files as text, so the families whose docs say they take images are
/// enough. The provider prefix (`anthropic/`, `openai/`, `google/`) and a trailing `-preview` or
/// date do not matter; an unknown id is not shown pictures and gets a line of words instead.
pub fn model_reads_tool_pictures(model_id: &str) -> bool {
    if model_supports_vision(model_id) {
        return true;
    }
    let bare = model_id.rsplit_once('/').map_or(model_id, |(_, m)| m);
    const FAMILIES: &[&str] = &[
        "claude-", "gpt-4o", "gpt-4.1", "gpt-5", "gpt-6", "gemini-", "o3", "o4-",
    ];
    FAMILIES.iter().any(|f| bare.starts_with(f))
}

/// Get the context window size for a model, defaulting to 128K if unknown.
pub fn context_window(model_id: &str) -> u32 {
    // A copy HQ made of a local model carries its context in its name (`hq-ctx32768-...`).
    if let Some(n) = hq_core::model_server::alias_context(model_id) {
        return n;
    }
    get_model_info(model_id)
        .map(|m| m.context_window)
        .unwrap_or(128_000)
}

/// Calculate the cost of an LLM call based on the model ID and token counts.
#[cfg(test)]
pub fn calculate_cost(model_id: &str, input_tokens: u32, output_tokens: u32) -> f64 {
    calculate_cost_with_cache(model_id, input_tokens, output_tokens, 0, 0)
}

/// Calculate cost with cache-aware pricing.
///
/// `cache_read_tokens` are subtracted from `input_tokens` and billed at the
/// cheaper cache-read rate. `cache_write_tokens` are billed at the write rate.
pub fn calculate_cost_with_cache(
    model_id: &str,
    input_tokens: u32,
    output_tokens: u32,
    cache_read_tokens: u32,
    cache_write_tokens: u32,
) -> f64 {
    peak_multiplier(model_id, chrono::Utc::now())
        * off_peak_cost(
            model_id,
            input_tokens,
            output_tokens,
            cache_read_tokens,
            cache_write_tokens,
        )
}

/// Models DeepSeek bills at the peak rate, by the time of the call.
const PEAK_PRICED_MODELS: &[&str] = &[
    "deepseek-flash",
    "deepseek-v4-flash",
    "deepseek-v4.1-flash",
    "deepseek-v4-pro",
];
const PEAK_MULTIPLIER: f64 = 2.0;
/// Peak hours in UTC, start inclusive and end exclusive, Monday to Friday.
const PEAK_HOURS_UTC: [(u32, u32); 2] = [(1, 4), (6, 10)];

fn peak_multiplier(model_id: &str, at: chrono::DateTime<chrono::Utc>) -> f64 {
    use chrono::{Datelike, Timelike};
    let weekday = at.weekday().number_from_monday() <= 5;
    let peak_hour = PEAK_HOURS_UTC
        .iter()
        .any(|&(from, to)| (from..to).contains(&at.hour()));
    if weekday && peak_hour && PEAK_PRICED_MODELS.contains(&model_id) {
        PEAK_MULTIPLIER
    } else {
        1.0
    }
}

fn off_peak_cost(
    model_id: &str,
    input_tokens: u32,
    output_tokens: u32,
    cache_read_tokens: u32,
    cache_write_tokens: u32,
) -> f64 {
    match get_model_info(model_id) {
        Some(info) => {
            let fresh_input = input_tokens.saturating_sub(cache_read_tokens);
            (fresh_input as f64 * info.input_cost_per_million / 1_000_000.0)
                + (cache_read_tokens as f64 * info.cache_read_cost_per_million / 1_000_000.0)
                + (cache_write_tokens as f64 * info.cache_write_cost_per_million / 1_000_000.0)
                + (output_tokens as f64 * info.output_cost_per_million / 1_000_000.0)
        }
        None => 0.0,
    }
}

static KNOWN_MODELS: &[ModelInfo] = &[
    // Anthropic list price, 2026-10-24. Copilot also serves this id, but subscription calls are
    // priced flat by `cost::price_call` before this table is read, so the price only reaches
    // metered callers such as Claude Code.
    ModelInfo {
        id: "claude-sonnet-5",
        context_window: 1_000_000,
        input_cost_per_million: 2.0,
        output_cost_per_million: 10.0,
        cache_read_cost_per_million: 0.20,
        cache_write_cost_per_million: 2.50,
    },
    // Anthropic: cache_read = 10% of input, cache_write = 125% of input
    ModelInfo {
        id: "anthropic/claude-sonnet-4-6",
        context_window: 200_000,
        input_cost_per_million: 3.0,
        output_cost_per_million: 15.0,
        cache_read_cost_per_million: 0.30,
        cache_write_cost_per_million: 3.75,
    },
    ModelInfo {
        id: "anthropic/claude-sonnet-4",
        context_window: 200_000,
        input_cost_per_million: 3.0,
        output_cost_per_million: 15.0,
        cache_read_cost_per_million: 0.30,
        cache_write_cost_per_million: 3.75,
    },
    ModelInfo {
        id: "anthropic/claude-opus-4",
        context_window: 200_000,
        input_cost_per_million: 15.0,
        output_cost_per_million: 75.0,
        cache_read_cost_per_million: 1.50,
        cache_write_cost_per_million: 18.75,
    },
    // Anthropic list prices, 2026-10-24 (platform.claude.com/docs/en/about-claude/pricing).
    // Cache reads on the 5.5 Opus and Sonnet are 0.05x input, not the usual 0.1x.
    ModelInfo {
        id: "anthropic/claude-opus-5.5",
        context_window: 1_000_000,
        input_cost_per_million: 4.0,
        output_cost_per_million: 20.0,
        cache_read_cost_per_million: 0.20,
        cache_write_cost_per_million: 5.0,
    },
    ModelInfo {
        id: "anthropic/claude-sonnet-5.5",
        context_window: 1_000_000,
        input_cost_per_million: 2.0,
        output_cost_per_million: 10.0,
        cache_read_cost_per_million: 0.10,
        cache_write_cost_per_million: 2.50,
    },
    // Fresh-install defaults. Prices and context from OpenRouter's catalog, 2026-10-09.
    // ponytail: flat rate; Anthropic bills Haiku 5.5 prompts over 100K tokens at 5x, so long
    // prompts are under-counted until pricing learns tiers.
    ModelInfo {
        id: "anthropic/claude-haiku-5.5",
        context_window: 1_000_000,
        input_cost_per_million: 0.10,
        output_cost_per_million: 0.50,
        cache_read_cost_per_million: 0.01,
        cache_write_cost_per_million: 0.125,
    },
    ModelInfo {
        id: "openai/gpt-6-luna",
        context_window: 1_050_000,
        input_cost_per_million: 0.10,
        output_cost_per_million: 0.50,
        cache_read_cost_per_million: 0.01,
        cache_write_cost_per_million: 0.125,
    },
    ModelInfo {
        id: "anthropic/claude-haiku-4",
        context_window: 200_000,
        input_cost_per_million: 0.80,
        output_cost_per_million: 4.0,
        cache_read_cost_per_million: 0.08,
        cache_write_cost_per_million: 1.0,
    },
    ModelInfo {
        id: "google/gemini-2.5-pro",
        context_window: 1_000_000,
        input_cost_per_million: 1.25,
        output_cost_per_million: 10.0,
        cache_read_cost_per_million: 0.0,
        cache_write_cost_per_million: 0.0,
    },
    ModelInfo {
        id: "google/gemini-2.5-flash",
        context_window: 1_000_000,
        input_cost_per_million: 0.15,
        output_cost_per_million: 0.60,
        cache_read_cost_per_million: 0.0,
        cache_write_cost_per_million: 0.0,
    },
    // Served through the GitHub Copilot subscription proxy, not Google's own
    // API: Copilot caps prompts at 200K regardless of the model's native 1M
    // window (live-verified against GET https://api.githubcopilot.com/models
    // — max_prompt_tokens=200000, max_context_window_tokens=265536). Billed
    // through the Copilot subscription's request multiplier, not a per-token
    // rate, hence zero cost fields.
    ModelInfo {
        id: "gemini-3.8-flash",
        context_window: 200_000,
        input_cost_per_million: 0.0,
        output_cost_per_million: 0.0,
        cache_read_cost_per_million: 0.0,
        cache_write_cost_per_million: 0.0,
    },
    // gemini-4-neon through GitHub Copilot. Copilot publishes no per-token price for it, so these
    // are an ESTIMATE, calibrated on 2026-12-17 against the account's own credit burn (6,547
    // credits over 979 calls, about 6.7 a call, at an assumed one cent a credit): 3.00 in, 15.00
    // out, cache reads a tenth of input reproduces that to within about 5%. The ledger marks the
    // dollars as `estimate`. Re-check against `copilot_credits` when Copilot publishes prices.
    ModelInfo {
        id: "gemini-4-neon",
        context_window: 200_000,
        input_cost_per_million: 3.0,
        output_cost_per_million: 15.0,
        cache_read_cost_per_million: 0.30,
        cache_write_cost_per_million: 0.0,
    },
    // OpenAI: cache_read = 50% of input
    ModelInfo {
        id: "openai/gpt-4.1",
        context_window: 1_000_000,
        input_cost_per_million: 2.0,
        output_cost_per_million: 8.0,
        cache_read_cost_per_million: 0.50,
        cache_write_cost_per_million: 0.0,
    },
    ModelInfo {
        id: "gpt-4.1-nano",
        context_window: 1_000_000,
        input_cost_per_million: 0.05,
        output_cost_per_million: 0.20,
        cache_read_cost_per_million: 0.025,
        cache_write_cost_per_million: 0.0,
    },
    ModelInfo {
        id: "gpt-4o-mini",
        context_window: 128_000,
        input_cost_per_million: 0.15,
        output_cost_per_million: 0.60,
        cache_read_cost_per_million: 0.075,
        cache_write_cost_per_million: 0.0,
    },
    ModelInfo {
        id: "gpt-4.1-mini",
        context_window: 1_000_000,
        input_cost_per_million: 0.40,
        output_cost_per_million: 1.60,
        cache_read_cost_per_million: 0.10,
        cache_write_cost_per_million: 0.0,
    },
    ModelInfo {
        id: "gpt-5.4-nano",
        context_window: 272_000,
        input_cost_per_million: 0.20,
        output_cost_per_million: 1.25,
        cache_read_cost_per_million: 0.10,
        cache_write_cost_per_million: 0.0,
    },
    ModelInfo {
        id: "gpt-5.4-mini",
        context_window: 272_000,
        input_cost_per_million: 0.75,
        output_cost_per_million: 4.50,
        cache_read_cost_per_million: 0.375,
        cache_write_cost_per_million: 0.0,
    },
    ModelInfo {
        id: "o4-mini",
        context_window: 200_000,
        input_cost_per_million: 1.10,
        output_cost_per_million: 4.40,
        cache_read_cost_per_million: 0.275,
        cache_write_cost_per_million: 0.0,
    },
    ModelInfo {
        id: "o3-mini",
        context_window: 200_000,
        input_cost_per_million: 0.55,
        output_cost_per_million: 2.20,
        cache_read_cost_per_million: 0.275,
        cache_write_cost_per_million: 0.0,
    },
    ModelInfo {
        id: "gpt-5.4",
        context_window: 272_000,
        input_cost_per_million: 2.50,
        output_cost_per_million: 15.0,
        cache_read_cost_per_million: 1.25,
        cache_write_cost_per_million: 0.0,
    },
    ModelInfo {
        id: "openai/o3",
        context_window: 200_000,
        input_cost_per_million: 10.0,
        output_cost_per_million: 40.0,
        cache_read_cost_per_million: 2.50,
        cache_write_cost_per_million: 0.0,
    },
    ModelInfo {
        id: "minimax/minimax-m2.7",
        context_window: 1_000_000,
        input_cost_per_million: 0.50,
        output_cost_per_million: 2.00,
        cache_read_cost_per_million: 0.0,
        cache_write_cost_per_million: 0.0,
    },
    ModelInfo {
        id: "qwen/qwen3.6-plus-preview:free",
        context_window: 128_000,
        input_cost_per_million: 0.0,
        output_cost_per_million: 0.0,
        cache_read_cost_per_million: 0.0,
        cache_write_cost_per_million: 0.0,
    },
    ModelInfo {
        id: "moonshotai/kimi-k2.5",
        context_window: 131_072,
        input_cost_per_million: 0.60,
        output_cost_per_million: 2.50,
        cache_read_cost_per_million: 0.15,
        cache_write_cost_per_million: 0.0,
    },
    // Kimi Code subscription (api.kimi.com/coding) — billed against a fixed
    // monthly quota, not pay-per-token, so there's no real $/M-token figure.
    // Zeroed here (matching this file's convention for other flat-rate/free
    // entries, e.g. qwen3.6-plus-preview:free above) rather than guessing a
    // number — the real gap this leaves is that GovernanceEnvelope's
    // spend_cap_usd tracking won't see any cost for Kimi Code usage at all.
    // Flagged, not fixed: quota consumption isn't $-denominated the same way,
    // so "fixing" this needs a token-budget concept this router doesn't have
    // yet, not just a nonzero placeholder price.
    ModelInfo {
        id: "kimi-for-coding",
        context_window: 262_144,
        input_cost_per_million: 0.0,
        output_cost_per_million: 0.0,
        cache_read_cost_per_million: 0.0,
        cache_write_cost_per_million: 0.0,
    },
    ModelInfo {
        id: "kimi-for-coding-highspeed",
        context_window: 262_144,
        input_cost_per_million: 0.0,
        output_cost_per_million: 0.0,
        cache_read_cost_per_million: 0.0,
        cache_write_cost_per_million: 0.0,
    },
    ModelInfo {
        id: "k3",
        context_window: 1_048_576,
        input_cost_per_million: 0.0,
        output_cost_per_million: 0.0,
        cache_read_cost_per_million: 0.0,
        cache_write_cost_per_million: 0.0,
    },
    ModelInfo {
        id: "k3-256k",
        context_window: 262_144,
        input_cost_per_million: 0.0,
        output_cost_per_million: 0.0,
        cache_read_cost_per_million: 0.0,
        cache_write_cost_per_million: 0.0,
    },
    // DeepSeek direct API (api.deepseek.com). Off-peak prices; see `peak_multiplier`.
    ModelInfo {
        id: "deepseek-v4-pro",
        context_window: 1_048_576,
        input_cost_per_million: 0.66,
        output_cost_per_million: 1.98,
        cache_read_cost_per_million: 0.022,
        cache_write_cost_per_million: 0.0,
    },
    ModelInfo {
        id: "deepseek-v4-flash",
        context_window: 1_048_576,
        input_cost_per_million: 0.15,
        output_cost_per_million: 0.6,
        cache_read_cost_per_million: 0.003,
        cache_write_cost_per_million: 0.0,
    },
    ModelInfo {
        id: "deepseek-v4.1-flash",
        context_window: 1_048_576,
        input_cost_per_million: 0.15,
        output_cost_per_million: 0.6,
        cache_read_cost_per_million: 0.003,
        cache_write_cost_per_million: 0.0,
    },
    // Real, current id for DeepSeek-V4.1-Flash (shipped 2026-09-10); same
    // pricing as the legacy "deepseek-v4-flash" id above, which DeepSeek's
    // own docs say now temporarily routes to this same model.
    ModelInfo {
        id: "deepseek-flash",
        context_window: 1_048_576,
        input_cost_per_million: 0.15,
        output_cost_per_million: 0.6,
        cache_read_cost_per_million: 0.003,
        cache_write_cost_per_million: 0.0,
    },
    ModelInfo {
        id: "deepseek-chat",
        context_window: 128_000,
        input_cost_per_million: 0.28,
        output_cost_per_million: 0.42,
        cache_read_cost_per_million: 0.028,
        cache_write_cost_per_million: 0.0,
    },
    ModelInfo {
        id: "deepseek-reasoner",
        context_window: 128_000,
        input_cost_per_million: 0.55,
        output_cost_per_million: 2.19,
        cache_read_cost_per_million: 0.055,
        cache_write_cost_per_million: 0.0,
    },
    // Novita AI (novita.ai)
    ModelInfo {
        id: "novita/deepseek-v3",
        context_window: 131_000,
        input_cost_per_million: 0.14,
        output_cost_per_million: 0.28,
        cache_read_cost_per_million: 0.0,
        cache_write_cost_per_million: 0.0,
    },
    ModelInfo {
        id: "novita/qwen3-coder-30b",
        context_window: 160_000,
        input_cost_per_million: 0.07,
        output_cost_per_million: 0.07,
        cache_read_cost_per_million: 0.0,
        cache_write_cost_per_million: 0.0,
    },
    // SiliconFlow (siliconflow.cn)
    ModelInfo {
        id: "siliconflow/deepseek-v3",
        context_window: 128_000,
        input_cost_per_million: 0.27,
        output_cost_per_million: 0.41,
        cache_read_cost_per_million: 0.0,
        cache_write_cost_per_million: 0.0,
    },
    ModelInfo {
        id: "siliconflow/qwen3-235b",
        context_window: 128_000,
        input_cost_per_million: 0.49,
        output_cost_per_million: 0.49,
        cache_read_cost_per_million: 0.0,
        cache_write_cost_per_million: 0.0,
    },
    // Zhipu GLM (free tier / OpenCode Go flat subscription)
    ModelInfo {
        id: "glm-4.7-flash",
        context_window: 200_000,
        input_cost_per_million: 0.0,
        output_cost_per_million: 0.0,
        cache_read_cost_per_million: 0.0,
        cache_write_cost_per_million: 0.0,
    },
    ModelInfo {
        id: "glm-5.3-flash",
        context_window: 200_000,
        input_cost_per_million: 0.0,
        output_cost_per_million: 0.0,
        cache_read_cost_per_million: 0.0,
        cache_write_cost_per_million: 0.0,
    },
    ModelInfo {
        id: "glm-5.3",
        context_window: 200_000,
        input_cost_per_million: 0.0,
        output_cost_per_million: 0.0,
        cache_read_cost_per_million: 0.0,
        cache_write_cost_per_million: 0.0,
    },
    // Local Ollama models — Qwen3.5 family (April 2026, pulled on M4 MacBook)
    ModelInfo {
        id: "ollama/qwen3.5:9b",
        context_window: 32_000,
        input_cost_per_million: 0.0,
        output_cost_per_million: 0.0,
        cache_read_cost_per_million: 0.0,
        cache_write_cost_per_million: 0.0,
    },
    ModelInfo {
        id: "ollama/qwen3.5:4b",
        context_window: 32_000,
        input_cost_per_million: 0.0,
        output_cost_per_million: 0.0,
        cache_read_cost_per_million: 0.0,
        cache_write_cost_per_million: 0.0,
    },
    ModelInfo {
        id: "ollama/qwen3.5:2b",
        context_window: 32_000,
        input_cost_per_million: 0.0,
        output_cost_per_million: 0.0,
        cache_read_cost_per_million: 0.0,
        cache_write_cost_per_million: 0.0,
    },
    ModelInfo {
        id: "ollama/qwen3.5:0.8b",
        context_window: 32_000,
        input_cost_per_million: 0.0,
        output_cost_per_million: 0.0,
        cache_read_cost_per_million: 0.0,
        cache_write_cost_per_million: 0.0,
    },
    // IBM Granite 4.1 — code-specialized, on-disk
    ModelInfo {
        id: "ollama/granite4.1:8b",
        context_window: 128_000,
        input_cost_per_million: 0.0,
        output_cost_per_million: 0.0,
        cache_read_cost_per_million: 0.0,
        cache_write_cost_per_million: 0.0,
    },
    ModelInfo {
        id: "ollama/granite4.1:3b",
        context_window: 128_000,
        input_cost_per_million: 0.0,
        output_cost_per_million: 0.0,
        cache_read_cost_per_million: 0.0,
        cache_write_cost_per_million: 0.0,
    },
    // Legacy Qwen3 entries (kept for backward compat)
    ModelInfo {
        id: "ollama/qwen3:14b",
        context_window: 128_000,
        input_cost_per_million: 0.0,
        output_cost_per_million: 0.0,
        cache_read_cost_per_million: 0.0,
        cache_write_cost_per_million: 0.0,
    },
    ModelInfo {
        id: "ollama/qwen3:8b",
        context_window: 128_000,
        input_cost_per_million: 0.0,
        output_cost_per_million: 0.0,
        cache_read_cost_per_million: 0.0,
        cache_write_cost_per_million: 0.0,
    },
    ModelInfo {
        id: "ollama/qwen3:1.7b",
        context_window: 32_000,
        input_cost_per_million: 0.0,
        output_cost_per_million: 0.0,
        cache_read_cost_per_million: 0.0,
        cache_write_cost_per_million: 0.0,
    },
    // Gemma4 family (uses prompted_tools shim for function calling)
    ModelInfo {
        id: "ollama/gemma4:26b",
        context_window: 128_000,
        input_cost_per_million: 0.0,
        output_cost_per_million: 0.0,
        cache_read_cost_per_million: 0.0,
        cache_write_cost_per_million: 0.0,
    },
    ModelInfo {
        id: "ollama/gemma4:e4b",
        context_window: 128_000,
        input_cost_per_million: 0.0,
        output_cost_per_million: 0.0,
        cache_read_cost_per_million: 0.0,
        cache_write_cost_per_million: 0.0,
    },
    ModelInfo {
        id: "ollama/gemma4:e2b",
        context_window: 128_000,
        input_cost_per_million: 0.0,
        output_cost_per_million: 0.0,
        cache_read_cost_per_million: 0.0,
        cache_write_cost_per_million: 0.0,
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_pictures_reach_the_families_that_take_images_and_no_unknown_model() {
        for id in [
            "deepseek-flash",
            "anthropic/claude-sonnet-4-6",
            "claude-haiku-5-5",
            "gpt-5.4",
            "openai/gpt-4o-mini",
            "google/gemini-2.5-pro",
        ] {
            assert!(model_reads_tool_pictures(id), "{id}");
        }
        for id in [
            "unknown-model",
            "deepseek-v4-pro",
            "llama3.2",
            "qwen/qwen3-coder",
        ] {
            assert!(!model_reads_tool_pictures(id), "{id}");
        }
        // The owner's photos keep the narrow list.
        assert!(!model_supports_vision("anthropic/claude-sonnet-4-6"));
    }

    #[test]
    fn model_supports_vision_matches_the_allowlist_only() {
        assert!(model_supports_vision("deepseek-flash"));
        assert!(!model_supports_vision("unknown-model"));
        assert!(!model_supports_vision("deepseek-v4-pro"));
    }

    #[test]
    fn test_calculate_cost() {
        let model = "anthropic/claude-sonnet-4-6";
        // input: 3.0 / M, output: 15.0 / M
        let cost = calculate_cost(model, 1_000_000, 1_000_000);
        assert_eq!(cost, 18.0);

        let cost_half = calculate_cost(model, 500_000, 500_000);
        assert_eq!(cost_half, 9.0);

        let unknown = calculate_cost("unknown", 100, 100);
        assert_eq!(unknown, 0.0);
    }

    #[test]
    fn deepseek_is_dearer_in_weekday_peak_hours_only() {
        let at = |s: &str| s.parse::<chrono::DateTime<chrono::Utc>>().unwrap();
        // 2026-12-16 is a Wednesday, 2026-12-19 a Saturday.
        for (time, expected) in [
            ("2026-12-16T00:59:59Z", 1.0),
            ("2026-12-16T01:00:00Z", 2.0),
            ("2026-12-16T04:00:00Z", 1.0),
            ("2026-12-16T09:59:59Z", 2.0),
            ("2026-12-16T10:00:00Z", 1.0),
            ("2026-12-19T07:00:00Z", 1.0),
        ] {
            assert_eq!(
                peak_multiplier("deepseek-flash", at(time)),
                expected,
                "{time}"
            );
        }
        assert_eq!(
            peak_multiplier("deepseek-chat", at("2026-12-16T07:00:00Z")),
            1.0
        );
        assert_eq!(
            peak_multiplier("deepseek-v4.1-flash", at("2026-12-16T07:00:00Z")),
            2.0
        );
        assert_eq!(
            peak_multiplier("deepseek-v4.1-flash", at("2026-12-16T10:00:00Z")),
            1.0
        );
        let flash = get_model_info("deepseek-v4.1-flash").expect("deepseek-v4.1-flash known");
        assert!((flash.input_cost_per_million - 0.15).abs() < 1e-9);
        assert!((flash.cache_read_cost_per_million - 0.003).abs() < 1e-9);
        assert!((flash.output_cost_per_million - 0.60).abs() < 1e-9);
        assert!(get_model_info("glm-5.3-flash").is_some());
        assert!(get_model_info("glm-5.3").is_some());
        assert!(get_model_info("deepseek-v4-pro").is_some());
        let cost = off_peak_cost("deepseek-flash", 1_000_000, 1_000_000, 500_000, 0);
        assert!((cost - 0.6765).abs() < 1e-9, "{cost}");
    }

    #[test]
    fn test_calculate_cost_with_cache() {
        let model = "anthropic/claude-sonnet-4-6";
        // 1M input (500K cached), 1M output
        // Fresh input: 500K * 3.0/M = 1.5
        // Cache read: 500K * 0.30/M = 0.15
        // Output: 1M * 15.0/M = 15.0
        let cost = calculate_cost_with_cache(model, 1_000_000, 1_000_000, 500_000, 0);
        assert!((cost - 16.65).abs() < 0.001);

        // All cached: 1M input all from cache
        // Fresh: 0, Cache read: 1M * 0.30/M = 0.30, Output: 1M * 15.0/M = 15.0
        let cost_all_cached = calculate_cost_with_cache(model, 1_000_000, 1_000_000, 1_000_000, 0);
        assert!((cost_all_cached - 15.30).abs() < 0.001);
    }

    #[test]
    fn normalize_maps_dated_anthropic_snapshot_to_canonical() {
        // The Messages API echoes a dated snapshot without the routing prefix.
        assert_eq!(
            normalize_model_id("claude-sonnet-4-6-20260514"),
            "anthropic/claude-sonnet-4-6"
        );
        // Bare, undated id still gains the prefix.
        assert_eq!(
            normalize_model_id("claude-opus-4"),
            "anthropic/claude-opus-4"
        );
        // Already-qualified ids are untouched.
        assert_eq!(
            normalize_model_id("anthropic/claude-sonnet-4-6"),
            "anthropic/claude-sonnet-4-6"
        );
        // A trailing non-date segment is not mistaken for a snapshot.
        assert_eq!(
            normalize_model_id("claude-haiku-4"),
            "anthropic/claude-haiku-4"
        );
        // Non-Anthropic bare ids pass through.
        assert_eq!(normalize_model_id("gpt-4.1-nano"), "gpt-4.1-nano");
    }

    #[test]
    fn fresh_install_defaults_are_priced() {
        for id in ["anthropic/claude-haiku-5.5", "openai/gpt-6-luna"] {
            let info = get_model_info(id).unwrap_or_else(|| panic!("{id} is not in the registry"));
            assert!(info.input_cost_per_million > 0.0, "{id}");
        }
    }

    #[test]
    fn claude_sonnet_5_is_metered_at_list_price_and_flat_on_a_subscription() {
        use crate::cost::{CostSource, ProviderClass, Usage, price_call};
        let usage = Usage {
            input: 1_000_000,
            output: 1_000_000,
            ..Usage::default()
        };
        let metered = price_call(ProviderClass::Metered, "claude-sonnet-5", &usage);
        assert_eq!(metered.source, CostSource::Table);
        assert!((metered.usd - 12.0).abs() < 0.001);
        let flat = price_call(ProviderClass::Flat, "claude-sonnet-5", &usage);
        assert_eq!((flat.source, flat.usd), (CostSource::Flat, 0.0));
        // A Copilot allowance keeps an estimate at the same list price.
        let allowance = price_call(ProviderClass::Allowance, "claude-sonnet-5", &usage);
        assert_eq!(allowance.source, CostSource::Estimate);
        assert!((allowance.usd - 12.0).abs() < 0.001);
    }

    #[test]
    fn anthropic_api_ids_price_like_their_dotted_registry_entries() {
        // What the Messages API reports and the ledger records for each 5.5 model.
        for (api_id, input) in [
            ("claude-haiku-5-5", 0.10),
            ("claude-sonnet-5-5", 2.0),
            ("claude-opus-5-5", 4.0),
        ] {
            let info = get_model_info(api_id).unwrap_or_else(|| panic!("{api_id} is unpriced"));
            assert_eq!(info.input_cost_per_million, input, "{api_id}");
        }
        // A one-part version is not rewritten.
        assert_eq!(dotted_claude_version("anthropic/claude-sonnet-5"), None);
    }

    #[test]
    fn get_model_info_resolves_dated_anthropic_snapshot() {
        // A raw snapshot the Anthropic API reports must price like the canonical
        // registry entry rather than falling through to the $0 unknown path.
        let info = get_model_info("claude-sonnet-4-6-20260514")
            .expect("dated snapshot should resolve via normalization");
        assert_eq!(info.id, "anthropic/claude-sonnet-4-6");
        assert_eq!(info.input_cost_per_million, 3.0);

        // And the cost helper agrees for the dated id.
        let cost = calculate_cost_with_cache("claude-sonnet-4-6-20260514", 1_000_000, 0, 0, 0);
        assert!((cost - 3.0).abs() < 0.001);

        // Genuinely unknown models still price at zero.
        assert!(get_model_info("totally-made-up-model").is_none());
    }

    #[test]
    fn get_model_info_resolves_provider_qualified_first_party_ids() {
        // `openai/gpt-5.4` must resolve to the bare `gpt-5.4` registry entry —
        // the provider prefix is stripped for first-party vendors.
        let gpt = get_model_info("openai/gpt-5.4")
            .expect("openai/gpt-5.4 should resolve to the bare gpt-5.4 entry");
        assert_eq!(gpt.id, "gpt-5.4");
        assert_eq!(gpt.input_cost_per_million, 2.50);
        assert_eq!(gpt.output_cost_per_million, 15.0);
        // Cost is non-zero for the qualified id.
        let cost = calculate_cost("openai/gpt-5.4", 1_000_000, 1_000_000);
        assert!((cost - 17.50).abs() < 0.001);

        // An already-canonical anthropic id resolves by exact match.
        let claude = get_model_info("anthropic/claude-sonnet-4-6")
            .expect("anthropic/claude-sonnet-4-6 is a registry key");
        assert_eq!(claude.id, "anthropic/claude-sonnet-4-6");
        assert_eq!(claude.input_cost_per_million, 3.0);

        // A google-qualified id resolves by exact match too.
        let gemini =
            get_model_info("google/gemini-2.5-pro").expect("google/gemini-2.5-pro is a key");
        assert_eq!(gemini.id, "google/gemini-2.5-pro");
    }

    #[test]
    fn get_model_info_reverse_resolves_bare_first_party_ids() {
        // The registry stores `openai/gpt-4.1` prefixed; a bare `gpt-4.1` query
        // must still resolve by adding the first-party prefix.
        let info =
            get_model_info("gpt-4.1").expect("bare gpt-4.1 should resolve to openai/gpt-4.1");
        assert_eq!(info.id, "openai/gpt-4.1");

        // A dated bare snapshot resolves through date-strip + prefix-add.
        let dated = get_model_info("gpt-5.4-20260101")
            .expect("dated bare gpt-5.4 snapshot should resolve to gpt-5.4");
        assert_eq!(dated.id, "gpt-5.4");
    }

    #[test]
    fn openrouter_community_prefixes_are_never_stripped() {
        // A community `vendor/model` id resolves only by its exact (prefixed) key.
        let m2 = get_model_info("minimax/minimax-m2.7").expect("community id resolves exactly");
        assert_eq!(m2.id, "minimax/minimax-m2.7");

        // Crucially, a community prefix must NOT be stripped: `minimax/gpt-5.4`
        // is unknown and must price at zero rather than aliasing to `gpt-5.4`.
        assert!(
            get_model_info("minimax/gpt-5.4").is_none(),
            "community vendor prefix must not be stripped into a first-party model"
        );
        assert_eq!(calculate_cost("minimax/gpt-5.4", 1_000, 1_000), 0.0);

        // An unknown model under a first-party prefix also stays zero.
        assert!(get_model_info("openai/nonexistent-model").is_none());
    }
}
