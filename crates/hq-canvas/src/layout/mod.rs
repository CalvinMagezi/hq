//! From elements to places. Each board becomes a tree of boxes (`widgets` turns every element
//! into boxes, words and marks), the boxes are solved as flexbox and grid by `taffy` with text
//! measured in the real font, and the solved tree is painted into a [`Scene`] while the checks
//! watch: what is cut off, too faint to read or too small to press.

pub(crate) mod text;

use taffy::prelude::*;

use crate::diagram::{Drawing, Fluid};
use crate::lint::{self, Finding, Seen};
use crate::model::{Canvas, Element, Kind};
use crate::paint::{Align, Rect, Scene, Shape, Style as Paint};
use crate::theme::{self, Rgba, Theme};
use crate::{Assets, CanvasError, Layout, Placed};

/// Words to set in a box.
#[derive(Debug, Clone)]
pub(crate) struct Words {
    pub text: String,
    pub size: f32,
    pub weight: u16,
    pub color: Rgba,
    pub align: Align,
    pub max_lines: Option<usize>,
    pub strike: bool,
    /// Faint on purpose (a placeholder), so the contrast check leaves it alone.
    pub faint: bool,
}

#[derive(Default)]
pub(crate) enum Content {
    #[default]
    None,
    Words(Words),
    Icon(&'static str, Rgba),
    Image {
        href: String,
        natural: (f32, f32),
        cover: bool,
    },
    Diagram(Drawing),
    Fluid(Box<dyn Fluid>),
}

/// One box on its way to the page.
#[derive(Default)]
pub(crate) struct Block {
    /// The element this box stands for. Boxes a part is made of have none.
    pub owner: Option<Owner>,
    pub style: Style,
    pub paint: Paint,
    pub ellipse: bool,
    /// Grows only into room nothing else wants, and is drawn at its own size there.
    pub spare_only: bool,
    pub opacity: Option<f32>,
    pub content: Content,
    pub children: Vec<Block>,
}

pub(crate) struct Owner {
    pub id: String,
    pub kind: &'static str,
    pub text: String,
    pub tappable: bool,
}

/// The first words of a text, for outlines.
pub(crate) fn excerpt(text: &str) -> String {
    let flat = text.replace('\n', " ");
    let mut out: String = flat.chars().take(48).collect();
    if flat.chars().count() > 48 {
        out.push('…');
    }
    out
}

/// Gap between boards on the plane, and the room above each for its name.
const BOARD_GAP: f32 = 96.0;
/// Boards without a place of their own are set in rows no wider than this.
const ROW_WIDTH: f32 = 3200.0;
/// The largest a board that grows with its content may become.
const MAX_SIDE: f32 = 12_000.0;

struct BoardSpec {
    w: Option<f32>,
    h: Option<f32>,
    scale: f32,
    /// A board of diagrams with no shape of its own to keep: it takes the diagrams' size.
    hugs_diagrams: bool,
}

/// The narrowest a board sized by its diagrams becomes, which is a phone's width.
const NARROWEST: f32 = 390.0;
/// The most a diagram is enlarged to fill a board.
const MAX_ENLARGE: f32 = 2.5;

/// Whether the board is there to show diagrams, with at most a heading beside them.
fn diagrams_only(el: &Element) -> bool {
    el.kind == Kind::Board
        && el.children.iter().any(|c| c.kind.is_diagram())
        && el.children.iter().all(|c| {
            c.kind.is_diagram()
                || matches!(
                    c.kind,
                    Kind::Text | Kind::Divider | Kind::Spacer | Kind::Badge
                )
        })
}

fn board_spec(el: &Element, findings: &mut Vec<Finding>) -> BoardSpec {
    let default = if el.kind == Kind::Board {
        "phone"
    } else {
        "auto"
    };
    let size = el
        .attr("size")
        .filter(|_| el.kind == Kind::Board)
        .unwrap_or(default);
    let mut spec = if size == "auto" {
        BoardSpec {
            w: None,
            h: None,
            scale: 2.0,
            hugs_diagrams: false,
        }
    } else if let Some((w, h, scale)) = theme::board_size(size) {
        BoardSpec {
            w: Some(w),
            h,
            scale,
            hugs_diagrams: false,
        }
    } else if let Some((w, h)) = size
        .split_once('x')
        .and_then(|(w, h)| Some((w.trim().parse().ok()?, h.trim().parse().ok()?)))
    {
        BoardSpec {
            w: Some(w),
            h: Some(h),
            scale: 2.0,
            hugs_diagrams: false,
        }
    } else {
        findings.push(Finding::new(
            &el.id,
            format!("`{size}` is not a size; use {}", theme::BOARD_SIZES),
        ));
        BoardSpec {
            w: Some(390.0),
            h: Some(844.0),
            scale: 2.0,
            hugs_diagrams: false,
        }
    };
    if el.kind == Kind::Board {
        for (name, side) in [("w", &mut spec.w), ("h", &mut spec.h)] {
            match el.attr(name) {
                Some("hug" | "auto") => *side = None,
                Some(_) => {
                    if let Some(v) = el.number(name) {
                        *side = Some(v);
                    }
                }
                None => {}
            }
        }
    }
    // A screen size says nothing about the shape a diagram needs, so it does not hold one. A
    // slide or a poster keeps its shape, and the diagram is scaled into it.
    let screen = matches!(
        size,
        "phone" | "small-phone" | "tablet" | "desktop" | "auto"
    );
    if screen && diagrams_only(el) && el.attr("w").is_none() && el.attr("h").is_none() {
        spec.w = None;
        spec.h = None;
        spec.scale = 2.0;
        spec.hugs_diagrams = true;
    }
    spec.w = spec.w.map(|v| v.clamp(16.0, MAX_SIDE));
    spec.h = spec.h.map(|v| v.clamp(16.0, MAX_SIDE));
    spec
}

fn board_theme(
    canvas: &Element,
    board: &Element,
    assets: &dyn Assets,
    findings: &mut Vec<Finding>,
) -> Theme {
    let pick = |name: &str| board.attr(name).or_else(|| canvas.attr(name));
    let brand = pick("brand").and_then(|name| {
        let found = assets.brand(name);
        if found.is_none() {
            findings.push(Finding::new(
                &board.id,
                format!("there is no brand `{name}`; canvas help lists the brands"),
            ));
        }
        Some((name, found?))
    });
    let dark = match pick("theme") {
        Some(t) => t == "dark",
        None => brand.as_ref().is_some_and(|(_, b)| b.dark),
    };
    if let Some(t) = pick("theme")
        && !matches!(t, "light" | "dark")
    {
        findings.push(Finding::new(
            &board.id,
            format!("`{t}` is not a theme; use light or dark"),
        ));
    }
    let accent = pick("accent").and_then(|a| {
        let c = theme::parse_hex(a.trim());
        if c.is_none() {
            findings.push(Finding::new(
                &board.id,
                format!("the accent `{a}` is not a hex colour like #0f766e"),
            ));
        }
        c
    });
    let accent = accent.or_else(|| theme::parse_hex(brand.as_ref()?.1.accent.trim()));
    let mut theme = Theme::new(dark, accent);
    if let Some((name, brand)) = &brand {
        theme.wear(name, brand);
    }
    theme
}

pub(crate) fn layout(canvas: &Canvas, assets: &dyn Assets) -> Result<Layout, CanvasError> {
    let root = &canvas.root;
    let mut findings = Vec::new();
    let mut boards = Vec::new();
    let background = if root.attr("theme") == Some("dark") {
        "#06070a"
    } else {
        "#eceef2"
    };

    // Where the next board without a place of its own goes.
    let (mut next_x, mut next_y, mut row_tall) = (0.0f32, 0.0f32, 0.0f32);
    for el in &root.children {
        let spec = board_spec(el, &mut findings);
        let theme = board_theme(root, el, assets, &mut findings);
        let Drawn {
            w,
            h,
            bg,
            scene,
            findings: found,
        } = best(el, &spec, &theme, assets)?;
        findings.extend(found);
        let placed_by_hand = el.number("x").is_some() || el.number("y").is_some();
        let (x, y) = if el.kind == Kind::Board && placed_by_hand {
            (el.number("x").unwrap_or(0.0), el.number("y").unwrap_or(0.0))
        } else {
            if next_x > 0.0 && next_x + w > ROW_WIDTH {
                next_x = 0.0;
                next_y += row_tall + BOARD_GAP;
                row_tall = 0.0;
            }
            let at = (next_x, next_y);
            next_x += w + BOARD_GAP;
            row_tall = row_tall.max(h);
            at
        };
        boards.push(crate::Board {
            id: el.id.clone(),
            name: el
                .attr("name")
                .map(str::to_string)
                .unwrap_or_else(|| el.id.clone()),
            x,
            y,
            w,
            h,
            scale: spec.scale,
            bg,
            scene,
        });
    }
    Ok(Layout {
        boards,
        findings,
        background: background.to_string(),
    })
}

/// One board laid out and painted.
struct Drawn {
    w: f32,
    h: f32,
    bg: Rgba,
    scene: Scene,
    findings: Vec<Finding>,
}

/// How much larger than written a slide is set, largest first. A slide with room to spare would
/// otherwise carry words as small as a screen's, which nobody reads from across a table.
const SLIDE_ZOOM: [f32; 3] = [1.5, 1.3, 1.15];
/// The width a board with no size of its own wraps its rows to, so a phone can read it.
const WRAPPED: f32 = 640.0;

fn wraps(el: &Element) -> bool {
    (el.kind == Kind::Row && el.flag("wrap")) || el.children.iter().any(wraps)
}

/// The board at its best: a sparse slide set larger, a wrapping board no wider than a phone
/// reads. A change of size is kept only when it costs nothing, so nothing that fitted stops
/// fitting.
fn best(
    el: &Element,
    spec: &BoardSpec,
    theme: &Theme,
    assets: &dyn Assets,
) -> Result<Drawn, CanvasError> {
    let plain = board(el, spec, theme, assets, spec.w, 1.0)?;
    let costs_nothing = |other: &Drawn| other.findings.iter().all(|f| plain.findings.contains(f));
    let slide = el.kind == Kind::Board
        && el.attr("size") == Some("slide")
        && el.attr("w").is_none()
        && el.attr("h").is_none();
    if slide {
        for zoom in SLIDE_ZOOM {
            let larger = board(el, spec, theme, assets, spec.w, zoom)?;
            if costs_nothing(&larger) {
                return Ok(larger);
            }
        }
    } else if spec.w.is_none() && !spec.hugs_diagrams && plain.w > WRAPPED && wraps(el) {
        let narrow = board(el, spec, theme, assets, Some(WRAPPED), 1.0)?;
        if costs_nothing(&narrow) {
            return Ok(narrow);
        }
    }
    Ok(plain)
}

/// Lays out one board `width` wide and paints it, with everything set `zoom` times larger.
fn board(
    el: &Element,
    spec: &BoardSpec,
    theme: &Theme,
    assets: &dyn Assets,
    width: Option<f32>,
    zoom: f32,
) -> Result<Drawn, CanvasError> {
    let mut drawn_scene = Scene::default();
    let mut found = Vec::new();
    let (scene, findings) = (&mut drawn_scene, &mut found);
    let sideways = spec.w.zip(spec.h).is_some_and(|(w, h)| w >= h * 1.4);
    let mut cx = crate::widgets::Cx {
        theme,
        assets,
        findings: &mut *findings,
        color: theme.text,
        align: Align::Start,
        sideways,
    };
    let (mut block, bg) = cx.board(el);
    if diagrams_only(el) {
        frame_diagrams(&mut block, spec.hugs_diagrams);
    }
    let solved = Solved::new(block, width.map(|w| w / zoom), spec.h.map(|h| h / zoom))?;
    let (w, h) = solved.size();
    let (w, h) = (w.min(MAX_SIDE), h.min(MAX_SIDE));
    if zoom != 1.0 {
        scene.shapes.push(Shape::Shift(0.0, 0.0, zoom));
    }
    scene.shapes.push(Shape::Rect(
        Rect {
            x: 0.0,
            y: 0.0,
            w,
            h,
        },
        Paint {
            fill: Some(bg),
            ..Default::default()
        },
    ));
    let mut painter = Painter {
        tree: &solved.tree,
        scene: &mut *scene,
        findings: &mut *findings,
        seen: Vec::new(),
    };
    painter.paint(solved.root, (0.0, 0.0), bg, None, 0)?;
    let seen = painter.seen;
    let touch = el.kind == Kind::Board && w <= 900.0 && h >= 600.0;
    lint::boxes(&seen, &el.id, (w, h), touch, findings);
    if zoom != 1.0 {
        scene.shapes.push(Shape::EndShift);
        for p in &mut scene.placed {
            (p.x, p.y, p.w, p.h) = (p.x * zoom, p.y * zoom, p.w * zoom, p.h * zoom);
        }
    }
    let (w, h) = (width.unwrap_or(w * zoom), spec.h.unwrap_or(h * zoom));
    let size = el.attr("size").unwrap_or("");
    let close_up = matches!(size, "desktop" | "tablet" | "a4") && !spec.hugs_diagrams;
    let page = lint::Page {
        on_phone: !close_up,
        sideways,
        filled: el.kind == Kind::Board
            && width.is_some()
            && spec.h.is_some()
            && !matches!(size, "" | "phone" | "small-phone" | "tablet" | "a4"),
    };
    lint::page(&scene.shapes, &el.id, (w, h), &page, findings);
    if seen.is_empty() {
        findings.push(Finding::new(&el.id, "the board is empty"));
    }
    Ok(Drawn {
        w,
        h,
        bg,
        scene: drawn_scene,
        findings: found,
    })
}

/// Draws a diagram that fits itself. In a frame of a fixed shape it is enlarged to fill, as the
/// other diagrams are, and [`Painter::diagram`] shrinks it when it is too tall.
fn fitted(f: &dyn Fluid, rect: Rect, framed: bool, findings: &mut Vec<Finding>) -> Drawing {
    if !framed {
        return f.draw(rect.w, rect.h, findings);
    }
    let natural = f.natural_width();
    let k = (rect.w / natural.max(1.0))
        .min(rect.h / f.height(natural).max(1.0))
        .clamp(1.0, MAX_ENLARGE);
    let width = rect.w / k;
    let mut tall = f.height(width);
    if f.fills_height(width) {
        tall = tall.max(rect.h / k);
    }
    f.draw(width, tall, findings)
}

/// Places the diagrams of a board that shows little else: a board sized by them is as wide as
/// they are (headings wrap to that), and a board with a shape of its own scales them into what is
/// left of it.
fn frame_diagrams(board: &mut Block, hugs: bool) {
    let widest = board
        .children
        .iter()
        .filter_map(|c| match &c.content {
            Content::Diagram(d) => Some(d.w),
            Content::Fluid(f) => Some(f.natural_width()),
            _ => None,
        })
        .fold(0.0, f32::max);
    if hugs {
        board.style.min_size.width = LengthPercentageAuto::length(NARROWEST);
    }
    for child in &mut board.children {
        if matches!(child.content, Content::Diagram(_) | Content::Fluid(_)) {
            child.style.align_self = Some(AlignSelf::CENTER);
            if !hugs {
                child.style.align_self = Some(AlignSelf::STRETCH);
                child.style.flex_grow = 1.0;
                child.style.flex_shrink = 1.0;
                child.style.flex_basis = Dimension::length(0.0);
                child.style.min_size = Size {
                    width: LengthPercentageAuto::length(0.0),
                    height: LengthPercentageAuto::length(0.0),
                };
            }
        } else if hugs {
            child.style.max_size.width = LengthPercentageAuto::length(widest.max(NARROWEST - 48.0));
        }
    }
}

struct Solved {
    tree: TaffyTree<Block>,
    root: NodeId,
}

impl Solved {
    fn new(mut block: Block, w: Option<f32>, h: Option<f32>) -> Result<Self, CanvasError> {
        let mut tree: TaffyTree<Block> = TaffyTree::new();
        tree.disable_rounding();
        block.style.size = Size {
            width: w.map_or(Dimension::auto(), Dimension::length),
            height: h.map_or(Dimension::auto(), Dimension::length),
        };
        let root = insert(&mut tree, block)?;
        let space = Size {
            width: w.map_or(AvailableSpace::MaxContent, AvailableSpace::Definite),
            height: h.map_or(AvailableSpace::MaxContent, AvailableSpace::Definite),
        };
        tree.compute_layout_with_measure(root, space, |inputs, _, block, style| {
            taffy::compute_leaf_layout(
                inputs,
                style,
                |_, _| 0.0,
                |known, available| measure(known, available, block.as_deref()),
            )
        })
        .map_err(failed)?;
        Ok(Solved { tree, root })
    }

    fn size(&self) -> (f32, f32) {
        self.tree
            .layout(self.root)
            .map_or((0.0, 0.0), |l| (l.size.width.ceil(), l.size.height.ceil()))
    }
}

fn failed(e: taffy::TaffyError) -> CanvasError {
    CanvasError::Render(format!("layout failed: {e}"))
}

fn insert(tree: &mut TaffyTree<Block>, mut block: Block) -> Result<NodeId, CanvasError> {
    let children = std::mem::take(&mut block.children)
        .into_iter()
        .map(|c| insert(tree, c))
        .collect::<Result<Vec<_>, _>>()?;
    let style = block.style.clone();
    let node = if children.is_empty() {
        tree.new_leaf_with_context(style, block).map_err(failed)?
    } else {
        let node = tree.new_with_children(style, &children).map_err(failed)?;
        tree.set_node_context(node, Some(block)).map_err(failed)?;
        node
    };
    Ok(node)
}

/// How big a box of words, a picture or a diagram wants to be.
fn measure(
    known: Size<Option<f32>>,
    available: Size<AvailableSpace>,
    block: Option<&Block>,
) -> Size<f32> {
    let fixed = |w: f32, h: f32| Size {
        width: known.width.unwrap_or(w),
        height: known.height.unwrap_or(h),
    };
    match block.map(|b| &b.content) {
        Some(Content::Words(words)) => {
            let max = known.width.unwrap_or(match available.width {
                AvailableSpace::Definite(w) => w,
                AvailableSpace::MaxContent => f32::MAX,
                AvailableSpace::MinContent if words.max_lines == Some(1) => 24.0,
                AvailableSpace::MinContent => {
                    text::widest_word(&words.text, words.size, words.weight)
                }
            });
            let set = text::wrap(&words.text, words.size, words.weight, max, words.max_lines);
            fixed(set.width.ceil(), set.height())
        }
        Some(Content::Image { natural, .. }) => {
            let (nw, nh) = *natural;
            let ratio = if nw > 0.0 { nh / nw } else { 0.6 };
            match (known.width, known.height) {
                (Some(w), None) => fixed(w, w * ratio),
                (None, Some(h)) => fixed(h / ratio.max(0.001), h),
                _ => {
                    let w = match available.width {
                        AvailableSpace::Definite(a) => nw.min(a),
                        _ => nw,
                    };
                    fixed(w, w * ratio)
                }
            }
        }
        Some(Content::Diagram(d)) => fixed(d.w, d.h),
        Some(Content::Fluid(f)) => {
            let w = known.width.unwrap_or(match available.width {
                AvailableSpace::Definite(a) => a.min(f.natural_width()),
                AvailableSpace::MaxContent => f.natural_width(),
                AvailableSpace::MinContent => f.min_width(),
            });
            fixed(w, f.height(w))
        }
        _ => fixed(0.0, 0.0),
    }
}

struct Painter<'a> {
    tree: &'a TaffyTree<Block>,
    scene: &'a mut Scene,
    findings: &'a mut Vec<Finding>,
    seen: Vec<Seen>,
}

impl Painter<'_> {
    /// Paints one box and what is in it. `under` is the colour behind it, `parent` the nearest
    /// element above it.
    fn paint(
        &mut self,
        node: NodeId,
        origin: (f32, f32),
        under: Rgba,
        parent: Option<usize>,
        depth: usize,
    ) -> Result<(), CanvasError> {
        let layout = self.tree.layout(node).map_err(failed)?;
        let rect = Rect {
            x: origin.0 + layout.location.x,
            y: origin.1 + layout.location.y,
            w: layout.size.width,
            h: layout.size.height,
        };
        let Some(block) = self.tree.get_node_context(node) else {
            return Ok(());
        };

        let mut parent = parent;
        let mut depth = depth;
        if let Some(owner) = &block.owner {
            self.seen.push(Seen {
                id: owner.id.clone(),
                rect,
                parent,
                free: block.style.position == Position::Absolute,
                tappable: owner.tappable,
            });
            self.scene.placed.push(Placed {
                id: owner.id.clone(),
                kind: owner.kind,
                depth,
                x: rect.x,
                y: rect.y,
                w: rect.w,
                h: rect.h,
                text: excerpt(&owner.text),
            });
            parent = Some(self.seen.len() - 1);
            depth += 1;
        }

        if let Some(opacity) = block.opacity {
            self.scene.shapes.push(Shape::Fade(opacity));
        }
        let mut under = under;
        let paint = &block.paint;
        if paint.fill.is_some() || paint.stroke.is_some() || paint.shadow > 0 {
            let mut paint = paint.clone();
            let mut r = rect;
            // A border is drawn inside the box.
            if let Some((_, width)) = paint.stroke {
                r.x += width / 2.0;
                r.y += width / 2.0;
                r.w -= width;
                r.h -= width;
            }
            if let Some(fill) = paint.fill {
                under = fill.over(under);
            } else {
                paint.shadow = 0;
            }
            self.scene.shapes.push(if block.ellipse {
                Shape::Ellipse(r, paint)
            } else {
                Shape::Rect(r, paint)
            });
        }

        match &block.content {
            Content::None => {}
            Content::Words(words) => {
                // Words keep inside the box's own padding.
                let (pad, line) = (layout.padding, layout.border);
                let inside = Rect {
                    x: rect.x + pad.left + line.left,
                    y: rect.y + pad.top + line.top,
                    w: rect.w - pad.left - pad.right - line.left - line.right,
                    h: rect.h - pad.top - pad.bottom - line.top - line.bottom,
                };
                self.words(words, inside, under, parent);
            }
            Content::Icon(name, color) => self.scene.shapes.push(Shape::Icon(rect, name, *color)),
            Content::Image { href, cover, .. } => self.scene.shapes.push(Shape::Image {
                rect,
                href: href.clone(),
                cover: *cover,
                radius: block.paint.radius,
            }),
            Content::Diagram(drawing) => {
                let centred = block.style.flex_grow > 0.0;
                self.diagram(drawing, rect, centred, depth);
            }
            Content::Fluid(f) => {
                let framed = block.style.flex_grow > 0.0 && !block.spare_only;
                let drawing = fitted(f.as_ref(), rect, framed, self.findings);
                self.diagram(&drawing, rect, framed, depth);
            }
        }

        for child in self.tree.children(node).map_err(failed)? {
            self.paint(child, (rect.x, rect.y), under, parent, depth)?;
        }
        if block.opacity.is_some() {
            self.scene.shapes.push(Shape::EndFade);
        }
        Ok(())
    }

    fn words(&mut self, words: &Words, rect: Rect, under: Rgba, owner: Option<usize>) {
        let set = text::wrap(
            &words.text,
            words.size,
            words.weight,
            rect.w,
            words.max_lines,
        );
        let id = owner.map(|i| self.seen[i].id.clone()).unwrap_or_default();
        if set.cut {
            self.findings.push(Finding::new(
                &id,
                "its text does not fit and is cut with an ellipsis",
            ));
        }
        if !words.text.trim().is_empty() && !words.faint {
            let ink = words.color.over(under);
            let ratio = ink.contrast(under);
            let large = words.size >= 18.0 || (words.size >= 14.0 && words.weight >= 700);
            let need = if large { 3.0 } else { 4.5 };
            if ratio < need {
                self.findings.push(Finding::new(
                    &id,
                    format!(
                        "text {} on {} has a contrast of {ratio:.1}; it needs {need} to be read",
                        ink.hex(),
                        under.hex()
                    ),
                ));
            }
            if words.size < 11.0 {
                self.findings.push(Finding::new(
                    &id,
                    format!(
                        "text of size {:.0} is too small to read on a phone",
                        words.size
                    ),
                ));
            }
        }
        let (x, anchor) = match words.align {
            Align::Start => (rect.x, Align::Start),
            Align::Center => (rect.x + rect.w / 2.0, Align::Center),
            Align::End => (rect.right(), Align::End),
        };
        // Centred in the box's height when the box is taller than the words.
        let top = rect.y + ((rect.h - set.height()) / 2.0).max(0.0);
        for (i, line) in set.lines.iter().enumerate() {
            if line.is_empty() {
                continue;
            }
            self.scene.text(Shape::Text {
                x,
                y: top + set.baseline(i),
                text: line.clone(),
                size: words.size,
                weight: words.weight,
                color: words.color,
                anchor,
                strike: words.strike,
            });
        }
    }

    /// Draws a diagram in its box, scaled to the box when the box was made to fit the board.
    fn diagram(&mut self, drawing: &Drawing, rect: Rect, centred: bool, depth: usize) {
        let fit = (rect.w / drawing.w.max(1.0)).min(rect.h / drawing.h.max(1.0));
        let k = if fit > 0.0 { fit.min(MAX_ENLARGE) } else { 1.0 };
        let (mut dx, mut dy) = (rect.x, rect.y);
        if centred {
            dx += (rect.w - drawing.w * k) / 2.0;
            dy += (rect.h - drawing.h * k) / 2.0;
        }
        let k = if centred { k } else { k.min(1.0) };
        self.scene.shapes.push(Shape::Shift(dx, dy, k));
        self.scene
            .shapes
            .extend(drawing.scene.shapes.iter().cloned());
        self.scene.shapes.push(Shape::EndShift);
        self.scene.needs_system_fonts |= drawing.scene.needs_system_fonts;
        self.scene
            .placed
            .extend(drawing.scene.placed.iter().map(|p| Placed {
                depth: depth + p.depth,
                x: p.x * k + dx,
                y: p.y * k + dy,
                w: p.w * k,
                h: p.h * k,
                ..p.clone()
            }));
    }
}
