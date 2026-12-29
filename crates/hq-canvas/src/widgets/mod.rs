//! Every element of the markup as boxes, words and marks. The parts of a screen (buttons, inputs,
//! bars, rows of a list) are made here from the same boxes as everything else, with sizes that
//! follow what phone screens use, so markup that names only the parts already looks designed.

use base64::Engine as _;
mod parts;

use taffy::prelude::*;

use crate::Assets;
use crate::diagram;
use crate::icons::ICONS;
use crate::layout::{Block, Content, Owner, Words};
use crate::lint::Finding;
use crate::model::{Element, Kind};
use crate::paint::{Align, Style as Paint};
use crate::theme::{self, Rgba, Theme};

/// The largest picture file read into a canvas.
const MAX_IMAGE_BYTES: usize = 12 * 1024 * 1024;
/// The most pixels a picture may have.
const MAX_IMAGE_PIXELS: u64 = 40_000_000;

/// What an element's parent lays it out as, which decides what `fill` means.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Axis {
    Row,
    Col,
    Grid,
    Free,
}

pub(crate) struct Cx<'a> {
    pub theme: &'a Theme,
    pub assets: &'a dyn Assets,
    pub findings: &'a mut Vec<Finding>,
    /// The ink and alignment text takes from the element around it.
    pub color: Rgba,
    pub align: Align,
    /// The board is much wider than tall and watched that way, so a diagram may stay wide.
    pub sideways: bool,
}

#[derive(Debug, Clone, Copy)]
enum Dim {
    Auto,
    Px(f32),
    Share(f32),
    Fill,
}

fn lp(v: f32) -> LengthPercentage {
    LengthPercentage::length(v)
}

fn sides(top: f32, right: f32, bottom: f32, left: f32) -> taffy::Rect<LengthPercentage> {
    taffy::Rect {
        top: lp(top),
        right: lp(right),
        bottom: lp(bottom),
        left: lp(left),
    }
}

fn pad2(v: f32, h: f32) -> taffy::Rect<LengthPercentage> {
    sides(v, h, v, h)
}

fn gap(v: f32) -> Size<LengthPercentage> {
    Size {
        width: lp(v),
        height: lp(v),
    }
}

fn px(w: f32, h: f32) -> Size<Dimension> {
    Size {
        width: Dimension::length(w),
        height: Dimension::length(h),
    }
}

/// A row, its items centred on the line.
fn row(space: f32) -> Style {
    Style {
        display: Display::Flex,
        flex_direction: FlexDirection::Row,
        align_items: AlignItems::CENTER,
        gap: gap(space),
        ..Default::default()
    }
}

fn col(space: f32) -> Style {
    Style {
        display: Display::Flex,
        flex_direction: FlexDirection::Column,
        gap: gap(space),
        ..Default::default()
    }
}

/// A box that centres what is in it both ways.
fn middle() -> Style {
    Style {
        justify_content: JustifyContent::CENTER,
        ..row(0.0)
    }
}

fn filled(color: Rgba, radius: f32) -> Paint {
    Paint {
        fill: Some(color),
        radius,
        ..Default::default()
    }
}

/// Gives a brand's corner radius to the surfaces of one element: cards, buttons, fields and
/// pictures. Pills and circles keep their shape, and child elements see to their own.
fn corners(block: &mut Block, radius: f32) {
    if !block.ellipse && (8.0..=14.0).contains(&block.paint.radius) {
        block.paint.radius = radius;
    }
    for child in block.children.iter_mut().filter(|c| c.owner.is_none()) {
        corners(child, radius);
    }
}

fn outlined(fill: Option<Rgba>, line: Rgba, radius: f32) -> Paint {
    Paint {
        fill,
        stroke: Some((line, 1.0)),
        radius,
        ..Default::default()
    }
}

fn words(text: impl Into<String>, size: f32, weight: u16, color: Rgba) -> Block {
    Block {
        content: Content::Words(Words {
            text: text.into(),
            size,
            weight,
            color,
            align: Align::Start,
            max_lines: None,
            strike: false,
            faint: false,
        }),
        ..Default::default()
    }
}

impl Block {
    /// Keeps words to one line, cut with an ellipsis, and lets a row shrink it.
    fn one_line(mut self) -> Self {
        if let Content::Words(w) = &mut self.content {
            w.max_lines = Some(1);
        }
        self.style.min_size.width = LengthPercentageAuto::length(0.0);
        self
    }

    fn centred(mut self) -> Self {
        if let Content::Words(w) = &mut self.content {
            w.align = Align::Center;
        }
        self
    }

    fn end(mut self) -> Self {
        if let Content::Words(w) = &mut self.content {
            w.align = Align::End;
        }
        self
    }

    fn faint(mut self) -> Self {
        if let Content::Words(w) = &mut self.content {
            w.faint = true;
        }
        self
    }

    /// Takes the room that is left in a row or column.
    fn grows(mut self) -> Self {
        self.style.flex_grow = 1.0;
        self.style.flex_basis = Dimension::length(0.0);
        self.style.min_size.width = LengthPercentageAuto::length(0.0);
        self
    }

    /// Never squeezed.
    fn fixed(mut self) -> Self {
        self.style.flex_shrink = 0.0;
        self
    }
}

/// A tab bar sits at the foot of its screen however little is above it.
fn pin_tabbar(el: &Element, block: &mut Block) {
    for (child, built) in el.children.iter().zip(&mut block.children) {
        if child.kind == Kind::Tabbar {
            built.style.margin.top = LengthPercentageAuto::auto();
        }
    }
}

fn boxed(style: Style, paint: Paint, children: Vec<Block>) -> Block {
    Block {
        style,
        paint,
        children,
        ..Default::default()
    }
}

impl Cx<'_> {
    fn report(&mut self, el: &Element, message: impl Into<String>) {
        self.findings.push(Finding::new(&el.id, message));
    }

    fn colour(&mut self, el: &Element, attr: &str) -> Option<Rgba> {
        let word = el.attr(attr)?;
        let found = self.theme.color(word);
        if found.is_none() {
            self.report(
                el,
                format!("`{word}` is not a colour; use a hex like #0f766e, or accent, text, muted, surface, border, success, warning, danger"),
            );
        }
        found
    }

    fn tone(&mut self, el: &Element, default: Rgba) -> Rgba {
        self.colour(el, "tone").unwrap_or(default)
    }

    fn number(&mut self, el: &Element, attr: &str) -> Option<f32> {
        let raw = el.attr(attr)?;
        let n = el.number(attr);
        if n.is_none() {
            self.report(el, format!("`{attr}=\"{raw}\"` is not a number"));
        }
        n.map(|v| v.clamp(0.0, 12_000.0))
    }

    fn dim(&mut self, el: &Element, attr: &str) -> Dim {
        match el.attr(attr).map(str::trim) {
            None => Dim::Auto,
            Some("fill") => Dim::Fill,
            Some("hug" | "auto") => Dim::Auto,
            Some(v) if v.ends_with('%') => match v.trim_end_matches('%').parse::<f32>() {
                Ok(p) => Dim::Share((p / 100.0).clamp(0.0, 1.0)),
                Err(_) => {
                    self.report(el, format!("`{attr}=\"{v}\"` is not a size"));
                    Dim::Auto
                }
            },
            Some(_) => self.number(el, attr).map_or(Dim::Auto, Dim::Px),
        }
    }

    /// `pad="16"`, `pad="12 20"` or `pad="8 16 24 16"`, as top, right, bottom, left.
    fn padding(&mut self, el: &Element) -> Option<taffy::Rect<LengthPercentage>> {
        let raw = el.attr("pad")?;
        let v: Vec<f32> = raw
            .split([' ', ','])
            .filter(|s| !s.is_empty())
            .filter_map(|s| s.trim_end_matches("px").parse().ok())
            .collect();
        Some(match v[..] {
            [a] => sides(a, a, a, a),
            [a, b] => sides(a, b, a, b),
            [a, b, c] => sides(a, b, c, b),
            [a, b, c, d] => sides(a, b, c, d),
            _ => {
                self.report(el, format!("`pad=\"{raw}\"` takes one to four numbers"));
                return None;
            }
        })
    }

    /// The attributes every element takes, laid over what its kind decided.
    fn common(&mut self, el: &Element, block: &mut Block, parent: Axis) {
        if let Some(pad) = self.padding(el) {
            block.style.padding = pad;
        }
        if let Some(g) = self.number(el, "gap") {
            block.style.gap = gap(g);
        }
        for (attr, wide) in [("w", true), ("h", false)] {
            let dim = self.dim(el, attr);
            // `fill` along the parent's own direction takes what is left of it.
            let main = matches!((parent, wide), (Axis::Row, true) | (Axis::Col, false));
            let value = match dim {
                Dim::Auto => continue,
                Dim::Px(v) => Dimension::length(v),
                Dim::Share(p) => Dimension::percent(p),
                Dim::Fill if main => {
                    block.style.flex_grow = 1.0;
                    block.style.flex_basis = Dimension::length(0.0);
                    if wide {
                        block.style.min_size.width = LengthPercentageAuto::length(0.0);
                    } else {
                        block.style.min_size.height = LengthPercentageAuto::length(0.0);
                    }
                    continue;
                }
                Dim::Fill if matches!(parent, Axis::Row | Axis::Col) => {
                    block.style.align_self = Some(AlignSelf::STRETCH);
                    continue;
                }
                Dim::Fill => Dimension::percent(1.0),
            };
            if wide {
                block.style.size.width = value;
            } else {
                block.style.size.height = value;
            }
            if matches!(dim, Dim::Px(_)) && main {
                block.style.flex_shrink = 0.0;
            }
        }
        let grow = if el.flag("grow") && el.attr("grow") != Some("1") {
            Some(1.0)
        } else {
            self.number(el, "grow")
        };
        if let Some(grow) = grow {
            block.style.flex_grow = grow;
            block.style.flex_basis = Dimension::length(0.0);
        }
        match el.attr("align") {
            None => {}
            Some(a) => {
                let align = match a {
                    "start" | "left" | "top" => Some(AlignItems::FLEX_START),
                    "center" => Some(AlignItems::CENTER),
                    "end" | "right" | "bottom" => Some(AlignItems::FLEX_END),
                    "stretch" => Some(AlignItems::STRETCH),
                    "baseline" => Some(AlignItems::BASELINE),
                    other => {
                        self.report(
                            el,
                            format!("`align=\"{other}\"` is not start, center, end or stretch"),
                        );
                        None
                    }
                };
                if let Some(align) = align {
                    block.style.align_items = align;
                }
            }
        }
        if let Some(j) = el.attr("justify") {
            block.style.justify_content = match j {
                "start" => JustifyContent::FLEX_START,
                "center" => JustifyContent::CENTER,
                "end" => JustifyContent::FLEX_END,
                "between" => JustifyContent::SPACE_BETWEEN,
                "around" => JustifyContent::SPACE_AROUND,
                "evenly" => JustifyContent::SPACE_EVENLY,
                other => {
                    self.report(el, format!("`justify=\"{other}\"` is not start, center, end, between, around or evenly"));
                    block.style.justify_content
                }
            };
        }
        if el.attr("bg").is_some() {
            block.paint.fill = self.colour(el, "bg");
        }
        if el.attr("border").is_some()
            && let Some(c) = self.colour(el, "border")
        {
            block.paint.stroke = Some((c, 1.0));
        }
        if let Some(r) = self.number(el, "radius") {
            block.paint.radius = r;
        } else if let Some(r) = self.theme.radius
            && !matches!(
                el.kind,
                Kind::Toggle | Kind::Radio | Kind::Checkbox | Kind::Circle | Kind::Avatar
            )
        {
            corners(block, r);
        }
        if let Some(s) = el.attr("shadow") {
            block.paint.shadow = match s {
                "sm" | "true" => 1,
                "md" => 2,
                "lg" => 3,
                "none" => 0,
                other => {
                    self.report(
                        el,
                        format!("`shadow=\"{other}\"` is not sm, md, lg or none"),
                    );
                    0
                }
            };
            // A shadow needs something to fall from.
            if block.paint.shadow > 0 && block.paint.fill.is_none() {
                block.paint.fill = Some(self.theme.bg);
            }
        }
        if let Some(o) = self.number(el, "opacity") {
            block.opacity = Some(if o > 1.0 { o / 100.0 } else { o });
        }
        let (x, y) = (self.number(el, "x"), self.number(el, "y"));
        if x.is_some() || y.is_some() || parent == Axis::Free {
            block.style.position = Position::Absolute;
            block.style.inset = taffy::Rect {
                left: LengthPercentageAuto::length(x.unwrap_or(0.0)),
                top: LengthPercentageAuto::length(y.unwrap_or(0.0)),
                right: LengthPercentageAuto::auto(),
                bottom: LengthPercentageAuto::auto(),
            };
        }
    }

    /// The boxes of `el`, inside a parent laid out as `parent`.
    pub(crate) fn element(&mut self, el: &Element, parent: Axis) -> Block {
        let saved = (self.color, self.align);
        if el.attr("color").is_some() && !matches!(el.kind, Kind::Icon) {
            self.color = self.colour(el, "color").unwrap_or(self.color);
        }
        let mut block = self.kind(el, parent);
        self.common(el, &mut block, parent);
        tidy(&mut block);
        (self.color, self.align) = saved;
        if parent == Axis::Col {
            // Heights are never squeezed: what does not fit is reported, not hidden.
            block.style.flex_shrink = 0.0;
        }
        block.owner = Some(Owner {
            id: el.id.clone(),
            kind: el.kind_name(),
            text: excerpt_of(el),
            tappable: matches!(
                el.kind,
                Kind::Button
                    | Kind::Input
                    | Kind::Checkbox
                    | Kind::Radio
                    | Kind::Toggle
                    | Kind::Tab
            ),
        });
        block
    }

    fn children(&mut self, el: &Element, axis: Axis) -> Vec<Block> {
        el.children.iter().map(|c| self.element(c, axis)).collect()
    }

    /// The top box of a board and its background.
    pub(crate) fn board(&mut self, el: &Element) -> (Block, Rgba) {
        if el.kind != Kind::Board {
            // A diagram on its own is a board with room around it.
            let diagram = self.element(el, Axis::Col);
            let block = boxed(
                Style {
                    padding: pad2(32.0, 32.0),
                    ..col(0.0)
                },
                Paint::default(),
                vec![diagram],
            );
            return (block, self.theme.bg);
        }
        let axis = if el.attr("direction") == Some("row") {
            Axis::Row
        } else {
            Axis::Col
        };
        let has_bars = |of: &Element| {
            of.children
                .iter()
                .any(|c| matches!(c.kind, Kind::Nav | Kind::Tabbar))
        };
        // Agents often wrap a whole screen in one column, bars and all.
        let wrapper = match el.children.as_slice() {
            [only] if only.kind == Kind::Col && only.attr("pad").is_none() && has_bars(only) => {
                Some(only)
            }
            _ => None,
        };
        let bars = has_bars(el) || wrapper.is_some();
        let mut style = if axis == Axis::Row {
            Style {
                align_items: AlignItems::STRETCH,
                ..row(0.0)
            }
        } else {
            col(0.0)
        };
        // Bars run edge to edge; loose content gets room to breathe.
        if !bars {
            style.padding = pad2(24.0, 24.0);
            style.gap = gap(12.0);
        }
        if el.attr("align") == Some("center") {
            self.align = Align::Center;
        }
        let mut block = boxed(style, Paint::default(), self.children(el, axis));
        if let (Some(inner), Some(built)) = (wrapper, block.children.first_mut()) {
            built.style.flex_grow = 1.0;
            pin_tabbar(inner, built);
        }
        pin_tabbar(el, &mut block);
        // The board's own size is set by the caller; its other attributes apply here.
        if let Some(pad) = self.padding(el) {
            block.style.padding = pad;
        }
        if let Some(g) = self.number(el, "gap") {
            block.style.gap = gap(g);
        }
        if let Some(a) = el.attr("align") {
            block.style.align_items = match a {
                "center" => AlignItems::CENTER,
                "end" => AlignItems::FLEX_END,
                "start" => AlignItems::FLEX_START,
                _ => AlignItems::STRETCH,
            };
        }
        if let Some(j) = el.attr("justify") {
            block.style.justify_content = match j {
                "center" => JustifyContent::CENTER,
                "end" => JustifyContent::FLEX_END,
                "between" => JustifyContent::SPACE_BETWEEN,
                _ => JustifyContent::FLEX_START,
            };
        }
        tidy(&mut block);
        let bg = self.colour(el, "bg").unwrap_or(self.theme.bg);
        (block, bg.over(self.theme.bg))
    }

    fn icon(&mut self, el: &Element, name: &str, size: f32, color: Rgba) -> Block {
        let drawn = crate::icons::canonical(name);
        let found = ICONS.iter().find(|(n, _)| *n == drawn);
        if found.is_none() {
            let near: Vec<&str> = ICONS
                .iter()
                .map(|(n, _)| *n)
                .filter(|n| n.contains(name) || name.contains(n))
                .take(6)
                .collect();
            let hint = if near.is_empty() {
                "see the icon list in the canvas help".to_string()
            } else {
                format!("try {}", near.join(", "))
            };
            self.report(el, format!("there is no icon `{name}`; {hint}"));
        }
        Block {
            style: Style {
                size: px(size, size),
                flex_shrink: 0.0,
                ..Default::default()
            },
            content: match found {
                Some((n, _)) => Content::Icon(n, color),
                None => Content::Icon("circle", color),
            },
            ..Default::default()
        }
    }

    fn picture(&mut self, el: &Element, src: &str, cover: bool) -> Option<Block> {
        let bytes = self.assets.read(src)?;
        if bytes.len() > MAX_IMAGE_BYTES {
            self.report(
                el,
                format!("the picture `{src}` is over 12 MB and was left out"),
            );
            return None;
        }
        let format = image::guess_format(&bytes).ok()?;
        let mime = match format {
            image::ImageFormat::Png => "image/png",
            image::ImageFormat::Jpeg => "image/jpeg",
            image::ImageFormat::Gif => "image/gif",
            image::ImageFormat::WebP => "image/webp",
            _ => return None,
        };
        let (w, h) = image::ImageReader::with_format(std::io::Cursor::new(&bytes), format)
            .into_dimensions()
            .ok()?;
        if u64::from(w) * u64::from(h) > MAX_IMAGE_PIXELS {
            self.report(
                el,
                format!("the picture `{src}` is over 40 megapixels and was left out"),
            );
            return None;
        }
        Some(Block {
            content: Content::Image {
                href: format!(
                    "data:{mime};base64,{}",
                    base64::engine::general_purpose::STANDARD.encode(&bytes)
                ),
                natural: (w as f32, h as f32),
                cover,
            },
            ..Default::default()
        })
    }

    fn text(&mut self, el: &Element) -> Block {
        let name = el.attr("style").unwrap_or("body");
        let (mut size, mut weight) = theme::type_style(name).unwrap_or_else(|| {
            self.report(
                el,
                format!("`{name}` is not a text style; use {}", theme::TYPE_STYLES),
            );
            (14.0, 400)
        });
        if let Some(s) = self.number(el, "size") {
            size = s.clamp(4.0, 400.0);
        }
        if let Some(w) = el.attr("weight") {
            weight = match w {
                "regular" | "normal" => 400,
                "medium" => 500,
                "semibold" => 600,
                "bold" => 700,
                other => other.parse().unwrap_or_else(|_| {
                    self.report(
                        el,
                        format!("`weight=\"{other}\"` is not regular, medium, semibold or bold"),
                    );
                    weight
                }),
            };
        }
        let muted = name == "caption" && el.attr("color").is_none();
        let color = if muted { self.theme.muted } else { self.color };
        let mut block = words(
            el.text.clone(),
            size,
            crate::fonts::nearest_weight(weight),
            color,
        );
        let align = match el.attr("text-align").or_else(|| el.attr("align")) {
            Some("center") => Align::Center,
            Some("end" | "right") => Align::End,
            Some(_) => Align::Start,
            None => self.align,
        };
        let lines = self.number(el, "lines").map(|n| n as usize);
        if let Content::Words(w) = &mut block.content {
            w.align = align;
            w.max_lines = lines;
        }
        if lines == Some(1) {
            block.style.min_size.width = LengthPercentageAuto::length(0.0);
        }
        block
    }

    fn kind(&mut self, el: &Element, parent: Axis) -> Block {
        let theme = self.theme;
        match el.kind {
            Kind::Canvas
            | Kind::Board
            | Kind::Node
            | Kind::Step
            | Kind::Link
            | Kind::Series
            | Kind::Tr
            | Kind::Event
            | Kind::Actor
            | Kind::Message => Block::default(),
            Kind::Row => {
                let mut style = row(8.0);
                if el.flag("wrap") {
                    style.flex_wrap = FlexWrap::Wrap;
                }
                boxed(style, Paint::default(), self.children(el, Axis::Row))
            }
            Kind::Col => {
                if matches!(el.attr("align"), Some("center")) {
                    self.align = Align::Center;
                }
                boxed(col(8.0), Paint::default(), self.children(el, Axis::Col))
            }
            Kind::Box => {
                if matches!(el.attr("align"), Some("center")) {
                    self.align = Align::Center;
                }
                boxed(col(0.0), Paint::default(), self.children(el, Axis::Col))
            }
            Kind::Card => {
                if matches!(el.attr("align"), Some("center")) {
                    self.align = Align::Center;
                }
                let style = Style {
                    padding: pad2(16.0, 16.0),
                    ..col(8.0)
                };
                let mut inside = self.children(el, Axis::Col);
                // A plot takes the height its card has to spare, at the same size of words.
                for child in &mut inside {
                    let plot = child.owner.as_ref().is_some_and(|o| o.kind == "chart");
                    if plot && child.style.flex_grow == 0.0 {
                        child.style.flex_grow = 1.0;
                        child.spare_only = true;
                    }
                }
                boxed(
                    style,
                    outlined(Some(theme.surface), theme.border, 14.0),
                    inside,
                )
            }
            Kind::Grid => {
                let cols = self.number(el, "cols").unwrap_or(2.0).clamp(1.0, 24.0) as usize;
                let style = Style {
                    display: Display::Grid,
                    grid_template_columns: (0..cols).map(|_| fr(1.0)).collect(),
                    gap: gap(12.0),
                    ..Default::default()
                };
                boxed(style, Paint::default(), self.children(el, Axis::Grid))
            }
            Kind::Stack => {
                let style = Style {
                    display: Display::Block,
                    ..Default::default()
                };
                let children = self.children(el, Axis::Free);
                // A stack with no height of its own is as tall as its lowest child.
                let mut block = boxed(style, Paint::default(), children);
                if el.attr("h").is_none() {
                    block.style.min_size.height = LengthPercentageAuto::length(stack_height(el));
                }
                if el.attr("w").is_none() && parent == Axis::Row {
                    block.style.flex_grow = 1.0;
                }
                block
            }
            Kind::Text => self.text(el),
            Kind::Circle => {
                let size = self.number(el, "size").unwrap_or(48.0);
                self.align = Align::Center;
                let mut style = Style {
                    size: px(size, size),
                    align_items: AlignItems::CENTER,
                    justify_content: JustifyContent::CENTER,
                    flex_shrink: 0.0,
                    ..col(0.0)
                };
                style.align_self = Some(AlignSelf::FLEX_START);
                if parent == Axis::Row {
                    style.align_self = None;
                }
                let mut block = boxed(
                    style,
                    filled(theme.surface, 0.0),
                    self.children(el, Axis::Col),
                );
                block.ellipse = true;
                block
            }
            Kind::Divider => {
                let style = if parent == Axis::Row {
                    Style {
                        size: Size {
                            width: Dimension::length(1.0),
                            height: Dimension::auto(),
                        },
                        align_self: Some(AlignSelf::STRETCH),
                        flex_shrink: 0.0,
                        ..Default::default()
                    }
                } else {
                    Style {
                        size: Size {
                            width: Dimension::auto(),
                            height: Dimension::length(1.0),
                        },
                        align_self: Some(AlignSelf::STRETCH),
                        flex_shrink: 0.0,
                        ..Default::default()
                    }
                };
                boxed(style, filled(theme.border, 0.0), Vec::new())
            }
            Kind::Spacer => boxed(
                Style {
                    flex_grow: 1.0,
                    ..Default::default()
                },
                Paint::default(),
                Vec::new(),
            ),
            Kind::Icon => {
                let size = self.number(el, "size").unwrap_or(24.0);
                let color = self.colour(el, "color").unwrap_or(self.color);
                let name = el.attr("name").unwrap_or("circle");
                self.icon(el, name, size, color)
            }
            Kind::Image => {
                let asked = el.attr("src").unwrap_or_default();
                // The logo of the board's brand, shown whole and small unless sized.
                let logo = theme.brand.as_ref().filter(|_| asked == "brand:logo");
                let shade = if theme.dark { "dark" } else { "light" };
                let src = logo.map_or_else(
                    || asked.to_string(),
                    |brand| format!("brand:{brand}/{shade}"),
                );
                let src = src.as_str();
                let cover = logo.is_none() && el.attr("fit") != Some("contain");
                let mut block = match self.picture(el, src, cover) {
                    Some(block) => block,
                    None => {
                        self.report(el, format!("the picture `{src}` is not there, so a placeholder is drawn; give the vault path of a png, jpg, gif or webp"));
                        let label = el.attr("alt").unwrap_or("picture");
                        let inside = vec![
                            self.icon(el, "image", 28.0, theme.muted),
                            words(label, 12.0, 400, theme.muted).centred(),
                        ];
                        let style = Style {
                            align_items: AlignItems::CENTER,
                            justify_content: JustifyContent::CENTER,
                            size: Size {
                                width: Dimension::auto(),
                                height: Dimension::length(160.0),
                            },
                            ..col(6.0)
                        };
                        boxed(style, filled(theme.surface, 8.0), inside)
                    }
                };
                block.paint.radius = if logo.is_some() { 0.0 } else { 8.0 };
                if logo.is_some() && el.attr("h").is_none() && el.attr("w").is_none() {
                    block.style.size.height = Dimension::length(32.0);
                    block.style.align_self = Some(AlignSelf::START);
                }
                block
            }
            Kind::Button => self.button(el),
            Kind::Input => self.input(el),
            Kind::Checkbox | Kind::Radio => {
                let on = el.flag("checked");
                let round = if el.kind == Kind::Radio { 10.0 } else { 5.0 };
                let mark = if on && el.kind == Kind::Checkbox {
                    vec![self.icon(el, "check", 14.0, theme.on_accent)]
                } else if on {
                    vec![boxed(
                        Style {
                            size: px(8.0, 8.0),
                            ..Default::default()
                        },
                        filled(theme.on_accent, 4.0),
                        Vec::new(),
                    )]
                } else {
                    Vec::new()
                };
                let paint = if on {
                    filled(theme.accent, round)
                } else {
                    outlined(None, theme.muted, round)
                };
                let square = boxed(
                    Style {
                        size: px(20.0, 20.0),
                        ..middle()
                    },
                    paint,
                    mark,
                )
                .fixed();
                let label = words(el.words("label"), 14.0, 400, self.color);
                let style = Style {
                    min_size: Size {
                        width: LengthPercentageAuto::auto(),
                        height: LengthPercentageAuto::length(44.0),
                    },
                    ..row(10.0)
                };
                boxed(style, Paint::default(), vec![square, label])
            }
            Kind::Toggle => {
                let on = el.flag("on");
                let knob = boxed(
                    Style {
                        size: px(22.0, 22.0),
                        ..Default::default()
                    },
                    filled(Rgba::rgb(0xffffff), 11.0),
                    Vec::new(),
                );
                let track = boxed(
                    Style {
                        size: px(44.0, 26.0),
                        padding: pad2(2.0, 2.0),
                        justify_content: if on {
                            JustifyContent::FLEX_END
                        } else {
                            JustifyContent::FLEX_START
                        },
                        ..row(0.0)
                    },
                    filled(
                        if on {
                            theme.accent
                        } else {
                            theme.muted.alpha(0.45)
                        },
                        13.0,
                    ),
                    vec![knob],
                )
                .fixed();
                let label = words(el.words("label"), 14.0, 400, self.color).grows();
                let style = Style {
                    min_size: Size {
                        width: LengthPercentageAuto::auto(),
                        height: LengthPercentageAuto::length(44.0),
                    },
                    ..row(12.0)
                };
                boxed(style, Paint::default(), vec![label, track])
            }
            Kind::Chip => {
                let selected = el.flag("selected");
                let (tint, on_tint) = theme.tinted(theme.accent, 0.1);
                let ink = if selected { on_tint } else { self.color };
                let mut inside = Vec::new();
                if let Some(icon) = el.attr("icon") {
                    inside.push(self.icon(el, icon, 14.0, ink));
                }
                inside.push(words(el.words("label"), 13.0, 500, ink).one_line());
                let paint = if selected {
                    outlined(Some(tint), theme.accent, 16.0)
                } else {
                    outlined(None, theme.border, 16.0)
                };
                let style = Style {
                    size: Size {
                        width: Dimension::auto(),
                        height: Dimension::length(32.0),
                    },
                    padding: pad2(0.0, 12.0),
                    align_self: (parent != Axis::Row).then_some(AlignSelf::FLEX_START),
                    ..row(6.0)
                };
                boxed(style, paint, inside)
            }
            Kind::Badge => {
                let tone = self.tone(el, theme.accent);
                let (tint, ink) = theme.tinted(tone, 0.12);
                let label = words(el.words("label"), 12.0, 600, ink).one_line();
                let style = Style {
                    padding: pad2(3.0, 9.0),
                    align_self: (parent != Axis::Row).then_some(AlignSelf::FLEX_START),
                    ..row(0.0)
                };
                boxed(style, filled(tint, 99.0), vec![label])
            }
            Kind::Avatar => {
                let size = self.number(el, "size").unwrap_or(40.0);
                let name = el.attr("name").unwrap_or_default();
                let style = Style {
                    size: px(size, size),
                    flex_shrink: 0.0,
                    align_self: (parent != Axis::Row).then_some(AlignSelf::FLEX_START),
                    ..middle()
                };
                let picture = el.attr("src").and_then(|src| self.picture(el, src, true));
                if let Some(mut picture) = picture {
                    picture.style.size = px(size, size);
                    picture.paint.radius = size / 2.0;
                    return boxed(style, Paint::default(), vec![picture]);
                }
                let initials: String = name
                    .split_whitespace()
                    .filter_map(|w| w.chars().next())
                    .take(2)
                    .flat_map(char::to_uppercase)
                    .collect();
                let (tint, ink) = theme.tinted(theme.accent, 0.14);
                let inside = if initials.is_empty() {
                    self.icon(el, "user", size * 0.5, ink)
                } else {
                    words(initials, (size * 0.36).round(), 600, ink).centred()
                };
                let mut block = boxed(style, filled(tint, 0.0), vec![inside]);
                block.ellipse = true;
                block
            }
            Kind::Nav => self.nav(el),
            Kind::Tabbar => {
                let tabs = self.children(el, Axis::Row);
                let line = boxed(
                    Style {
                        position: Position::Absolute,
                        inset: taffy::Rect {
                            left: LengthPercentageAuto::length(0.0),
                            right: LengthPercentageAuto::length(0.0),
                            top: LengthPercentageAuto::length(0.0),
                            bottom: LengthPercentageAuto::auto(),
                        },
                        size: Size {
                            width: Dimension::auto(),
                            height: Dimension::length(1.0),
                        },
                        ..Default::default()
                    },
                    filled(theme.border, 0.0),
                    Vec::new(),
                );
                let mut children = tabs;
                children.push(line);
                let style = Style {
                    size: Size {
                        width: Dimension::auto(),
                        height: Dimension::length(64.0),
                    },
                    align_items: AlignItems::STRETCH,
                    ..row(0.0)
                };
                boxed(style, filled(theme.bg, 0.0), children).fixed()
            }
            Kind::Tab => {
                let ink = if el.flag("active") {
                    theme.readable(theme.accent, theme.bg)
                } else {
                    theme.muted
                };
                let icon = self.icon(el, el.attr("icon").unwrap_or("circle"), 22.0, ink);
                let label = words(el.words("label"), 11.0, 500, ink)
                    .one_line()
                    .centred();
                let style = Style {
                    align_items: AlignItems::STRETCH,
                    justify_content: JustifyContent::CENTER,
                    ..col(4.0)
                };
                let icon_row = boxed(middle(), Paint::default(), vec![icon]);
                boxed(style, Paint::default(), vec![icon_row, label]).grows()
            }
            Kind::Item => self.item(el),
            Kind::Progress => {
                let value = self.number(el, "value").unwrap_or(0.0).clamp(0.0, 100.0);
                let tone = self.tone(el, theme.accent);
                let done = boxed(
                    Style {
                        size: Size {
                            width: Dimension::percent(value / 100.0),
                            height: Dimension::length(8.0),
                        },
                        ..Default::default()
                    },
                    filled(tone, 4.0),
                    Vec::new(),
                );
                let style = Style {
                    size: Size {
                        width: Dimension::auto(),
                        height: Dimension::length(8.0),
                    },
                    min_size: Size {
                        width: LengthPercentageAuto::length(80.0),
                        height: LengthPercentageAuto::auto(),
                    },
                    ..row(0.0)
                };
                boxed(style, filled(theme.border, 4.0), vec![done])
            }
            Kind::Stat => {
                let mut inside = vec![
                    words(el.words("label"), 12.0, 500, theme.muted),
                    words(el.attr("value").unwrap_or("0"), 26.0, 700, self.color),
                ];
                if let Some(delta) = el.attr("delta") {
                    let default = if delta.trim_start().starts_with('-') {
                        theme.danger
                    } else {
                        theme.success
                    };
                    let tone = self.tone(el, default);
                    inside.push(words(delta, 12.0, 600, theme.readable(tone, theme.surface)));
                }
                let style = Style {
                    padding: pad2(14.0, 16.0),
                    // Figures side by side fill the row between them, all as tall as the tallest.
                    flex_grow: if parent == Axis::Row { 1.0 } else { 0.0 },
                    align_self: (parent == Axis::Row).then_some(AlignSelf::STRETCH),
                    ..col(4.0)
                };
                boxed(
                    style,
                    outlined(Some(theme.surface), theme.border, 14.0),
                    inside,
                )
            }
            Kind::Note => {
                let (bg, ink) = theme.note(el.attr("tone").unwrap_or("yellow"));
                self.color = ink;
                let mut inside = Vec::new();
                if !el.text.is_empty() {
                    inside.push(words(el.text.clone(), 14.0, 500, ink));
                }
                inside.extend(self.children(el, Axis::Col));
                let style = Style {
                    padding: pad2(16.0, 16.0),
                    size: Size {
                        width: Dimension::length(168.0),
                        height: Dimension::auto(),
                    },
                    min_size: Size {
                        width: LengthPercentageAuto::auto(),
                        height: LengthPercentageAuto::length(128.0),
                    },
                    align_self: (parent != Axis::Row).then_some(AlignSelf::FLEX_START),
                    ..col(8.0)
                };
                let mut paint = filled(bg, 4.0);
                paint.shadow = 2;
                boxed(style, paint, inside)
            }
            Kind::Mindmap => {
                let drawing = diagram::mindmap(el, theme, self.sideways);
                self.diagram(drawing, parent)
            }
            Kind::Flow => {
                let drawing = diagram::flow(el, theme, self.findings, self.sideways);
                self.diagram(drawing, parent)
            }
            Kind::Chart => diagram::fluid(diagram::chart(el, theme, self.findings)),
            Kind::Table => diagram::fluid(diagram::table(el, theme, self.findings)),
            Kind::Timeline => diagram::fluid(diagram::timeline(el, theme, self.findings)),
            Kind::Sequence => {
                let drawing = diagram::sequence(el, theme, self.findings);
                self.diagram(drawing, parent)
            }
            Kind::Model => {
                let drawing = crate::solid::model(el, theme, self.findings);
                self.diagram(drawing, parent)
            }
            // Drawn by its model; the markup is refused if it is anywhere else.
            Kind::Part => Block::default(),
        }
    }

    fn diagram(&mut self, drawing: diagram::Drawing, parent: Axis) -> Block {
        Block {
            style: Style {
                flex_shrink: 0.0,
                align_self: (parent != Axis::Row).then_some(AlignSelf::FLEX_START),
                ..Default::default()
            },
            content: Content::Diagram(drawing),
            ..Default::default()
        }
    }
}

/// What a container does to the parts just put in it: a list row inside padding drops its own
/// side padding so its words line up with the heading above, and parts that keep to the left by
/// default follow a container that centres or right aligns.
fn tidy(block: &mut Block) {
    let zero = lp(0.0);
    let padded = block.style.padding.left != zero && block.style.padding.right != zero;
    let placed = matches!(
        block.style.align_items,
        AlignItems::CENTER | AlignItems::FLEX_END
    );
    for child in &mut block.children {
        let bare = child.paint.fill.is_none() && child.paint.stroke.is_none();
        if padded && bare && child.owner.as_ref().is_some_and(|o| o.kind == "item") {
            child.style.padding.left = zero;
            child.style.padding.right = zero;
        }
        if placed && child.style.align_self == Some(AlignSelf::FLEX_START) {
            child.style.align_self = None;
        }
    }
}

/// The height a stack needs for children placed by hand with a height of their own.
fn stack_height(el: &Element) -> f32 {
    el.children
        .iter()
        .map(|c| c.number("y").unwrap_or(0.0) + c.number("h").or(c.number("size")).unwrap_or(44.0))
        .fold(0.0, f32::max)
}

/// The words an outline shows for an element.
fn excerpt_of(el: &Element) -> String {
    if !el.text.is_empty() {
        return el.text.clone();
    }
    ["label", "title", "name", "value", "src"]
        .iter()
        .find_map(|a| el.attr(a))
        .unwrap_or_default()
        .to_string()
}
