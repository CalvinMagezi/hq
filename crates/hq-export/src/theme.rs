//! Look of an exported document: accent colour, font and footer text.

use std::sync::Arc;

use hq_convert::brand::BrandKit;

use crate::brand_look::BrandLook;
use crate::layout::Layout;

pub const DEFAULT_ACCENT: &str = "#1f4e79";

/// Everything a writer needs to style a document. Values are validated on the
/// way in, so a writer can place them in its output without further escaping
/// worries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Theme {
    /// `#rgb`, `#rrggbb` or `#rrggbbaa`.
    pub accent: String,
    /// Preferred body font family. Falls back to the built-in fonts when absent.
    pub font: Option<String>,
    /// Short text printed in the footer, usually the brand name.
    pub footer: String,
    /// Word and PDF: a table of contents after the title, over heading levels 1 to 3.
    pub toc: bool,
    /// Word and PDF: plain text printed in the page header. Empty for none.
    pub header: String,
    /// PDF only: pages are A4 on their side, for a sheet or any note with wide tables.
    pub landscape: bool,
    /// A cover page before the document: the title, then these lines, separated by `|`. `None`
    /// for no cover page; `Some("")` for a cover with only the title.
    pub cover: Option<String>,
    /// Word and PDF: a letter, a one-pager or an ordinary document.
    pub layout: Layout,
    /// The brand the file is made for: its logo, colours and title style.
    pub brand: Option<Arc<BrandLook>>,
}

impl Default for Theme {
    fn default() -> Self {
        Theme {
            accent: DEFAULT_ACCENT.to_owned(),
            font: None,
            footer: String::new(),
            toc: false,
            header: String::new(),
            landscape: false,
            cover: None,
            layout: Layout::Document,
            brand: None,
        }
    }
}

impl Theme {
    /// The page header as one line of at most 200 characters, `None` when there is none.
    pub fn header_line(&self) -> Option<String> {
        let line: String = self
            .header
            .chars()
            .filter(|c| !c.is_control())
            .take(200)
            .collect();
        let line = line.trim();
        (!line.is_empty()).then(|| line.to_string())
    }

    /// The lines a cover page prints under the title: the cover text split on `|`, trimmed, with
    /// control characters dropped and at most four lines of 120 characters.
    pub fn cover_lines(&self) -> Vec<String> {
        self.cover
            .as_deref()
            .unwrap_or_default()
            .split('|')
            .map(|l| {
                l.chars()
                    .filter(|c| !c.is_control())
                    .take(120)
                    .collect::<String>()
                    .trim()
                    .to_string()
            })
            .filter(|l| !l.is_empty())
            .take(4)
            .collect()
    }
}

impl Theme {
    pub fn from_brand(brand: &BrandKit) -> Self {
        Self::branded(Arc::new(BrandLook::from_kit(brand)))
    }

    /// The look of every file made for `brand`. The accent is its readable dark colour.
    pub fn branded(brand: Arc<BrandLook>) -> Self {
        Theme {
            accent: format!("#{}", brand.strong),
            font: brand.font.clone(),
            footer: brand.name.clone(),
            brand: Some(brand),
            ..Theme::default()
        }
    }

    /// Twentieths of a point the widest usual character (a digit) takes at `points`: `plain` for
    /// the house font, more for a brand's font, which may be wider.
    pub(crate) fn char_twips(&self, plain: f64, points: f64) -> f64 {
        const BRAND_FONT_EM: f64 = 0.6;
        match &self.font {
            Some(_) => plain.max(BRAND_FONT_EM * points * 20.0),
            None => plain,
        }
    }

    /// The foot of a one-pager: how to reach the company on one line, else the footer text.
    pub(crate) fn foot_line(&self) -> String {
        match self.brand.as_ref().filter(|b| !b.contact.is_empty()) {
            Some(b) => b.contact.join("  |  "),
            None => self.footer.clone(),
        }
    }

    /// The colour of the document title, `#rrggbb`: the brand's own colour, else the accent.
    pub fn title_color(&self) -> String {
        self.brand
            .as_ref()
            .map_or_else(|| self.accent.clone(), |b| format!("#{}", b.title_color()))
    }
}

/// A colour written as `#rgb`, `#rrggbb`, `rgb` or `rrggbb` as six uppercase hex digits with no
/// `#`, the form the Office file formats take. `None` for anything else.
pub fn hex6(value: &str) -> Option<String> {
    let digits = value.trim().trim_start_matches('#');
    if !digits.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    match digits.len() {
        3 => Some(
            digits
                .chars()
                .flat_map(|c| [c, c])
                .collect::<String>()
                .to_ascii_uppercase(),
        ),
        6 => Some(digits.to_ascii_uppercase()),
        _ => None,
    }
}

/// `hex` mixed with white: `share` 0.0 is the colour, 1.0 is white. For the pale fill behind a
/// banded row or a total row. `hex` must be six hex digits (see [`hex6`]).
pub fn tint(hex: &str, share: f64) -> String {
    let channel = |i: usize| {
        let v = u8::from_str_radix(hex.get(i..i + 2).unwrap_or("00"), 16).unwrap_or(0);
        (f64::from(v) + (255.0 - f64::from(v)) * share.clamp(0.0, 1.0)).round() as u8
    };
    format!("{:02X}{:02X}{:02X}", channel(0), channel(2), channel(4))
}

/// WCAG contrast of white text on `hex`: 21 for black, 1 for white. Below 3 white text is hard to
/// read on that colour.
pub fn contrast_with_white(hex: &str) -> f64 {
    let lin = |i: usize| {
        let v = f64::from(u8::from_str_radix(hex.get(i..i + 2).unwrap_or("00"), 16).unwrap_or(0))
            / 255.0;
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let luminance = 0.2126 * lin(0) + 0.7152 * lin(2) + 0.0722 * lin(4);
    1.05 / (luminance + 0.05)
}

pub(crate) fn clean_name(value: &str) -> Option<String> {
    let name: String = value
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, ' ' | '-'))
        .collect();
    let name = name.trim().to_owned();
    (!name.is_empty()).then_some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_are_normalised_tinted_and_judged_for_white_text() {
        assert_eq!(hex6("#1f4e79").as_deref(), Some("1F4E79"));
        assert_eq!(hex6("0b6").as_deref(), Some("00BB66"));
        assert!(hex6("green").is_none() && hex6("#12345").is_none());
        assert!(hex6("#12\") + x").is_none());
        assert_eq!(tint("000000", 0.5), "808080");
        assert_eq!(tint("1F4E79", 1.0), "FFFFFF");
        assert!(contrast_with_white("1F4E79") > 7.0);
        assert!(
            contrast_with_white("F5D90A") < 3.0,
            "a pale yellow cannot carry white text"
        );
    }

    #[test]
    fn font_names_lose_markup_characters() {
        assert_eq!(clean_name("Poppins").as_deref(), Some("Poppins"));
        assert_eq!(clean_name("Evil\"); #x(").as_deref(), Some("Evil x"));
        assert!(clean_name("\"();").is_none());
    }
}
