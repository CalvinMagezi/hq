//! Colours, type and sizes. A canvas written with no colour at all still looks designed: every
//! part takes these, and markup overrides them by name (`accent`, `muted`) or hex.

/// A colour with transparency.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: f32,
}

impl Rgba {
    pub(crate) const fn rgb(hex: u32) -> Self {
        Rgba {
            r: (hex >> 16) as u8,
            g: (hex >> 8) as u8,
            b: hex as u8,
            a: 1.0,
        }
    }

    pub(crate) fn alpha(self, a: f32) -> Self {
        Rgba { a, ..self }
    }

    pub(crate) fn hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }

    /// This colour painted over an opaque one.
    pub(crate) fn over(self, under: Rgba) -> Rgba {
        let mix = |top: u8, bottom: u8| {
            (f32::from(top) * self.a + f32::from(bottom) * (1.0 - self.a)).round() as u8
        };
        Rgba {
            r: mix(self.r, under.r),
            g: mix(self.g, under.g),
            b: mix(self.b, under.b),
            a: 1.0,
        }
    }

    fn luminance(self) -> f32 {
        let channel = |c: u8| {
            let c = f32::from(c) / 255.0;
            if c <= 0.03928 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(self.r) + 0.7152 * channel(self.g) + 0.0722 * channel(self.b)
    }

    /// The WCAG contrast ratio of two opaque colours, 1 to 21.
    pub(crate) fn contrast(self, other: Rgba) -> f32 {
        let (a, b) = (self.luminance(), other.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }
}

/// The colours of one board.
#[derive(Debug, Clone)]
pub(crate) struct Theme {
    pub bg: Rgba,
    pub surface: Rgba,
    pub text: Rgba,
    pub muted: Rgba,
    pub border: Rgba,
    pub accent: Rgba,
    pub on_accent: Rgba,
    pub success: Rgba,
    pub warning: Rgba,
    pub danger: Rgba,
    pub info: Rgba,
    pub dark: bool,
    /// The brand the board is drawn in, with its corner radius and further colours.
    pub brand: Option<String>,
    pub radius: Option<f32>,
    others: Vec<Rgba>,
}

pub(crate) const DEFAULT_ACCENT: Rgba = Rgba::rgb(0x2557d6);
const WHITE: Rgba = Rgba::rgb(0xffffff);
const INK: Rgba = Rgba::rgb(0x111827);

impl Theme {
    pub(crate) fn new(dark: bool, accent: Option<Rgba>) -> Theme {
        let accent = accent.unwrap_or(if dark {
            Rgba::rgb(0x7aa2ff)
        } else {
            DEFAULT_ACCENT
        });
        let on_accent = if accent.contrast(WHITE) >= accent.contrast(INK) {
            WHITE
        } else {
            INK
        };
        let pick = |light: u32, night: u32| Rgba::rgb(if dark { night } else { light });
        Theme {
            bg: pick(0xffffff, 0x0f1117),
            surface: pick(0xf5f6f8, 0x1a1d26),
            text: pick(0x111827, 0xf2f4f8),
            muted: pick(0x5b6472, 0xa3abbb),
            border: pick(0xe1e4ea, 0x2c3140),
            success: pick(0x15703a, 0x5fd18b),
            warning: pick(0x8a5300, 0xf2b84b),
            danger: pick(0xc02626, 0xff8080),
            info: pick(0x1d5fc4, 0x7aa2ff),
            accent,
            on_accent,
            dark,
            brand: None,
            radius: None,
            others: Vec::new(),
        }
    }

    /// Puts a brand's page colours, radius and further colours on the theme. Its accent is given
    /// to [`Theme::new`]. Page colours made for a light brand are not put on a dark board.
    pub(crate) fn wear(&mut self, name: &str, brand: &crate::Brand) {
        let hex = |c: &Option<String>| c.as_deref().and_then(|c| parse_hex(c.trim()));
        self.brand = Some(name.to_string());
        self.radius = brand.radius.filter(|r| r.is_finite() && *r >= 0.0);
        self.others = std::iter::once(self.accent)
            .chain(brand.others.iter().filter_map(|c| parse_hex(c.trim())))
            .collect();
        if brand.dark != self.dark {
            return;
        }
        let (bg, text) = (hex(&brand.bg), hex(&brand.text));
        if let Some(bg) = bg {
            self.bg = bg;
        }
        if let Some(text) = text {
            self.text = text;
        }
        if bg.is_some() || text.is_some() {
            // The quieter colours are mixed from the two, so they sit with them.
            let mix = |part: f32| self.text.alpha(part).over(self.bg);
            (self.muted, self.border, self.surface) = (mix(0.68), mix(0.13), mix(0.04));
        }
        if let Some(surface) = hex(&brand.surface) {
            self.surface = surface;
        }
    }

    /// `color` made readable as small text on `under`: moved towards the theme's ink just far
    /// enough. A brand accent is rarely readable on its own tint, or on a dark page.
    pub(crate) fn readable(&self, color: Rgba, under: Rgba) -> Rgba {
        let under = under.over(self.bg);
        let toward = if under.contrast(WHITE) >= under.contrast(INK) {
            WHITE
        } else {
            INK
        };
        (0..=10)
            .map(|i| toward.alpha(i as f32 / 10.0).over(color))
            .find(|c| c.contrast(under) >= 4.6)
            .unwrap_or(toward)
    }

    /// A tint of `color` and the ink that reads on it.
    pub(crate) fn tinted(&self, color: Rgba, strength: f32) -> (Rgba, Rgba) {
        let tint = color.alpha(strength).over(self.bg);
        (tint, self.readable(color, tint))
    }

    /// A colour by name or hex. `None` when the word is neither.
    pub(crate) fn color(&self, word: &str) -> Option<Rgba> {
        let word = word.trim();
        Some(match word {
            "bg" | "background" => self.bg,
            "surface" => self.surface,
            "text" => self.text,
            "muted" => self.muted,
            "border" => self.border,
            "accent" | "primary" => self.accent,
            "on-accent" => self.on_accent,
            "success" | "green" => self.success,
            "warning" | "yellow" | "orange" => self.warning,
            "danger" | "error" | "red" => self.danger,
            "info" | "blue" => self.info,
            "white" => WHITE,
            "black" => Rgba::rgb(0x000000),
            "transparent" | "none" => WHITE.alpha(0.0),
            _ => return parse_hex(word),
        })
    }

    /// The colours branches of a mind map and tones of a chart take in turn.
    pub(crate) fn series(&self, i: usize) -> Rgba {
        const LIGHT: [u32; 6] = [0x2557d6, 0x0f766e, 0xb45309, 0x9333ea, 0xbe123c, 0x15803d];
        const DARK: [u32; 6] = [0x7aa2ff, 0x4fd1c5, 0xf2b84b, 0xc99bff, 0xff8fa3, 0x6ee7a0];
        // A brand's own colours come first.
        if let Some(c) = self.others.get(i) {
            return *c;
        }
        Rgba::rgb(if self.dark { DARK } else { LIGHT }[(i - self.others.len()) % 6])
    }

    /// Background and ink of a sticky note.
    pub(crate) fn note(&self, tone: &str) -> (Rgba, Rgba) {
        let bg = match tone {
            "pink" | "danger" | "red" => 0xffd6e0,
            "blue" | "info" => 0xd6e6ff,
            "green" | "success" => 0xd5f5dc,
            "purple" => 0xeadcff,
            "orange" | "warning" => 0xffe0bd,
            _ => 0xfff1a8,
        };
        (Rgba::rgb(bg), INK)
    }
}

pub(crate) fn parse_hex(word: &str) -> Option<Rgba> {
    let hex = word.strip_prefix('#')?;
    if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let n = |s: &str| u8::from_str_radix(s, 16).ok();
    match hex.len() {
        3 => {
            let d = |i: usize| n(&hex[i..=i]).map(|v| v * 17);
            Some(Rgba {
                r: d(0)?,
                g: d(1)?,
                b: d(2)?,
                a: 1.0,
            })
        }
        6 | 8 => Some(Rgba {
            r: n(&hex[0..2])?,
            g: n(&hex[2..4])?,
            b: n(&hex[4..6])?,
            a: if hex.len() == 8 {
                f32::from(n(&hex[6..8])?) / 255.0
            } else {
                1.0
            },
        }),
        _ => None,
    }
}

/// A named text style: size in canvas units and weight.
pub(crate) fn type_style(name: &str) -> Option<(f32, u16)> {
    Some(match name {
        "display" => (36.0, 700),
        "title" => (24.0, 700),
        "heading" => (18.0, 600),
        "subtitle" => (16.0, 500),
        "body" => (14.0, 400),
        "label" => (13.0, 500),
        "caption" => (12.0, 400),
        _ => return None,
    })
}

pub(crate) const TYPE_STYLES: &str = "display, title, heading, subtitle, body, label, caption";

/// The size of a board by name: width, height (`None` grows with its content) and the scale a
/// picture of it is drawn at unless asked otherwise, so `square` exports at 1080 by 1080.
pub(crate) fn board_size(name: &str) -> Option<(f32, Option<f32>, f32)> {
    Some(match name {
        "phone" => (390.0, Some(844.0), 2.0),
        "small-phone" => (360.0, Some(780.0), 2.0),
        "tablet" => (820.0, Some(1180.0), 2.0),
        "desktop" => (1440.0, Some(900.0), 1.0),
        "slide" => (960.0, Some(540.0), 2.0),
        "square" => (540.0, Some(540.0), 2.0),
        "portrait" => (540.0, Some(675.0), 2.0),
        "story" => (540.0, Some(960.0), 2.0),
        "a4" => (794.0, Some(1123.0), 2.0),
        _ => return None,
    })
}

pub(crate) const BOARD_SIZES: &str =
    "phone, small-phone, tablet, desktop, slide, square, portrait, story, a4, WIDTHxHEIGHT or auto";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_read_by_name_and_hex_and_text_on_the_accent_can_be_read() {
        let t = Theme::new(false, parse_hex("#ffdd00"));
        assert_eq!(t.color("#fff").unwrap().hex(), "#ffffff");
        assert_eq!(t.color("accent").unwrap().hex(), "#ffdd00");
        assert!(t.color("chartreuse").is_none());
        assert_eq!(t.on_accent, INK, "white on yellow cannot be read");
        for dark in [false, true] {
            let t = Theme::new(dark, None);
            assert!(t.text.contrast(t.bg) > 7.0);
            assert!(t.muted.contrast(t.surface) > 4.5);
            assert!(t.on_accent.contrast(t.accent) > 4.5);
        }
    }
}
