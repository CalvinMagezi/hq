//! The drawing of one board: a flat list of shapes and words in board units, then SVG.

use std::fmt::Write as _;

use base64::Engine as _;

use crate::Placed;
use crate::theme::Rgba;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub(crate) fn right(&self) -> f32 {
        self.x + self.w
    }

    pub(crate) fn bottom(&self) -> f32 {
        self.y + self.h
    }

    pub(crate) fn overlap(&self, other: &Rect) -> (f32, f32) {
        (
            self.right().min(other.right()) - self.x.max(other.x),
            self.bottom().min(other.bottom()) - self.y.max(other.y),
        )
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Style {
    pub fill: Option<Rgba>,
    pub stroke: Option<(Rgba, f32)>,
    pub radius: f32,
    /// 0 none, 1 small, 2 medium, 3 large.
    pub shadow: u8,
    pub dashed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) enum Align {
    #[default]
    Start,
    Center,
    End,
}

#[derive(Debug, Clone)]
pub(crate) enum Shape {
    Rect(Rect, Style),
    Ellipse(Rect, Style),
    /// A path in board units.
    Path(String, Style),
    /// One line of text; `x` is where its anchor sits, `y` its baseline.
    Text {
        x: f32,
        y: f32,
        text: String,
        size: f32,
        weight: u16,
        color: Rgba,
        anchor: Align,
        strike: bool,
    },
    /// An icon of `icons::ICONS`, on its 24 by 24 grid, scaled into the box.
    Icon(Rect, &'static str, Rgba),
    Image {
        rect: Rect,
        href: String,
        cover: bool,
        radius: f32,
    },
    /// A 3D model seen from one side, turned into pixels only when the board is drawn.
    Solid {
        rect: Rect,
        solid: std::sync::Arc<crate::solid::Solid>,
        view: crate::solid::View,
        unit: f32,
        density: u32,
    },
    /// Opens a group drawn with this much opacity.
    Fade(f32),
    EndFade,
    /// Opens a group moved this far right and down, then drawn this many times its size.
    Shift(f32, f32, f32),
    EndShift,
}

/// Everything one board draws, and where each element ended up.
#[derive(Debug, Default)]
pub(crate) struct Scene {
    pub shapes: Vec<Shape>,
    pub placed: Vec<Placed>,
    /// Whether any text needs more than the built-in fonts.
    pub needs_system_fonts: bool,
}

impl Scene {
    pub(crate) fn text(&mut self, shape: Shape) {
        if let Shape::Text { text, .. } = &shape {
            self.needs_system_fonts |= !crate::fonts::covers(text);
        }
        self.shapes.push(shape);
    }
}

pub(crate) fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            // Characters XML does not allow at all.
            c if c < ' ' && !matches!(c, '\t' | '\n' | '\r') => {}
            '\u{FFFE}' | '\u{FFFF}' => {}
            c => out.push(c),
        }
    }
    out
}

fn n(v: f32) -> f32 {
    if v.is_finite() {
        (v * 100.0).round() / 100.0
    } else {
        0.0
    }
}

fn paint_attrs(style: &Style) -> String {
    let mut a = String::new();
    match style.fill {
        Some(c) if c.a > 0.0 => {
            let _ = write!(a, r#" fill="{}""#, c.hex());
            if c.a < 1.0 {
                let _ = write!(a, r#" fill-opacity="{}""#, n(c.a));
            }
        }
        _ => a.push_str(r#" fill="none""#),
    }
    if let Some((c, width)) = style.stroke
        && c.a > 0.0
        && width > 0.0
    {
        let _ = write!(
            a,
            r#" stroke="{}" stroke-width="{}" stroke-linecap="round" stroke-linejoin="round""#,
            c.hex(),
            n(width)
        );
        if c.a < 1.0 {
            let _ = write!(a, r#" stroke-opacity="{}""#, n(c.a));
        }
        if style.dashed {
            let _ = write!(a, r#" stroke-dasharray="6 5""#);
        }
    }
    if style.shadow > 0 {
        let _ = write!(a, r#" filter="url(#shadow{})""#, style.shadow.min(3));
    }
    a
}

/// The SVG elements of a scene, without the surrounding `<svg>`. `prefix` keeps the ids of clip
/// paths apart when several boards share one document.
pub(crate) fn svg_body(scene: &Scene, prefix: &str) -> String {
    let mut out = String::new();
    let mut clips = 0usize;
    for shape in &scene.shapes {
        match shape {
            Shape::Rect(r, style) => {
                if r.w <= 0.0 || r.h <= 0.0 {
                    continue;
                }
                let radius = style.radius.min(r.w / 2.0).min(r.h / 2.0).max(0.0);
                let _ = write!(
                    out,
                    r#"<rect x="{}" y="{}" width="{}" height="{}" rx="{}"{}/>"#,
                    n(r.x),
                    n(r.y),
                    n(r.w),
                    n(r.h),
                    n(radius),
                    paint_attrs(style)
                );
            }
            Shape::Ellipse(r, style) => {
                let _ = write!(
                    out,
                    r#"<ellipse cx="{}" cy="{}" rx="{}" ry="{}"{}/>"#,
                    n(r.x + r.w / 2.0),
                    n(r.y + r.h / 2.0),
                    n(r.w / 2.0),
                    n(r.h / 2.0),
                    paint_attrs(style)
                );
            }
            Shape::Path(d, style) => {
                let _ = write!(out, r#"<path d="{d}"{}/>"#, paint_attrs(style));
            }
            Shape::Text {
                x,
                y,
                text,
                size,
                weight,
                color,
                anchor,
                strike,
            } => {
                let anchor = match anchor {
                    Align::Start => "start",
                    Align::Center => "middle",
                    Align::End => "end",
                };
                let decoration = if *strike {
                    r#" text-decoration="line-through""#
                } else {
                    ""
                };
                let _ = write!(
                    out,
                    r#"<text x="{}" y="{}" font-family="{}, sans-serif" font-size="{}" font-weight="{weight}" text-anchor="{anchor}" fill="{}" fill-opacity="{}" xml:space="preserve"{decoration}>{}</text>"#,
                    n(*x),
                    n(*y),
                    crate::fonts::FAMILY,
                    n(*size),
                    color.hex(),
                    n(color.a),
                    escape(text)
                );
            }
            Shape::Icon(r, name, color) => {
                if let Some((_, body)) = crate::icons::ICONS.iter().find(|(i, _)| i == name) {
                    let _ = write!(
                        out,
                        r#"<g transform="translate({} {}) scale({})" fill="none" stroke="{}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">{body}</g>"#,
                        n(r.x),
                        n(r.y),
                        n(r.w.min(r.h) / 24.0),
                        color.hex()
                    );
                }
            }
            Shape::Image {
                rect: r,
                href,
                cover,
                radius,
            } => {
                clips += 1;
                let fit = if *cover { "slice" } else { "meet" };
                let _ = write!(
                    out,
                    r#"<clipPath id="{prefix}c{clips}"><rect x="{x}" y="{y}" width="{w}" height="{h}" rx="{rx}"/></clipPath><image x="{x}" y="{y}" width="{w}" height="{h}" preserveAspectRatio="xMidYMid {fit}" clip-path="url(#{prefix}c{clips})" href="{href}"/>"#,
                    x = n(r.x),
                    y = n(r.y),
                    w = n(r.w),
                    h = n(r.h),
                    rx = n(radius.min(r.w / 2.0).min(r.h / 2.0)),
                );
            }
            Shape::Solid {
                rect: r,
                solid,
                view,
                unit,
                density,
            } => {
                let px = |v: f32| (v * *density as f32).round() as u32;
                let drawn =
                    crate::solid::png(solid, *view, px(r.w), px(r.h), unit * *density as f32);
                if let Some(png) = drawn {
                    let _ = write!(
                        out,
                        r#"<image x="{}" y="{}" width="{}" height="{}" href="data:image/png;base64,{}"/>"#,
                        n(r.x),
                        n(r.y),
                        n(r.w),
                        n(r.h),
                        base64::engine::general_purpose::STANDARD.encode(png)
                    );
                }
            }
            Shape::Fade(opacity) => {
                let _ = write!(out, r#"<g opacity="{}">"#, n(opacity.clamp(0.0, 1.0)));
            }
            Shape::Shift(dx, dy, scale) => {
                let _ = write!(
                    out,
                    r#"<g transform="translate({} {}) scale({scale})">"#,
                    n(*dx),
                    n(*dy)
                );
            }
            Shape::EndFade | Shape::EndShift => out.push_str("</g>"),
        }
    }
    out
}

/// The shadow filters shapes refer to.
pub(crate) const DEFS: &str = concat!(
    r##"<defs>"##,
    r##"<filter id="shadow1" x="-30%" y="-30%" width="160%" height="180%"><feDropShadow dx="0" dy="1" stdDeviation="1.5" flood-color="#0b1020" flood-opacity="0.14"/></filter>"##,
    r##"<filter id="shadow2" x="-30%" y="-30%" width="160%" height="180%"><feDropShadow dx="0" dy="4" stdDeviation="6" flood-color="#0b1020" flood-opacity="0.14"/></filter>"##,
    r##"<filter id="shadow3" x="-40%" y="-40%" width="180%" height="200%"><feDropShadow dx="0" dy="10" stdDeviation="14" flood-color="#0b1020" flood-opacity="0.18"/></filter>"##,
    r##"</defs>"##,
);
