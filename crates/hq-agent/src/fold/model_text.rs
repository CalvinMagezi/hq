//! Reading what a model wrote back when it was asked for plain labelled lines.
//!
//! The rules ask for plain text, but some models put a label in bold or make it a heading
//! (`**LINE:** ...`, `## Open objectives:`) and start lists with other marks than the one asked for.
//! Read strictly, such an answer is lost without a word, or its marks end up on a card.

/// What Markdown may put before or around a label.
const MARKS: [char; 7] = ['#', '*', '_', '>', '`', '-', '•'];

/// The text after `label` (given without its colon) when this line starts with it, whatever
/// Markdown is around the label. Upper and lower case are the same.
pub fn after_label<'a>(line: &'a str, label: &str) -> Option<&'a str> {
    let line = line.trim_start_matches(|c: char| c.is_whitespace() || MARKS.contains(&c));
    let head = line.get(..label.len())?;
    if !head.eq_ignore_ascii_case(label) {
        return None;
    }
    let bold = |c: char| c == '*' || c == '_';
    let after = line[label.len()..]
        .trim_start_matches(bold)
        .strip_prefix(':')?;
    let text = after.trim_start_matches(bold).trim();
    // `**LINE: all of it in bold**`: the closing marks have nothing left to close.
    Some(if text.contains("**") && text.matches("**").count() == 1 {
        text.trim_end_matches('*').trim_end()
    } else {
        text
    })
}

/// The text of a list entry (`- `, `* `, `• `), or `None` for any other line.
pub fn bullet(line: &str) -> Option<&str> {
    let line = line.trim();
    ["- ", "* ", "• "]
        .iter()
        .find_map(|mark| line.strip_prefix(mark))
        .map(str::trim)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_label_is_found_through_the_markdown_a_model_adds() {
        for line in [
            "LINE: waiting on the quote",
            "  line: waiting on the quote  ",
            "**LINE:** waiting on the quote",
            "**LINE**: waiting on the quote",
            "**LINE: waiting on the quote**",
            "## LINE: waiting on the quote",
            "- `LINE: waiting on the quote",
        ] {
            assert_eq!(
                after_label(line, "LINE"),
                Some("waiting on the quote"),
                "{line}"
            );
        }
        assert_eq!(
            after_label("**Open objectives:**", "Open objectives"),
            Some("")
        );
        assert_eq!(
            after_label("LINE: pay **UGX 200,000** now", "LINE"),
            Some("pay **UGX 200,000** now")
        );
        for line in ["LINES: x", "the LINE: x", "LINE x", "", "é"] {
            assert_eq!(after_label(line, "LINE"), None, "{line}");
        }
    }

    #[test]
    fn a_list_entry_is_read_whatever_its_mark() {
        for line in ["- call Sarah", " * call Sarah ", "• call Sarah"] {
            assert_eq!(bullet(line), Some("call Sarah"), "{line}");
        }
        assert_eq!(bullet("call Sarah"), None);
        assert_eq!(bullet("**Decisions:**"), None);
    }
}
