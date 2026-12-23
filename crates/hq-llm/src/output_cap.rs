//! What a caller's output limit becomes on the wire.
//!
//! A caller sets a limit for the text it wants back: 40 tokens for a title, 2,000 for a summary.
//! Services count a model's thinking against the same limit, so a model that thinks could spend all
//! of it before the first word and answer with nothing, which was paid for and then asked again.

/// Added to a caller's limit for the thinking that comes before the text. A ceiling, not a cost:
/// only what the model writes is billed.
const THINKING_ROOM: u32 = 8_000;

/// Families that answer without thinking first. Anything else, a model not known yet included, may.
const PLAIN: &[&str] = &["gpt-3", "gpt-4", "claude-3", "llama", "gemma", "mixtral"];

/// `limit` as it should be sent for `model`.
pub(crate) fn on_wire(model: &str, limit: Option<u32>) -> Option<u32> {
    let model = model.to_ascii_lowercase();
    let plain = PLAIN.iter().any(|p| model.contains(p));
    limit.map(|l| if plain { l } else { l + THINKING_ROOM })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_that_thinks_gets_room_for_it() {
        assert_eq!(on_wire("gemini-4-neon", Some(2_000)), Some(10_000));
        assert_eq!(on_wire("openai/gpt-6-luna", Some(40)), Some(8_040));
        assert_eq!(on_wire("gpt-4o-mini", Some(40)), Some(40));
        assert_eq!(on_wire("claude-3-haiku", Some(4_096)), Some(4_096));
        assert_eq!(on_wire("gemini-4-neon", None), None);
    }
}
