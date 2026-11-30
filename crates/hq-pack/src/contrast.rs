//! Stock token values and the WCAG 2.x contrast ratio.

use std::collections::BTreeMap;

use crate::manifest::{Mode, TOKEN_NAMES};

/// Every token resolved to a color.
pub type ResolvedTokens = BTreeMap<&'static str, [u8; 3]>;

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

/// Today's values. Dark is `:root` in `aligned-ui.css` and `Mts` in `HqTheme.kt`; light starts from
/// the `[data-theme="light"]` block. `accent`, `on_accent`, `on_danger` and `mark_ground` are not
/// set by that block (accent is `--text-green` there), so their light values are chosen here to
/// pass the same contrast checks a pack faces.
pub fn stock(mode: Mode) -> ResolvedTokens {
    const ROWS: &[(&str, [u8; 3], [u8; 3])] = &[
        ("surface_000", [0x00, 0x00, 0x00], [0xF9, 0xF9, 0xF9]),
        ("surface_100", [0x23, 0x1F, 0x20], [0xFF, 0xFF, 0xFF]),
        ("surface_200", [0x32, 0x2E, 0x2F], [0xF1, 0xF2, 0xF2]),
        ("ink", [0xFF, 0xFF, 0xFF], [0x00, 0x00, 0x00]),
        ("ink_muted", [0xD0, 0xD2, 0xD3], [0x55, 0x55, 0x55]),
        ("line", [0x8A, 0x86, 0x87], [0x76, 0x76, 0x76]),
        ("hairline", [0x4A, 0x46, 0x47], [0xD0, 0xD2, 0xD3]),
        ("accent", [0x22, 0xFF, 0x37], [0x00, 0x6B, 0x1A]),
        ("on_accent", [0x00, 0x00, 0x00], [0xFF, 0xFF, 0xFF]),
        ("link", [0x00, 0xAD, 0xEE], [0x00, 0x66, 0x8F]),
        ("danger", [0xFF, 0x6B, 0x6B], [0xC4, 0x00, 0x1A]),
        ("danger_hover", [0xFF, 0x8F, 0x8F], [0xA3, 0x00, 0x16]),
        ("on_danger", [0x00, 0x00, 0x00], [0xFF, 0xFF, 0xFF]),
        ("warn", [0xFF, 0xB3, 0x00], [0x8A, 0x5A, 0x00]),
        ("mark_ground", [0x0A, 0x0A, 0x0F], [0x0A, 0x0A, 0x0F]),
    ];
    ROWS.iter()
        .filter_map(|(name, dark, light)| {
            let name = TOKEN_NAMES.iter().find(|n| *n == name)?;
            Some((*name, if mode == Mode::Light { *light } else { *dark }))
        })
        .collect()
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
    fn stock_covers_every_token_in_both_modes() {
        for mode in [Mode::Dark, Mode::Light] {
            assert_eq!(stock(mode).len(), TOKEN_NAMES.len());
        }
    }

    #[test]
    fn stock_values_pass_the_checks_a_pack_faces() {
        for mode in [Mode::Dark, Mode::Light] {
            let t = stock(mode);
            assert!(contrast(t["ink"], t["surface_000"]) >= 4.5);
            assert!(contrast(t["ink"], t["surface_100"]) >= 4.5);
            assert!(contrast(t["on_accent"], t["accent"]) >= 4.5);
            assert!(contrast(t["line"], t["surface_000"]) >= 3.0);
            for (fg, bg, min) in [
                ("ink", "surface_200", 4.5),
                ("ink_muted", "surface_000", 4.5),
                ("ink_muted", "surface_100", 4.5),
                ("on_danger", "danger", 4.5),
                ("link", "surface_000", 3.0),
                ("danger", "surface_000", 3.0),
                ("warn", "surface_000", 3.0),
            ] {
                assert!(contrast(t[fg], t[bg]) >= min, "{mode:?} {fg} on {bg}");
            }
        }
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
}
