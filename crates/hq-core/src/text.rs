//! Char-safe truncation shared by every crate that clips text for display or prompts.

/// The first `max` characters of `s`, borrowed. Never splits a UTF-8 character.
pub fn truncate_chars(s: &str, max: usize) -> &str {
    match s.char_indices().nth(max) {
        Some((cut, _)) => &s[..cut],
        None => s,
    }
}

/// The first `max` characters of `s`, followed by `suffix` only when something was cut.
pub fn truncate_chars_with(s: &str, max: usize, suffix: &str) -> String {
    let kept = truncate_chars(s, max);
    if kept.len() == s.len() {
        return s.to_string();
    }
    format!("{kept}{suffix}")
}

/// At most `max` characters of `s` in all: whole when it fits, else cut one short and ended
/// with an ellipsis.
pub fn truncate_chars_ellipsis(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    format!("{}…", truncate_chars(s, max.saturating_sub(1)))
}

/// The longest ending [`short_file_name`] keeps, in bytes: `.numbers` and the like, but not the
/// second half of a sentence with a full stop in it.
const MAX_ENDING_BYTES: usize = 12;

/// `name` cut to `max_bytes` with its ending (`.pdf`) kept, since the ending is what says how to
/// read the file. File systems limit a name in bytes, so letters of two bytes or more count so.
pub fn short_file_name(name: &str, max_bytes: usize) -> String {
    if name.len() <= max_bytes {
        return name.to_string();
    }
    let ending = name
        .rfind('.')
        .filter(|at| *at > 0)
        .map(|at| &name[at..])
        .filter(|e| (2..=MAX_ENDING_BYTES.min(max_bytes)).contains(&e.len()) && !e.contains(' '))
        .unwrap_or("");
    let mut cut = max_bytes - ending.len();
    while !name.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}{ending}", name[..cut].trim_end())
}

/// `s` with every character that shows as nothing, or that turns the reading direction, written out
/// as `[U+202E]`. For text the owner decides by: what they read is then what is there. Line breaks
/// and tabs stay, and so does the joiner inside an emoji.
pub fn show_hidden(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    let mut before = ' ';
    while let Some(c) = chars.next() {
        let in_emoji = c == '\u{200d}'
            && before as u32 >= 0x2190
            && chars.peek().is_some_and(|next| *next as u32 >= 0x2190);
        if is_hidden(c) && !in_emoji {
            out.push_str(&format!("[U+{:04X}]", c as u32));
        } else {
            out.push(c);
        }
        before = c;
    }
    out
}

/// Whether a character shows as nothing or turns the reading direction.
fn is_hidden(c: char) -> bool {
    (c.is_control() && c != '\n' && c != '\t')
        || matches!(
            c,
            '\u{ad}'
                | '\u{34f}'
                | '\u{61c}'
                | '\u{115f}'
                | '\u{1160}'
                | '\u{180e}'
                | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{3164}'
                | '\u{feff}'
                | '\u{ffa0}'
                | '\u{fff9}'..='\u{fffb}'
                | '\u{e0000}'..='\u{e0fff}'
        )
}

/// Cut tool output to `max_bytes` on a char boundary and append the truncation note.
///
/// `hint` lands inside the note's brackets, so a caller can add guidance.
pub fn truncate_output(output: &str, max_bytes: usize, hint: &str) -> String {
    if output.len() <= max_bytes {
        return output.to_string();
    }
    let kept = &output[..output.floor_char_boundary(max_bytes)];
    format!(
        "{kept}\n\n[Output truncated at 50KB ({} bytes total){hint}]",
        output.len()
    )
}

/// `%41` and the like turned back into characters. Text that is not valid UTF-8 once decoded is
/// returned as it came.
pub fn percent_decode(s: &str) -> String {
    if !s.contains('%') {
        return s.to_string();
    }
    let digit = |c: Option<&u8>| char::from(*c?).to_digit(16);
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let (Some(h), Some(l)) = (digit(b.get(i + 1)), digit(b.get(i + 2)))
        {
            out.push((h * 16 + l) as u8);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| s.to_string())
}

/// "1 file", "3 files": `n` with the word for it, in the plural (an added `s`) unless `n` is one.
pub fn counted(n: usize, word: &str) -> String {
    format!("{n} {word}{}", if n == 1 { "" } else { "s" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_file_name_keeps_its_ending() {
        assert_eq!(short_file_name("a.pdf", 10), "a.pdf");
        assert_eq!(short_file_name("quarterly report.pdf", 12), "quarterl.pdf");
        assert_eq!(short_file_name("quarterly report.pdf", 14), "quarterly.pdf");
        assert_eq!(short_file_name(&"é".repeat(9), 5), "éé");
        assert_eq!(short_file_name("ééé.md", 6), "é.md");
        // No ending, or a full stop in the middle of a sentence.
        assert_eq!(short_file_name("abcdefgh", 4), "abcd");
        assert_eq!(
            short_file_name("Paid it. See the other one", 10),
            "Paid it. S"
        );
        assert_eq!(short_file_name(".abcdefgh", 4), ".abc");
    }

    #[test]
    fn hidden_characters_are_written_out_and_ordinary_text_is_left_alone() {
        assert_eq!(show_hidden("pay\u{202e}moc"), "pay[U+202E]moc");
        assert_eq!(
            show_hidden("a\u{200b}b\u{e0041}\r"),
            "a[U+200B]b[U+E0041][U+000D]"
        );
        assert_eq!(show_hidden("a\u{200d}b"), "a[U+200D]b");
        for plain in [
            "two lines\n\tand a tab",
            "caf\u{e9} \u{1f469}\u{200d}\u{1f4bb} \u{2764}\u{fe0f}",
            "\u{0645}\u{0631}\u{062d}\u{0628}\u{0627}",
        ] {
            assert_eq!(show_hidden(plain), plain);
        }
    }

    #[test]
    fn truncate_chars_counts_characters_not_bytes() {
        assert_eq!(truncate_chars("héllo wörld", 5), "héllo");
        assert_eq!(truncate_chars("中文中文", 3), "中文中");
        assert_eq!(truncate_chars("🦀🦀", 1), "🦀");
    }

    #[test]
    fn truncate_chars_returns_short_text_whole() {
        assert_eq!(truncate_chars("héllo", 5), "héllo");
        assert_eq!(truncate_chars("héllo", 50), "héllo");
        assert_eq!(truncate_chars("", 3), "");
        assert_eq!(truncate_chars("abc", 0), "");
    }

    #[test]
    fn percent_decode_reads_escapes_and_leaves_the_rest() {
        assert_eq!(percent_decode("a%20b%c3%A9"), "a bé");
        assert_eq!(percent_decode("%61bc%2"), "abc%2");
        assert_eq!(percent_decode("100% %+f %zz"), "100% %+f %zz");
        assert_eq!(percent_decode("%ff"), "%ff");
    }

    #[test]
    fn truncate_chars_with_only_suffixes_when_cut() {
        assert_eq!(truncate_chars_with("héllo", 5, "..."), "héllo");
        assert_eq!(truncate_chars_with("héllo wörld", 7, "…"), "héllo w…");
    }

    #[test]
    fn truncate_chars_ellipsis_never_exceeds_max() {
        assert_eq!(truncate_chars_ellipsis("héllo", 10), "héllo");
        assert_eq!(truncate_chars_ellipsis("héllo", 5), "héllo");
        assert_eq!(truncate_chars_ellipsis("héllo wörld", 5), "héll…");
        assert_eq!(truncate_chars_ellipsis("abc", 0), "…");
    }

    #[test]
    fn counted_is_plural_unless_there_is_one() {
        let said = [0, 1, 2].map(|n| counted(n, "file"));
        assert_eq!(said, ["0 files", "1 file", "2 files"]);
    }

    #[test]
    fn truncate_output_keeps_a_char_boundary_and_the_note() {
        let output = "€".repeat(30);
        let cut = truncate_output(&output, 50, ". Hint.");
        assert!(cut.starts_with(&"€".repeat(16)));
        assert!(cut.ends_with("[Output truncated at 50KB (90 bytes total). Hint.]"));
        assert_eq!(truncate_output("short", 50, ""), "short");
    }
}
