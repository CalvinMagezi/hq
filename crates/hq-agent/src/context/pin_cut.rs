//! Cutting a pinned note that is too long to ride whole in the prompt.

use super::cache_strategy::TokenizerDict;
use super::token_count::count_tokens_deterministic;

/// The most of one pinned note that goes into the prompt.
const PIN_TOKENS: usize = 1500;

/// The start of `text` that fits, and, when something was left out, the line that says how much
/// and where to read on.
pub(super) fn cut<'a>(path: &str, text: &'a str, dict: TokenizerDict) -> (&'a str, Option<String>) {
    if count_tokens_deterministic(text, dict) <= PIN_TOKENS {
        return (text, None);
    }
    let (mut end, mut lines, mut tokens) = (0, 0, 0);
    for line in text.split_inclusive('\n') {
        tokens += count_tokens_deterministic(line, dict);
        if tokens > PIN_TOKENS {
            break;
        }
        end += line.len();
        lines += 1;
    }
    // A first line longer than the whole allowance is cut inside itself.
    if end == 0 {
        end = hq_core::text::truncate_chars(text, PIN_TOKENS * 2).len();
    }
    let head = &text[..end];
    let note = format!(
        "[CUT HERE: the {shown} characters above are only the start of this pinned note, which has \
         {total}. You have not seen the rest. Call `vault_read` with path `{path}` and \
         start_line={next} for it.]",
        shown = head.chars().count(),
        total = text.chars().count(),
        next = lines + 1,
    );
    (head, Some(note))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DICT: TokenizerDict = TokenizerDict::Claude;

    #[test]
    fn a_short_pin_is_whole() {
        let text = "one\n\ntwo\n";
        assert_eq!(cut("Notebooks/a.md", text, DICT), (text, None));
    }

    #[test]
    fn a_long_pin_keeps_its_lines_and_says_where_to_read_on() {
        let text: String = (1..=600)
            .map(|n| format!("- heron count line {n}\n\n"))
            .collect();
        let (head, note) = cut("Notebooks/a.md", &text, DICT);
        assert!(text.starts_with(head) && head.ends_with('\n'));
        let next = head.lines().count() + 1;
        let note = note.unwrap();
        assert!(note.contains(&format!("start_line={next}")), "{note}");
        assert!(note.contains(&format!("which has {}", text.chars().count())));
    }
}
