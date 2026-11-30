//! The one check every shown piece of pack text goes through (app name and strings).

/// Format (Cf), line and paragraph separator (Zl, Zp) code points, as inclusive ranges.
const INVISIBLE: &[(u32, u32)] = &[
    (0x00AD, 0x00AD),
    (0x0600, 0x0605),
    (0x061C, 0x061C),
    (0x06DD, 0x06DD),
    (0x070F, 0x070F),
    (0x0890, 0x0891),
    (0x08E2, 0x08E2),
    (0x180E, 0x180E),
    (0x200B, 0x200F),
    (0x2028, 0x202E),
    (0x2060, 0x206F),
    (0xFEFF, 0xFEFF),
    (0xFFF9, 0xFFFB),
    (0x110BD, 0x110BD),
    (0x110CD, 0x110CD),
    (0x13430, 0x1343F),
    (0x1BCA0, 0x1BCA3),
    (0x1D173, 0x1D17A),
    (0xE0001, 0xE0001),
    (0xE0020, 0xE007F),
];

/// A control character or one that draws nothing or changes text direction.
pub fn is_hidden(c: char) -> bool {
    let u = u32::from(c);
    c.is_control() || INVISIBLE.iter().any(|&(lo, hi)| (lo..=hi).contains(&u))
}

/// Why `s` may not be shown, if it may not. `max_chars` is the length limit and `over` its wording.
pub fn text_problem(s: &str, max_chars: usize, over: &'static str) -> Option<&'static str> {
    if s.chars().all(|c| c.is_whitespace() || is_hidden(c)) {
        Some("is empty")
    } else if s.chars().count() > max_chars {
        Some(over)
    } else if s.chars().any(is_hidden) {
        Some("has a control character")
    } else if s
        .replace('\u{FF1A}', ":")
        .replace('\u{FF0F}', "/")
        .contains("//")
    {
        Some("has a link")
    } else if s.contains('%') {
        Some("has a percent sign")
    } else {
        None
    }
}
