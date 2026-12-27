//! A sequence diagram: who asks whom for what, in order. Each actor is a column, each message an
//! arrow one line down, and the columns stand as far apart as their words need.

use super::{Drawing, Label, block, label, mark, placed};
use crate::Finding;
use crate::layout::text::{Wrapped, wrap};
use crate::model::{Element, Kind};
use crate::paint::{Align, Rect, Shape, Style};
use crate::theme::{Rgba, Theme};

const MARGIN: f32 = 12.0;
const TEXT: f32 = 14.0;
const TITLE: (f32, u16) = (16.0, 600);
/// The widest a message's words may be before they wrap.
const WORDS: f32 = 200.0;
const LOOP: f32 = 28.0;
/// The radius of the numbered dot each message starts from.
const DOT: f32 = 9.0;
const MAX_ACTORS: usize = 12;
const MAX_MESSAGES: usize = 80;

struct Message<'a> {
    el: &'a Element,
    from: usize,
    to: usize,
    words: Wrapped,
    dashed: bool,
}

fn head(drawing: &mut Drawing, (x, y): (f32, f32), dir: f32, style: &Style) {
    let back = x - dir * 7.0;
    let color = style.stroke.map(|(c, _)| c);
    drawing.scene.shapes.push(Shape::Path(
        format!(
            "M {back:.1} {:.1} L {x:.1} {y:.1} L {back:.1} {:.1} Z",
            y - 5.0,
            y + 5.0
        ),
        Style {
            fill: color,
            ..style.clone()
        },
    ));
}

/// Messages with no `<actor>` at all name their actors themselves, in the order they appear.
fn named_by_messages(el: &Element) -> Vec<Element> {
    if el.children.iter().any(|c| c.kind == Kind::Actor) {
        return Vec::new();
    }
    let mut names: Vec<&str> = Vec::new();
    for m in el.children.iter().filter(|c| c.kind == Kind::Message) {
        for name in ["from", "to"].iter().filter_map(|end| m.attr(end)) {
            if !name.trim().is_empty() && !names.iter().any(|n| n.eq_ignore_ascii_case(name)) {
                names.push(name);
            }
        }
    }
    names
        .into_iter()
        .map(|name| Element {
            kind: Kind::Actor,
            id: format!("{}-{name}", el.id),
            named: false,
            attrs: Vec::new(),
            text: name.to_string(),
            children: Vec::new(),
            span: el.span.clone(),
            line: el.line,
        })
        .collect()
}

/// The step's number, in its sender's colour, where the message leaves.
fn step(drawing: &mut Drawing, (x, y): (f32, f32), number: usize, color: Rgba) {
    let ink = if color.contrast(Rgba::rgb(0xffffff)) >= color.contrast(Rgba::rgb(0x111827)) {
        Rgba::rgb(0xffffff)
    } else {
        Rgba::rgb(0x111827)
    };
    let dot = Rect {
        x: x - DOT,
        y: y - DOT,
        w: DOT * 2.0,
        h: DOT * 2.0,
    };
    drawing.scene.shapes.push(Shape::Ellipse(
        dot,
        Style {
            fill: Some(color),
            ..Default::default()
        },
    ));
    drawing.scene.text(Shape::Text {
        x,
        y: y + 4.0,
        text: number.to_string(),
        size: 12.0,
        weight: 700,
        color: ink,
        anchor: Align::Center,
        strike: false,
    });
}

pub(crate) fn sequence(el: &Element, theme: &Theme, findings: &mut Vec<Finding>) -> Drawing {
    let named = named_by_messages(el);
    let mut actors: Vec<(&Element, String, Label)> = el
        .children
        .iter()
        .filter(|c| c.kind == Kind::Actor)
        .chain(&named)
        .map(|c| {
            let name = match c.words("label") {
                n if n.is_empty() => c.id.clone(),
                n => n,
            };
            let made = label(&name, 13.0, 600, (14.0, 9.0), 140.0);
            (c, name, made)
        })
        .collect();
    if actors.len() > MAX_ACTORS {
        findings.push(Finding::new(
            &el.id,
            format!("only the first {MAX_ACTORS} actors are drawn"),
        ));
        actors.truncate(MAX_ACTORS);
    }
    let find = |want: &str| {
        actors
            .iter()
            .position(|(a, _, _)| a.id == want)
            .or_else(|| {
                actors
                    .iter()
                    .position(|(_, n, _)| n.eq_ignore_ascii_case(want))
            })
    };
    let mut messages: Vec<Message> = Vec::new();
    for m in el.children.iter().filter(|c| c.kind == Kind::Message) {
        let ends: Vec<Option<usize>> = ["from", "to"]
            .iter()
            .map(|end| {
                let want = m.attr(end).unwrap_or_default();
                let found = find(want);
                if found.is_none() {
                    findings.push(Finding::new(
                        &m.id,
                        format!("`{end}` names no actor: `{want}`"),
                    ));
                }
                found
            })
            .collect();
        let (Some(from), Some(to)) = (ends[0], ends[1]) else {
            continue;
        };
        if messages.len() == MAX_MESSAGES {
            findings.push(Finding::new(
                &el.id,
                format!("only the first {MAX_MESSAGES} messages are drawn; split it in two"),
            ));
            break;
        }
        messages.push(Message {
            el: m,
            from,
            to,
            // Many columns share the width, so their words wrap sooner.
            words: wrap(
                &m.words("label"),
                TEXT,
                400,
                if actors.len() > 3 { WORDS * 0.6 } else { WORDS },
                None,
            ),
            dashed: m.flag("dashed"),
        });
    }

    let mut drawing = Drawing::default();
    if actors.is_empty() {
        findings.push(Finding::new(
            &el.id,
            "needs <actor id=\"…\"> elements and <message from to> between them",
        ));
        return drawing;
    }

    // How far each column's centre is from the one before.
    let mut gaps: Vec<f32> = actors
        .windows(2)
        .map(|p| ((p[0].2.w + p[1].2.w) / 2.0 + 16.0).max(96.0))
        .collect();
    let mut right = actors.last().map_or(0.0, |a| a.2.w / 2.0);
    for m in &messages {
        let (a, b) = (m.from.min(m.to), m.from.max(m.to));
        if a == b {
            let need = LOOP + 8.0 + m.words.width + 8.0;
            match gaps.get_mut(a) {
                Some(g) => *g = g.max(need),
                None => right = right.max(need),
            }
        } else {
            let have: f32 = gaps[a..b].iter().sum();
            let need = m.words.width + 24.0;
            if need > have {
                gaps[b - 1] += need - have;
            }
        }
    }
    let mut xs = vec![MARGIN + actors[0].2.w / 2.0];
    for g in &gaps {
        xs.push(xs[xs.len() - 1] + g);
    }

    let title = el
        .attr("title")
        .map(|t| wrap(t, TITLE.0, TITLE.1, 480.0, Some(3)));
    let top = MARGIN + title.as_ref().map_or(0.0, |t| t.height() + 10.0);
    let tall = actors.iter().map(|a| a.2.h).fold(0.0, f32::max);
    let width = (xs[xs.len() - 1] + right + MARGIN)
        .max(title.as_ref().map_or(0.0, |t| t.width + MARGIN * 2.0));
    let height = top
        + tall
        + messages
            .iter()
            .map(|m| m.words.height() + 18.0 + if m.from == m.to { 16.0 } else { 0.0 })
            .sum::<f32>()
        + 16.0
        + MARGIN;
    drawing.w = width;
    drawing.h = height;

    if let Some(t) = &title {
        block(
            &mut drawing.scene,
            t,
            (MARGIN, MARGIN),
            TITLE,
            theme.text,
            Align::Start,
        );
    }
    // Each actor has a colour, and their line and the steps they take carry it.
    for (i, x) in xs.iter().enumerate() {
        drawing.scene.shapes.push(Shape::Path(
            format!("M {x:.1} {:.1} V {:.1}", top + tall, height - MARGIN),
            Style {
                stroke: Some((theme.series(i).alpha(0.3).over(theme.bg), 2.0)),
                ..Default::default()
            },
        ));
    }
    for (i, ((actor, name, made), x)) in actors.iter().zip(&xs).enumerate() {
        let (tint, ink) = theme.tinted(theme.series(i), 0.12);
        let r = Rect {
            x: x - made.w / 2.0,
            y: top,
            w: made.w,
            h: tall,
        };
        drawing.scene.shapes.push(Shape::Rect(
            r,
            Style {
                fill: Some(tint),
                stroke: Some((theme.series(i), 1.5)),
                radius: 8.0,
                ..Default::default()
            },
        ));
        made.draw(&mut drawing.scene, r, ink);
        placed(&mut drawing.scene, actor, 1, r, name);
    }

    let mut y = top + tall + 6.0;
    for (n, m) in messages.iter().enumerate() {
        let own = m.from == m.to;
        let sender = theme.series(m.from);
        let style = Style {
            stroke: Some((sender, 1.8)),
            dashed: m.dashed,
            ..Default::default()
        };
        let solid = Style {
            dashed: false,
            ..style.clone()
        };
        let words_top = y + 4.0;
        let line = words_top + m.words.height() + 4.0;
        let (x1, x2) = (xs[m.from], xs[m.to]);
        let (at, anchor) = if own {
            (x1 + LOOP + 8.0, Align::Start)
        } else {
            ((x1 + x2) / 2.0, Align::Center)
        };
        let color = if m.dashed { theme.muted } else { theme.text };
        // A patch of page behind the words, so no lifeline runs through them.
        if !m.words.lines.iter().all(String::is_empty) {
            let left = if own { at } else { at - m.words.width / 2.0 };
            drawing.scene.shapes.push(Shape::Rect(
                Rect {
                    x: left - 3.0,
                    y: words_top,
                    w: m.words.width + 6.0,
                    h: m.words.height(),
                },
                Style {
                    fill: Some(theme.bg),
                    ..Default::default()
                },
            ));
        }
        block(
            &mut drawing.scene,
            &m.words,
            (at, words_top),
            (TEXT, 400),
            color,
            anchor,
        );
        let bottom = if own {
            let back = line + 14.0;
            drawing.scene.shapes.push(Shape::Path(
                format!(
                    "M {x1:.1} {:.1} H {:.1} V {back:.1} H {:.1}",
                    line - 2.0,
                    x1 + LOOP,
                    x1 + 1.0
                ),
                style.clone(),
            ));
            head(&mut drawing, (x1 + 1.0, back), -1.0, &solid);
            back
        } else {
            let dir = if x2 > x1 { 1.0 } else { -1.0 };
            let tip = x2 - dir * 1.0;
            drawing.scene.shapes.push(Shape::Path(
                format!("M {x1:.1} {line:.1} H {tip:.1}"),
                style.clone(),
            ));
            head(&mut drawing, (tip, line), dir, &solid);
            line
        };
        step(
            &mut drawing,
            (x1, if own { line - 2.0 } else { line }),
            n + 1,
            sender,
        );
        let span = Rect {
            x: x1.min(x2),
            y,
            w: (x1 - x2).abs().max(LOOP),
            h: bottom - y + 6.0,
        };
        mark(
            &mut drawing.scene,
            &m.el.id,
            "message",
            1,
            span,
            &m.el.words("label"),
        );
        y += m.words.height() + 18.0 + if own { 16.0 } else { 0.0 };
    }
    drawing
}
