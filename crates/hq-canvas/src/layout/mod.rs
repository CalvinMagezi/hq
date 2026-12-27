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
        }
    } else if let Some((w, h, scale)) = theme::board_size(size) {
        BoardSpec {
            w: Some(w),
            h,
            scale,
        }
    } else if let Some((w, h)) = size
        .split_once('x')
        .and_then(|(w, h)| Some((w.trim().parse().ok()?, h.trim().parse().ok()?)))
    {
        BoardSpec {
            w: Some(w),
            h: Some(h),
            scale: 2.0,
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
    spec.w = spec.w.map(|v| v.clamp(16.0, MAX_SIDE));
    spec.h = spec.h.map(|v| v.clamp(16.0, MAX_SIDE));
    spec
}

fn board_theme(canvas: &Element, board: &Element, findings: &mut Vec<Finding>) -> Theme {
    let pick = |name: &str| board.attr(name).or_else(|| canvas.attr(name));
    let dark = pick("theme") == Some("dark");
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
    Theme::new(dark, accent)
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
        let theme = board_theme(root, el, &mut findings);
        let mut scene = Scene::default();
        let (w, h, bg) = board(el, &spec, &theme, assets, &mut scene, &mut findings)?;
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

/// Lays out one board and paints it. Returns its size and background.
fn board(
    el: &Element,
    spec: &BoardSpec,
    theme: &Theme,
    assets: &dyn Assets,
    scene: &mut Scene,
    findings: &mut Vec<Finding>,
) -> Result<(f32, f32, Rgba), CanvasError> {
    let mut cx = crate::widgets::Cx {
        theme,
        assets,
        findings,
        color: theme.text,
        align: Align::Start,
    };
    let (block, bg) = cx.board(el);
    let solved = Solved::new(block, spec.w, spec.h)?;
    let (w, h) = solved.size();
    let (w, h) = (w.min(MAX_SIDE), h.min(MAX_SIDE));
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
        scene,
        findings,
        seen: Vec::new(),
    };
    painter.paint(solved.root, (0.0, 0.0), bg, None, 0)?;
    let seen = painter.seen;
    let touch = el.kind == Kind::Board && w <= 900.0 && h >= 600.0;
    lint::boxes(&seen, &el.id, (w, h), touch, findings);
    if seen.is_empty() {
        findings.push(Finding::new(&el.id, "the board is empty"));
    }
    Ok((w, h, bg))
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
            Content::Words(words) => self.words(words, rect, under, parent),
            Content::Icon(name, color) => self.scene.shapes.push(Shape::Icon(rect, name, *color)),
            Content::Image { href, cover, .. } => self.scene.shapes.push(Shape::Image {
                rect,
                href: href.clone(),
                cover: *cover,
                radius: block.paint.radius,
            }),
            Content::Diagram(drawing) => self.diagram(drawing, rect, depth),
            Content::Fluid(f) => {
                let drawing = f.draw(rect.w, rect.h, self.findings);
                self.diagram(&drawing, rect, depth);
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

    fn diagram(&mut self, drawing: &Drawing, rect: Rect, depth: usize) {
        let (dx, dy) = (rect.x, rect.y);
        self.scene.shapes.push(Shape::Shift(dx, dy));
        self.scene
            .shapes
            .extend(drawing.scene.shapes.iter().cloned());
        self.scene.shapes.push(Shape::EndShift);
        self.scene.needs_system_fonts |= drawing.scene.needs_system_fonts;
        self.scene
            .placed
            .extend(drawing.scene.placed.iter().map(|p| Placed {
                depth: depth + p.depth,
                x: p.x + dx,
                y: p.y + dy,
                ..p.clone()
            }));
    }
}
