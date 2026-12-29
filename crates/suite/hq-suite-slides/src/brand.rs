//! Where a brand's parts sit on a slide. The `.pptx` writer and the PDF pages of
//! `hq-suite-adapter` both place them from here, so a deck looks the same either way.
//!
//! All sizes are in EMU on a 13.33 by 7.5 inch slide (12,700 to a point).

use hq_export::{BrandLook, Logo, contrast_with_white};

pub const SLIDE_W: i64 = 12_192_000;
pub const SLIDE_H: i64 = 6_858_000;
pub const MARGIN: i64 = 609_600;
const GAP: i64 = 304_800;
/// The side inset PowerPoint gives text in a box, so a line or a logo starts where the words do.
const INSET: i64 = 91_440;
const EMU_PER_CM: f64 = 360_000.0;
/// The largest logo on a card and on the opening slide, in centimetres.
const CARD_LOGO: (f64, f64) = (5.0, 1.5);
const OPENING_LOGO: (f64, f64) = (8.0, 2.4);
const RULE_W: i64 = 1_371_600;

/// Left, top, width and height.
pub type Rect = (i64, i64, i64, i64);

fn size(logo: &Logo, (w, h): (f64, f64)) -> (i64, i64) {
    let (w, h) = logo.fit_cm(w, h);
    ((w * EMU_PER_CM) as i64, (h * EMU_PER_CM) as i64)
}

/// A card: the title, the logo beside it and the line under it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CardFrame {
    pub title: Rect,
    /// Titles stand on the line under them instead of in the middle of their box.
    pub title_at_foot: bool,
    pub logo: Option<Rect>,
    pub rule: Option<Rect>,
}

impl CardFrame {
    /// `logo` is the one that goes on this card, which may be the logo for dark backgrounds.
    pub fn of(brand: &BrandLook, logo: Option<&Logo>) -> Self {
        let ruled = brand.title_rule.is_some();
        let (top, height, middle) = if ruled {
            (380_000, 1_070_000, 1_160_000)
        } else {
            (457_200, 1_143_000, 1_028_700)
        };
        let logo = logo.map(|l| {
            let (w, h) = size(l, CARD_LOGO);
            let x = if brand.centered {
                MARGIN
            } else {
                SLIDE_W - MARGIN - w
            };
            (x, middle - h / 2, w, h)
        });
        let beside = logo.map_or(0, |(_, _, w, _)| w + GAP);
        let title = if brand.centered {
            (
                MARGIN + beside,
                top,
                SLIDE_W - 2 * (MARGIN + beside),
                height,
            )
        } else {
            (MARGIN, top, SLIDE_W - 2 * MARGIN - beside, height)
        };
        CardFrame {
            title,
            title_at_foot: ruled,
            logo,
            rule: ruled.then(|| (rule_x(brand), 1_500_000, RULE_W, 25_400)),
        }
    }
}

fn rule_x(brand: &BrandLook) -> i64 {
    if brand.centered {
        (SLIDE_W - RULE_W) / 2
    } else {
        MARGIN + INSET
    }
}

/// The opening slide of a deck that names no colours of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Opening<'a> {
    /// The fill of the whole slide, `None` for a white one.
    pub background: Option<&'a str>,
    pub title_color: &'a str,
    pub logo: Option<(&'a Logo, Rect)>,
    /// The kit's line under a title and its colour, when it asks for one.
    pub rule: Option<(Rect, &'a str)>,
    /// A band along the foot of a white opening slide.
    pub foot: Option<Rect>,
}

impl<'a> Opening<'a> {
    /// On the brand's dark colour when the kit has a logo for dark backgrounds (or no logo at
    /// all), else on white with the ordinary logo. `strong` is the deck's dark colour.
    pub fn of(brand: &'a BrandLook, strong: &'a str) -> Self {
        let dark = brand.logo_dark.is_some() || brand.logo.is_none();
        let logo = if dark { &brand.logo_dark } else { &brand.logo };
        let logo = logo.as_ref().map(|l| {
            let (w, h) = size(l, OPENING_LOGO);
            let x = if brand.centered {
                (SLIDE_W - w) / 2
            } else {
                MARGIN + INSET
            };
            (l, (x, 720_000, w, h))
        });
        Opening {
            background: dark.then_some(strong),
            title_color: if dark { "FFFFFF" } else { brand.title_color() },
            logo,
            rule: brand
                .title_rule
                .as_deref()
                .map(|color| ((rule_x(brand), 3_640_000, RULE_W, 45_720), color)),
            foot: (!dark).then_some((0, SLIDE_H - 300_000, SLIDE_W, 300_000)),
        }
    }
}

/// Whether a card's own background is dark, so the ordinary logo cannot sit on it.
pub fn is_dark(background: Option<&str>) -> bool {
    background.is_some_and(|hex| contrast_with_white(hex) >= 2.0)
}
