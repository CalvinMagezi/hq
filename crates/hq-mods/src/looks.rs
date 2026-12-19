//! Two small checks a mod's colors and wording go through: a color string to bytes with the WCAG
//! contrast ratio, and "is this character invisible". They were borrowed from `hq-pack`, which is
//! parked (not in the workspace) until something loads a pack.

/// `#RRGGBB` (exactly six hex digits, nothing else) to bytes.
pub fn parse_hex(s: &str) -> Option<[u8; 3]> {
    let b = s.as_bytes();
    if b.len() != 7 || b[0] != b'#' || !b[1..].iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    let v = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).ok();
    Some([v(1)?, v(3)?, v(5)?])
}

fn linear(c: u8) -> f64 {
    let s = f64::from(c) / 255.0;
    if s <= 0.03928 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

fn luminance(c: [u8; 3]) -> f64 {
    0.2126 * linear(c[0]) + 0.7152 * linear(c[1]) + 0.0722 * linear(c[2])
}

/// WCAG contrast ratio, 1.0 to 21.0, whichever color is lighter.
pub fn contrast(fg: [u8; 3], bg: [u8; 3]) -> f64 {
    let (a, b) = (luminance(fg), luminance(bg));
    let (hi, lo) = if a > b { (a, b) } else { (b, a) };
    (hi + 0.05) / (lo + 0.05)
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_ratios() {
        assert!((contrast([0; 3], [255; 3]) - 21.0).abs() < 1e-9);
        assert!((contrast([119, 119, 119], [255; 3]) - 4.478).abs() < 0.01);
    }

    #[test]
    fn hex_is_exact() {
        assert_eq!(parse_hex("#0a0B0c"), Some([10, 11, 12]));
        for bad in [
            "", "#fff", "red", "#00000", "#0000000", "000000", "#00000g", "#000000;", "#+00000",
        ] {
            assert_eq!(parse_hex(bad), None, "{bad}");
        }
    }

    #[test]
    fn controls_and_invisible_characters_are_hidden() {
        for c in [
            '\u{0}',
            '\n',
            '\u{200B}',
            '\u{202E}',
            '\u{FEFF}',
            '\u{E0020}',
        ] {
            assert!(is_hidden(c), "{c:?}");
        }
        assert!(!is_hidden('a') && !is_hidden('é') && !is_hidden(' '));
    }
}
