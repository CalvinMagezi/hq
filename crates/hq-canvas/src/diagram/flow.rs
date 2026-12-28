//! A flowchart or user flow: steps in ranks, links between them. The method is the usual layered
//! one: links that close a loop are set aside, every step is put one rank below the deepest step
//! leading to it, links spanning several ranks get a stand-in in each, and steps within a rank are
//! ordered and nudged towards their neighbours so lines cross as little as possible.

use std::collections::HashMap;

use super::{Drawing, Label, PHONE_LIMIT, label, may_be_wide, placed};
use crate::Finding;
use crate::model::{Element, Kind};
use crate::paint::{Align, Rect, Shape, Style};
use crate::theme::Theme;

const RANK_GAP: f32 = 44.0;
const SIBLING_GAP: f32 = 24.0;
const MARGIN: f32 = 12.0;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Look {
    Box,
    Round,
    Pill,
    Decision,
}

struct Step<'a> {
    el: &'a Element,
    label: Label,
    look: Look,
    w: f32,
    h: f32,
}

struct Edge {
    from: usize,
    to: usize,
    text: String,
    dashed: bool,
    /// Whether it closes a loop, and so is routed around the side.
    back: bool,
}

/// Finds the links that close a loop with a depth first walk, in the order written.
fn mark_loops(n: usize, edges: &mut [Edge]) {
    let mut out: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (i, e) in edges.iter().enumerate() {
        out[e.from].push(i);
    }
    // 0 not seen, 1 on the current path, 2 done.
    let mut state = vec![0u8; n];
    for start in 0..n {
        if state[start] != 0 {
            continue;
        }
        let mut path = vec![(start, 0usize)];
        state[start] = 1;
        while let Some((node, next)) = path.last_mut() {
            let node = *node;
            let Some(&edge) = out[node].get(*next) else {
                state[node] = 2;
                path.pop();
                continue;
            };
            *next += 1;
            let to = edges[edge].to;
            match state[to] {
                0 => {
                    state[to] = 1;
                    path.push((to, 0));
                }
                1 => edges[edge].back = true,
                _ => {}
            }
        }
    }
}

/// The rank of each step: the longest way down to it.
fn ranks(n: usize, edges: &[Edge]) -> Vec<usize> {
    let mut rank = vec![0; n];
    // The links that are left form no loop, so n passes settle every rank.
    for _ in 0..n {
        let mut changed = false;
        for e in edges.iter().filter(|e| !e.back) {
            if rank[e.to] < rank[e.from] + 1 {
                rank[e.to] = rank[e.from] + 1;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    rank
}

fn parse_look(el: &Element) -> Look {
    match el.attr("shape") {
        Some("round" | "start" | "end" | "pill") => Look::Pill,
        Some("decision" | "diamond") => Look::Decision,
        Some("card") => Look::Round,
        _ => Look::Box,
    }
}

/// The flow as written, or turned to run downwards when written across and too wide for a phone.
pub(crate) fn flow(
    el: &Element,
    theme: &Theme,
    findings: &mut Vec<Finding>,
    sideways: bool,
) -> Drawing {
    let across = matches!(
        el.attr("direction"),
        Some("right" | "across" | "horizontal")
    );
    let before = findings.len();
    let drawing = draw(el, theme, findings, across);
    if across && drawing.w > PHONE_LIMIT && !may_be_wide(el, sideways) {
        findings.truncate(before);
        let down = draw(el, theme, findings, false);
        if down.w < drawing.w {
            return down;
        }
    }
    drawing
}

fn draw(el: &Element, theme: &Theme, findings: &mut Vec<Finding>, across: bool) -> Drawing {
    let steps: Vec<Step> = el
        .children
        .iter()
        .filter(|c| c.kind == Kind::Step)
        .map(|c| {
            let look = parse_look(c);
            let words = c.words("label");
            let label = label(&words, 15.0, 500, (16.0, 11.0), 170.0);
            let (w, h) = match look {
                // A diamond holds its words in the middle, so it needs more room around them.
                Look::Decision => ((label.w * 1.45).max(96.0), (label.h * 1.75).max(64.0)),
                _ => (label.w.max(96.0), label.h),
            };
            Step {
                el: c,
                label,
                look,
                w,
                h,
            }
        })
        .collect();
    let mut drawing = Drawing::default();
    if steps.is_empty() {
        findings.push(Finding::new(&el.id, "the flow has no <step>"));
        return drawing;
    }
    let by_id: HashMap<&str, usize> = steps
        .iter()
        .enumerate()
        .map(|(i, s)| (s.el.id.as_str(), i))
        .collect();
    let mut edges = Vec::new();
    // Steps written with no links at all are read in the order they are written.
    if !el.children.iter().any(|c| c.kind == Kind::Link) {
        edges.extend((1..steps.len()).map(|to| Edge {
            from: to - 1,
            to,
            text: String::new(),
            dashed: false,
            back: false,
        }));
    }
    for link in el.children.iter().filter(|c| c.kind == Kind::Link) {
        // A step is named by its id, or else by its words.
        let end = |name: &str| {
            let want = link.attr(name)?;
            by_id.get(want).copied().or_else(|| {
                steps
                    .iter()
                    .position(|s| s.el.words("label").eq_ignore_ascii_case(want))
            })
        };
        match (end("from"), end("to")) {
            (Some(from), Some(to)) if from != to => edges.push(Edge {
                from,
                to,
                text: link.attr("label").unwrap_or_default().to_string(),
                dashed: link.flag("dashed"),
                back: false,
            }),
            _ => findings.push(Finding::new(
                &link.id,
                format!(
                    "the link from `{}` to `{}` names a step that is not in this flow, so it is not drawn",
                    link.attr("from").unwrap_or(""),
                    link.attr("to").unwrap_or("")
                ),
            )),
        }
    }
    if steps.len() > 1 {
        for (i, s) in steps.iter().enumerate() {
            if !edges.iter().any(|e| e.from == i || e.to == i) {
                findings.push(Finding::new(&s.el.id, "no link leads to or from this step"));
            }
        }
    }

    let n = steps.len();
    mark_loops(n, &mut edges);
    let rank = ranks(n, &edges);
    let depth = rank.iter().copied().max().unwrap_or(0) + 1;

    // Slots are the steps and, for long links, one stand-in per rank they pass through. All sizes
    // are in "down" coordinates: `wide` runs along a rank, `long` down the flow.
    let size = |s: &Step| if across { (s.h, s.w) } else { (s.w, s.h) };
    let mut wide: Vec<f32> = steps.iter().map(|s| size(s).0).collect();
    let mut long: Vec<f32> = steps.iter().map(|s| size(s).1).collect();
    let mut ranked: Vec<Vec<usize>> = vec![Vec::new(); depth];
    for i in 0..n {
        ranked[rank[i]].push(i);
    }
    let mut chains: Vec<Vec<usize>> = Vec::new();
    let mut links: Vec<(usize, usize)> = Vec::new();
    for e in &edges {
        let mut chain = vec![e.from];
        if !e.back && rank[e.to] > rank[e.from] + 1 {
            let between = ranked.iter_mut().take(rank[e.to]).skip(rank[e.from] + 1);
            for row in between {
                let slot = wide.len();
                wide.push(0.0);
                long.push(0.0);
                row.push(slot);
                chain.push(slot);
            }
        }
        chain.push(e.to);
        if !e.back {
            links.extend(chain.windows(2).map(|w| (w[0], w[1])));
        }
        chains.push(chain);
    }

    order(&mut ranked, &links, wide.len());
    let x = spread(&ranked, &links, &wide);

    // Down the flow: each rank is as long as its longest step, links with words get more room.
    let labelled_gap = edges.iter().any(|e| !e.text.is_empty());
    let gap = RANK_GAP
        + match (labelled_gap, across) {
            (true, true) => 40.0,
            (true, false) => 20.0,
            _ => 0.0,
        };
    let mut y = vec![0.0; wide.len()];
    let mut top = MARGIN;
    for row in &ranked {
        let tall = row.iter().map(|&i| long[i]).fold(0.0, f32::max);
        for &i in row {
            y[i] = top + tall / 2.0;
            // A long link's stand-in is as long as its rank, so the link turns in the gaps
            // between ranks with the others and never beside a step or through its words.
            if i >= n {
                long[i] = tall;
            }
        }
        top += tall + gap;
    }
    let length = top - gap + MARGIN;
    let min_x = (0..wide.len())
        .map(|i| x[i] - wide[i] / 2.0)
        .fold(f32::MAX, f32::min);
    let max_x = (0..wide.len())
        .map(|i| x[i] + wide[i] / 2.0)
        .fold(f32::MIN, f32::max);
    let shift = MARGIN - min_x;
    let loops = edges.iter().filter(|e| e.back).count();
    let breadth = max_x - min_x
        + MARGIN * 2.0
        + if loops > 0 {
            24.0 + 12.0 * loops as f32
        } else {
            0.0
        };
    (drawing.w, drawing.h) = if across {
        (length, breadth)
    } else {
        (breadth, length)
    };

    // From "down" coordinates to the real ones.
    let point = |px: f32, py: f32| if across { (py, px) } else { (px, py) };
    let line = Style {
        stroke: Some((theme.muted.alpha(0.8), 1.5)),
        ..Default::default()
    };
    let mut lane = 0.0;
    let mut words = Vec::new();
    for (e, chain) in edges.iter().zip(&chains) {
        let mut path: Vec<(f32, f32)> = Vec::new();
        if e.back {
            lane += 12.0;
            let side = max_x + shift + 12.0 + lane;
            let (a, b) = (e.from, e.to);
            path.push((x[a] + shift + wide[a] / 2.0, y[a]));
            path.push((side, y[a]));
            path.push((side, y[b]));
            path.push((x[b] + shift + wide[b] / 2.0, y[b]));
        } else {
            for (i, pair) in chain.windows(2).enumerate() {
                let (a, b) = (pair[0], pair[1]);
                let start = (x[a] + shift, y[a] + long[a] / 2.0);
                let end = (x[b] + shift, y[b] - long[b] / 2.0);
                let mid = end.1 - gap / 2.0;
                if i == 0 {
                    path.push(start);
                }
                if (start.0 - end.0).abs() > 0.5 {
                    path.push((start.0, mid));
                    path.push((end.0, mid));
                }
                path.push(end);
            }
        }
        // Drop the middle of straight runs.
        path.dedup_by(|a, b| (a.0 - b.0).abs() < 0.5 && (a.1 - b.1).abs() < 0.5);
        if path.len() < 2 {
            continue;
        }
        let real: Vec<(f32, f32)> = path.iter().map(|p| point(p.0, p.1)).collect();
        let mut style = line.clone();
        style.dashed = e.dashed || e.back;
        drawing
            .scene
            .shapes
            .push(Shape::Path(rounded(&real, 8.0), style));
        drawing.scene.shapes.push(Shape::Path(
            arrow(real[real.len() - 2], real[real.len() - 1]),
            Style {
                fill: Some(theme.muted),
                ..Default::default()
            },
        ));
        if !e.text.is_empty() {
            // On the last straight stretch before the step it leads to, where links leaving one
            // step have already parted.
            let (a, b) = (real[real.len() - 2], real[real.len() - 1]);
            let at = if e.back {
                (
                    real[1].0 / 2.0 + real[2].0 / 2.0,
                    real[1].1 / 2.0 + real[2].1 / 2.0,
                )
            } else {
                (a.0 + (b.0 - a.0) * 0.42, a.1 + (b.1 - a.1) * 0.42)
            };
            words.push((at, e.text.clone()));
        }
    }

    for (i, s) in steps.iter().enumerate() {
        let (cx, cy) = point(x[i] + shift, y[i]);
        let r = Rect {
            x: cx - s.w / 2.0,
            y: cy - s.h / 2.0,
            w: s.w,
            h: s.h,
        };
        // Where it starts and ends, and where it asks, stand out without being told to.
        let tone =
            s.el.attr("tone")
                .and_then(|t| theme.color(t))
                .or(match s.look {
                    Look::Pill => Some(theme.accent),
                    Look::Decision => Some(theme.warning),
                    _ => None,
                });
        let style = Style {
            fill: Some(match tone {
                Some(t) => t.alpha(0.14).over(theme.bg),
                None => theme.surface,
            }),
            stroke: Some((tone.unwrap_or(theme.muted.alpha(0.45)), 1.5)),
            radius: match s.look {
                Look::Pill => s.h / 2.0,
                Look::Round => 16.0,
                _ => 8.0,
            },
            shadow: 1,
            dashed: false,
        };
        if s.look == Look::Decision {
            drawing.scene.shapes.push(Shape::Path(
                format!(
                    "M {cx:.2} {:.2} L {:.2} {cy:.2} L {cx:.2} {:.2} L {:.2} {cy:.2} Z",
                    r.y,
                    r.right(),
                    r.bottom(),
                    r.x
                ),
                style,
            ));
        } else {
            drawing.scene.shapes.push(Shape::Rect(r, style));
        }
        s.label.draw(&mut drawing.scene, r, theme.text);
        placed(&mut drawing.scene, s.el, 1, r, &s.el.words("label"));
    }
    for ((cx, cy), text) in words {
        let w = crate::fonts::width(&text, 13.0, 500) + 12.0;
        let r = Rect {
            x: cx - w / 2.0,
            y: cy - 10.0,
            w,
            h: 20.0,
        };
        drawing.scene.shapes.push(Shape::Rect(
            r,
            Style {
                fill: Some(theme.bg),
                radius: 6.0,
                ..Default::default()
            },
        ));
        drawing.scene.text(Shape::Text {
            x: cx,
            y: cy + 4.7,
            text,
            size: 13.0,
            weight: 500,
            color: theme.muted,
            anchor: Align::Center,
            strike: false,
        });
    }
    drawing
}

/// Orders each rank by the average place of its neighbours in the rank before (then after), a few
/// times over, which removes most crossings.
fn order(ranked: &mut [Vec<usize>], links: &[(usize, usize)], slots: usize) {
    let mut pos = vec![0.0f32; slots];
    for row in ranked.iter() {
        for (i, &s) in row.iter().enumerate() {
            pos[s] = i as f32;
        }
    }
    for sweep in 0..6 {
        let down = sweep % 2 == 0;
        let rows: Vec<usize> = if down {
            (1..ranked.len()).collect()
        } else {
            (0..ranked.len().saturating_sub(1)).rev().collect()
        };
        for r in rows {
            let score = |s: usize, pos: &[f32]| {
                let near: Vec<f32> = links
                    .iter()
                    .filter_map(|&(a, b)| match down {
                        true if b == s => Some(pos[a]),
                        false if a == s => Some(pos[b]),
                        _ => None,
                    })
                    .collect();
                if near.is_empty() {
                    pos[s]
                } else {
                    near.iter().sum::<f32>() / near.len() as f32
                }
            };
            let mut scored: Vec<(f32, usize)> =
                ranked[r].iter().map(|&s| (score(s, &pos), s)).collect();
            scored.sort_by(|a, b| a.0.total_cmp(&b.0));
            ranked[r] = scored.into_iter().map(|(_, s)| s).collect();
            for (i, &s) in ranked[r].iter().enumerate() {
                pos[s] = i as f32;
            }
        }
    }
}

/// The centre of each slot along its rank: packed, centred, then pulled towards neighbours while
/// keeping the order and the gaps.
fn spread(ranked: &[Vec<usize>], links: &[(usize, usize)], wide: &[f32]) -> Vec<f32> {
    let mut x = vec![0.0f32; wide.len()];
    for row in ranked {
        let total: f32 = row.iter().map(|&i| wide[i]).sum::<f32>()
            + SIBLING_GAP * row.len().saturating_sub(1) as f32;
        let mut left = -total / 2.0;
        for &i in row {
            x[i] = left + wide[i] / 2.0;
            left += wide[i] + SIBLING_GAP;
        }
    }
    for sweep in 0..8 {
        let down = sweep % 2 == 0;
        let rows: Vec<&Vec<usize>> = if down {
            ranked.iter().collect()
        } else {
            ranked.iter().rev().collect()
        };
        for row in rows {
            let want: Vec<f32> = row
                .iter()
                .map(|&i| {
                    let near: Vec<f32> = links
                        .iter()
                        .filter_map(|&(a, b)| match down {
                            true if b == i => Some(x[a]),
                            false if a == i => Some(x[b]),
                            _ => None,
                        })
                        .collect();
                    if near.is_empty() {
                        x[i]
                    } else {
                        near.iter().sum::<f32>() / near.len() as f32
                    }
                })
                .collect();
            let apart = |k: usize| (wide[row[k - 1]] + wide[row[k]]) / 2.0 + SIBLING_GAP;
            // Once from the left and once from the right, then halfway between, keeps the rank
            // centred on where it wants to be instead of drifting one way.
            let mut low = want.clone();
            for k in 1..row.len() {
                low[k] = low[k].max(low[k - 1] + apart(k));
            }
            let mut high = want.clone();
            for k in (1..row.len()).rev() {
                high[k - 1] = high[k - 1].min(high[k] - apart(k));
            }
            for (k, &i) in row.iter().enumerate() {
                x[i] = (low[k] + high[k]) / 2.0;
            }
        }
    }
    x
}

/// A path through `points` with its corners rounded.
fn rounded(points: &[(f32, f32)], radius: f32) -> String {
    let mut d = format!("M {:.2} {:.2}", points[0].0, points[0].1);
    let toward = |from: (f32, f32), to: (f32, f32), by: f32| {
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let len = (dx * dx + dy * dy).sqrt().max(0.001);
        let t = (by.min(len / 2.0)) / len;
        (from.0 + dx * t, from.1 + dy * t)
    };
    for i in 1..points.len() - 1 {
        let a = toward(points[i], points[i - 1], radius);
        let b = toward(points[i], points[i + 1], radius);
        d.push_str(&format!(
            " L {:.2} {:.2} Q {:.2} {:.2} {:.2} {:.2}",
            a.0, a.1, points[i].0, points[i].1, b.0, b.1
        ));
    }
    let last = points[points.len() - 1];
    d.push_str(&format!(" L {:.2} {:.2}", last.0, last.1));
    d
}

/// A filled arrow head at `tip`, pointing the way the last stretch runs.
fn arrow(from: (f32, f32), tip: (f32, f32)) -> String {
    let (dx, dy) = (tip.0 - from.0, tip.1 - from.1);
    let len = (dx * dx + dy * dy).sqrt().max(0.001);
    let (ux, uy) = (dx / len, dy / len);
    let back = (tip.0 - ux * 9.0, tip.1 - uy * 9.0);
    format!(
        "M {:.2} {:.2} L {:.2} {:.2} L {:.2} {:.2} Z",
        tip.0,
        tip.1,
        back.0 - uy * 4.5,
        back.1 + ux * 4.5,
        back.0 + uy * 4.5,
        back.1 - ux * 4.5
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edge(from: usize, to: usize) -> Edge {
        Edge {
            from,
            to,
            text: String::new(),
            dashed: false,
            back: false,
        }
    }

    #[test]
    fn a_loop_is_set_aside_and_ranks_follow_the_longest_way() {
        let mut edges = vec![edge(0, 1), edge(1, 2), edge(2, 0), edge(0, 2)];
        mark_loops(3, &mut edges);
        assert_eq!(
            edges.iter().map(|e| e.back).collect::<Vec<_>>(),
            [false, false, true, false]
        );
        assert_eq!(ranks(3, &edges), [0, 1, 2]);
    }

    #[test]
    fn steps_in_one_rank_never_touch() {
        let ranked = vec![vec![0], vec![1, 2, 3], vec![4]];
        let links = [(0, 1), (0, 2), (0, 3), (1, 4), (2, 4), (3, 4)];
        let wide = [100.0, 120.0, 80.0, 200.0, 90.0];
        let x = spread(&ranked, &links, &wide);
        for pair in [(1, 2), (2, 3)] {
            let gap = (x[pair.1] - wide[pair.1] / 2.0) - (x[pair.0] + wide[pair.0] / 2.0);
            assert!(gap >= SIBLING_GAP - 0.01, "{gap}");
        }
    }
}
