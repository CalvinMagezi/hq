//! Token counts for context assembly.
//!
//! Every count is an estimate: `count_tokens_fast` (bytes / 3.5) plus a 10% margin, so a
//! frame assembled on it stays inside the model's window. HQ used to count exactly with
//! OpenAI's cl100k and o200k tables, but cl100k was applied to every model (Claude, Gemini
//! and the rest, where it is an estimate too), o200k was never chosen, and the tables cost
//! 5 MB of binary and up to 76 MB of memory once loaded. That memory matters on a phone.

use super::cache_strategy::TokenizerDict;
use hq_core::tokens::count_tokens_fast;

/// Safety factor (10%) so an estimate errs on the side of a smaller frame.
const DRIFT_SAFETY_FACTOR: f64 = 1.10;

/// Estimated tokens in `text`, with the safety margin. The same text always gives the same
/// count. `dict` names the model's tokenizer and is kept for callers; every dictionary gets
/// the same estimate today.
pub fn count_tokens_deterministic(text: &str, _dict: TokenizerDict) -> usize {
    (count_tokens_fast(text) as f64 * DRIFT_SAFETY_FACTOR).ceil() as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estimate_has_a_margin_over_the_fast_count() {
        let text = "The quick brown fox jumps over the lazy dog. ".repeat(20);
        let fast = count_tokens_fast(&text);
        let counted = count_tokens_deterministic(&text, TokenizerDict::Cl100kBase);
        assert!(counted > fast, "{counted} should exceed {fast}");
        assert_eq!(
            counted,
            count_tokens_deterministic(&text, TokenizerDict::Claude)
        );
    }

    #[test]
    fn empty_text_is_zero() {
        assert_eq!(count_tokens_deterministic("", TokenizerDict::O200kBase), 0);
    }
}
