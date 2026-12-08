//! Whether a skill's hint appears in a piece of text. Shared by the live hint index and by skill
//! fixtures, which use the same rule on purpose.

fn is_word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Check if `hint` appears at a word boundary in `text`.
///
/// Prevents "test" from matching "latest" or "contest", and "minutes" from matching the argument
/// name `in_minutes` or `every_minutes` (a tool call is scanned as text, so a name like that would
/// send the model to the office skill for every reminder). An underscore joins words here.
/// Multi-word hints like "dark mode" are matched as a phrase.
pub(crate) fn word_boundary_match(text: &str, hint: &str) -> bool {
    let mut start = 0;
    let text_bytes = text.as_bytes();
    let hint_len = hint.len();

    while let Some(pos) = text[start..].find(hint) {
        let abs_pos = start + pos;
        let before_ok = abs_pos == 0 || !is_word_byte(text_bytes[abs_pos - 1]);
        let after_pos = abs_pos + hint_len;
        let after_ok = after_pos >= text.len() || !is_word_byte(text_bytes[after_pos]);

        if before_ok && after_ok {
            return true;
        }
        start = abs_pos + 1;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::word_boundary_match;

    #[test]
    fn a_word_inside_a_longer_one_does_not_match() {
        assert!(!word_boundary_match("get the latest", "test"));
        assert!(word_boundary_match("run a test now", "test"));
    }

    #[test]
    fn an_argument_name_does_not_match_a_hint_it_contains() {
        // `remind_create` and `routine` take `in_minutes` and `every_minutes`; the hint "minutes"
        // belongs to the office skill and must not fire on them.
        assert!(!word_boundary_match(
            r#"remind_create {"in_minutes":2}"#,
            "minutes"
        ));
        assert!(!word_boundary_match(
            r#"routine {"every_minutes":15}"#,
            "minutes"
        ));
        assert!(word_boundary_match(
            "write the minutes of the meeting",
            "minutes"
        ));
        assert!(word_boundary_match(r#"{"minutes":"x"}"#, "minutes"));
        // A hint that is itself a tool name still matches the whole name.
        assert!(word_boundary_match(
            "finance_import_messages {}",
            "finance_import_messages"
        ));
    }
}
