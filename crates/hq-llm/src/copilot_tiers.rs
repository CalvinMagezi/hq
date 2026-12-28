//! Copilot's two context sizes. `GET /models` only reports them to a client that says which API
//! version it speaks; without that it answers with the default size alone, so a model that takes a
//! million tokens looks like it takes a fraction of that.

use serde_json::Value;

/// The API version that makes Copilot report each model's sizes under `billing.token_prices`.
/// Only for the Copilot API: `api.github.com` checks this header against its own versions.
pub(crate) const COPILOT_API_VERSION: &str = "2026-08-01";
pub(crate) const API_VERSION_HEADER: &str = "X-GitHub-Api-Version";

/// The prompt tokens each tier takes, from one catalog entry.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Tiers {
    /// The default size's prompt limit, `None` when the entry lists no tiers.
    pub default: Option<u64>,
    /// The long size's, only when it is larger than the default one.
    pub long: Option<u64>,
    /// The long size is priced above the default one per input token.
    pub long_costs_more: bool,
}

/// Read the tiers of one `/models` entry.
pub(crate) fn tiers_of(entry: &Value) -> Tiers {
    let prices = entry.pointer("/billing/token_prices");
    let tier = |name: &str| prices.and_then(|p| p.get(name));
    let max = |name: &str| {
        let t = tier(name)?;
        ["max_prompt_tokens", "context_max"]
            .iter()
            .find_map(|key| t.get(key).and_then(Value::as_u64))
            .filter(|n| *n > 0)
    };
    let price = |name: &str| tier(name)?.get("input_price").and_then(Value::as_f64);
    let default = max("default");
    let long = max("long_context").filter(|long| default.is_some_and(|d| *long > d));
    let long_costs_more = long.is_some()
        && matches!((price("default"), price("long_context")), (Some(d), Some(l)) if l > d);
    Tiers {
        default,
        long,
        long_costs_more,
    }
}

/// Add what a chat request needs when the owner put `model` on its long size.
pub(crate) fn say_long_context(
    builder: reqwest::RequestBuilder,
    model: &str,
) -> reqwest::RequestBuilder {
    if hq_core::config::long_context_on(&hq_core::config::long_context_path(), model) {
        builder.header(API_VERSION_HEADER, COPILOT_API_VERSION)
    } else {
        builder
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn entry(default: Value, long: Value) -> Value {
        json!({"billing": {"token_prices": {"batch_size": 1_000_000, "default": default, "long_context": long}}})
    }

    #[test]
    fn both_sizes_are_read_and_a_dearer_long_one_says_so() {
        let t = tiers_of(&entry(
            json!({"max_prompt_tokens": 272_000, "input_price": 200}),
            json!({"max_prompt_tokens": 922_000, "input_price": 400}),
        ));
        assert_eq!((t.default, t.long), (Some(272_000), Some(922_000)));
        assert!(t.long_costs_more);
    }

    #[test]
    fn the_same_price_is_not_called_dearer_and_context_max_is_read_too() {
        let t = tiers_of(&entry(
            json!({"context_max": 200_000, "input_price": 200}),
            json!({"context_max": 936_000, "input_price": 200}),
        ));
        assert_eq!((t.default, t.long), (Some(200_000), Some(936_000)));
        assert!(!t.long_costs_more);
    }

    #[test]
    fn no_tiers_and_a_long_size_no_larger_offer_nothing_extra() {
        assert_eq!(tiers_of(&json!({})), Tiers::default());
        let t = tiers_of(&entry(
            json!({"max_prompt_tokens": 200_000}),
            json!({"max_prompt_tokens": 200_000}),
        ));
        assert_eq!((t.default, t.long), (Some(200_000), None));
    }
}
