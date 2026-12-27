//! The bigger parts of a screen: button, input, top bar and list row.

use taffy::prelude::*;

use super::{Cx, boxed, col, filled, middle, outlined, pad2, px, row, words};
use crate::layout::Block;
use crate::model::Element;
use crate::paint::Style as Paint;

impl Cx<'_> {
    pub(super) fn button(&mut self, el: &Element) -> Block {
        let theme = self.theme;
        let tone = self.tone(el, theme.accent);
        let on_tone = if tone == theme.accent {
            theme.on_accent
        } else {
            theme.bg
        };
        let variant = el.attr("variant").unwrap_or("primary");
        let (paint, ink) = match variant {
            "primary" => (filled(tone, 10.0), on_tone),
            "secondary" => (
                outlined(Some(theme.surface), theme.border, 10.0),
                self.color,
            ),
            "outline" => (outlined(None, tone, 10.0), theme.readable(tone, theme.bg)),
            "ghost" | "text" => (Paint::default(), theme.readable(tone, theme.bg)),
            "danger" => (filled(theme.danger, 10.0), theme.bg),
            other => {
                self.report(
                    el,
                    format!(
                        "`variant=\"{other}\"` is not primary, secondary, outline, ghost or danger"
                    ),
                );
                (filled(tone, 10.0), on_tone)
            }
        };
        let (height, pad, size) = match el.attr("size") {
            Some("sm") => (32.0, 12.0, 13.0),
            Some("lg") => (52.0, 20.0, 16.0),
            _ => (44.0, 16.0, 14.0),
        };
        let mut inside = Vec::new();
        if let Some(icon) = el.attr("icon") {
            inside.push(self.icon(el, icon, size + 4.0, ink));
        }
        let label = el.words("label");
        if !label.is_empty() {
            inside.push(words(label, size, 600, ink).one_line());
        }
        let style = Style {
            size: Size {
                width: Dimension::auto(),
                height: Dimension::length(height),
            },
            min_size: Size {
                width: LengthPercentageAuto::length(44.0),
                height: LengthPercentageAuto::auto(),
            },
            padding: pad2(0.0, pad),
            justify_content: JustifyContent::CENTER,
            ..row(8.0)
        };
        boxed(style, paint, inside)
    }

    pub(super) fn input(&mut self, el: &Element) -> Block {
        let theme = self.theme;
        let tall = el.flag("multiline");
        let value = el.attr("value").unwrap_or_default();
        let mut shown = if value.is_empty() {
            words(
                el.attr("placeholder").unwrap_or_default(),
                14.0,
                400,
                theme.muted,
            )
            .faint()
        } else if el.attr("type") == Some("password") {
            words(
                "•".repeat(value.chars().count().min(16)),
                14.0,
                400,
                self.color,
            )
        } else {
            words(value, 14.0, 400, self.color)
        };
        if !tall {
            shown = shown.one_line();
        }
        let mut inside = Vec::new();
        if let Some(icon) = el.attr("icon") {
            inside.push(self.icon(el, icon, 18.0, theme.muted));
        }
        inside.push(shown.grows());
        let field = boxed(
            Style {
                size: Size {
                    width: Dimension::auto(),
                    height: Dimension::length(if tall { 96.0 } else { 44.0 }),
                },
                padding: pad2(if tall { 12.0 } else { 0.0 }, 12.0),
                align_items: if tall {
                    AlignItems::FLEX_START
                } else {
                    AlignItems::CENTER
                },
                ..row(8.0)
            },
            outlined(Some(theme.bg), theme.border, 10.0),
            inside,
        );
        let mut parts = Vec::new();
        if let Some(label) = el.attr("label") {
            parts.push(words(label, 13.0, 500, self.color));
        }
        parts.push(field);
        let style = Style {
            min_size: Size {
                width: LengthPercentageAuto::length(160.0),
                height: LengthPercentageAuto::auto(),
            },
            ..col(6.0)
        };
        boxed(style, Paint::default(), parts)
    }

    pub(super) fn nav(&mut self, el: &Element) -> Block {
        let theme = self.theme;
        let slot = |inside: Vec<Block>| {
            boxed(
                Style {
                    size: px(44.0, 44.0),
                    ..middle()
                },
                Paint::default(),
                inside,
            )
            .fixed()
        };
        let mut parts = Vec::new();
        if el.flag("back") {
            let arrow = self.icon(el, "arrow-left", 22.0, self.color);
            parts.push(slot(vec![arrow]));
        }
        let mut title = words(el.words("title"), 18.0, 600, self.color)
            .one_line()
            .grows();
        if !el.flag("back") {
            title.style.margin.left = LengthPercentageAuto::length(8.0);
        }
        parts.push(title);
        if let Some(action) = el.attr("action") {
            let icon = self.icon(el, action, 22.0, self.color);
            parts.push(slot(vec![icon]));
        }
        let style = Style {
            size: Size {
                width: Dimension::auto(),
                height: Dimension::length(56.0),
            },
            padding: pad2(0.0, 8.0),
            ..row(4.0)
        };
        boxed(style, filled(theme.bg, 0.0), parts).fixed()
    }

    pub(super) fn item(&mut self, el: &Element) -> Block {
        let theme = self.theme;
        let mut parts = Vec::new();
        if let Some(name) = el.attr("avatar") {
            let initials: String = name
                .split_whitespace()
                .filter_map(|w| w.chars().next())
                .take(2)
                .flat_map(char::to_uppercase)
                .collect();
            let mut circle = boxed(
                Style {
                    size: px(40.0, 40.0),
                    ..middle()
                },
                filled(theme.tinted(theme.accent, 0.14).0, 0.0),
                vec![words(initials, 14.0, 600, theme.tinted(theme.accent, 0.14).1).centred()],
            )
            .fixed();
            circle.ellipse = true;
            parts.push(circle);
        } else if let Some(icon) = el.attr("icon") {
            let (tint, ink) = theme.tinted(theme.accent, 0.1);
            let icon = self.icon(el, icon, 20.0, ink);
            parts.push(
                boxed(
                    Style {
                        size: px(40.0, 40.0),
                        ..middle()
                    },
                    filled(tint, 10.0),
                    vec![icon],
                )
                .fixed(),
            );
        }
        let title = el.words("title");
        let mut lines = vec![words(title, 15.0, 500, self.color)];
        if let Some(sub) = el.attr("subtitle") {
            lines.push(words(sub, 13.0, 400, theme.muted));
        }
        parts.push(boxed(col(2.0), Paint::default(), lines).grows());
        if let Some(trailing) = el.attr("trailing") {
            parts.push(
                words(trailing, 14.0, 500, self.color)
                    .one_line()
                    .end()
                    .fixed(),
            );
        }
        if el.flag("chevron") {
            parts.push(self.icon(el, "chevron-right", 18.0, theme.muted));
        }
        let style = Style {
            padding: pad2(10.0, 16.0),
            min_size: Size {
                width: LengthPercentageAuto::auto(),
                height: LengthPercentageAuto::length(56.0),
            },
            ..row(12.0)
        };
        boxed(style, Paint::default(), parts)
    }
}
