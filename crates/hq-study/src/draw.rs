//! The study as canvas markup: a comparison, then for each alternative a plan with a numbered list
//! beside it, what to buy, and a low-detail model. The drawing is drawn from the study and is
//! written over each time, so nothing is kept only on a board.

use crate::calc::{Computed, Geometry, compute_all};
use crate::formula::written;
use crate::model::{Alternative, Element, Study};
use crate::{StudyError, change};

/// The plan's largest width and height on a phone board.
const PLAN_W: f64 = 330.0;
const PLAN_H: f64 = 330.0;
/// The ground under a model is this much wider than what stands on it, and this thick (mm).
const MARGIN: f64 = 1000.0;
const GROUND: f64 = 100.0;
/// The thickness of a fence's or roof's posts and rails (mm), kept visible at low detail.
const POST: f64 = 150.0;

pub(crate) fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// `1234567` as `1,234,567`.
pub(crate) fn money(v: u64) -> String {
    let digits = v.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn metres(mm: f64) -> String {
    written(mm / 1000.0)
}

/// What a person reads for an alternative's cost: never the known part alone as the whole.
pub(crate) fn cost_words(c: &Computed, currency: &str) -> String {
    let known = format!("{currency} {}", money(c.totals.known()));
    match c.totals.missing.len() {
        0 => known,
        1 => format!("at least {known}, 1 line unknown"),
        n => format!("at least {known}, {n} lines unknown"),
    }
}

fn drawn<'a>(alt: &'a Alternative, c: &Computed) -> Vec<(usize, &'a Element, Geometry)> {
    alt.elements
        .iter()
        .enumerate()
        .filter_map(|(i, el)| {
            let g = c.geometry.get(&el.id).copied().flatten()?;
            Some((i + 1, el, g))
        })
        .collect()
}

/// The box round everything drawn: `(x, y, width, depth)` in mm.
pub(crate) fn extent(all: &[(usize, &Element, Geometry)]) -> Option<(f64, f64, f64, f64)> {
    let first = all.first()?.2;
    let mut r = (first.x, first.y, first.x + first.w, first.y + first.d);
    for (_, _, g) in all {
        r = (
            r.0.min(g.x),
            r.1.min(g.y),
            r.2.max(g.x + g.w),
            r.3.max(g.y + g.d),
        );
    }
    Some((r.0, r.1, r.2 - r.0, r.3 - r.1))
}

fn element_cost(c: &Computed, id: &str, currency: &str) -> String {
    let lines: Vec<_> = c.lines.iter().filter(|l| l.element == id).collect();
    if lines.is_empty() {
        return "no new cost".into();
    }
    if lines.iter().any(|l| l.cost.is_none()) {
        return "cost unknown".into();
    }
    format!(
        "{currency} {}",
        money(lines.iter().filter_map(|l| l.cost).sum())
    )
}

fn plan_board(study: &Study, alt: &Alternative, c: &Computed, out: &mut String) {
    out.push_str(&format!(
        "<board id=\"plan-{}\" name=\"Plan: {}\" size=\"phone\" h=\"hug\" pad=\"16\" gap=\"10\">\n\
         <text style=\"title\">{}</text>\n<text style=\"caption\">Seen from above. Cost: {}. \
         Revision {}.</text>\n",
        alt.id,
        escape(&alt.name),
        escape(&alt.name),
        escape(&cost_words(c, &study.currency)),
        c.revision,
    ));
    let all = drawn(alt, c);
    if let Some((x0, y0, w, d)) = extent(&all) {
        let scale = (PLAN_W / w).min(PLAN_H / d);
        out.push_str(&format!(
            "<stack w=\"{:.0}\" h=\"{:.0}\">\n",
            w * scale + 16.0,
            d * scale + 16.0
        ));
        // Large shapes first, so that a small one inside a fence or under a roof stays on top.
        let mut ordered = all.clone();
        ordered.sort_by(|a, b| (b.2.w * b.2.d).total_cmp(&(a.2.w * a.2.d)));
        for (n, el, g) in ordered {
            let (x, y) = ((g.x - x0) * scale, (g.y - y0) * scale);
            let (w, h) = ((g.w * scale).max(20.0), (g.d * scale).max(20.0));
            let new = el.items.iter().any(|i| !i.labour);
            let fill = match (el.kind.as_str(), new) {
                ("fence", _) => "none",
                (_, true) => "accent",
                (_, false) => "surface",
            };
            let line = if new { "accent" } else { "muted" };
            let ink = if fill == "accent" {
                "on-accent"
            } else {
                "text"
            };
            // A fence goes round the others, so its number sits in the far corner, clear of them.
            let corner = if el.kind == "fence" {
                " justify=\"end\" align=\"end\""
            } else {
                ""
            };
            out.push_str(&format!(
                "<box x=\"{x:.0}\" y=\"{y:.0}\" w=\"{w:.0}\" h=\"{h:.0}\" bg=\"{fill}\" \
                 border=\"{line}\" radius=\"2\" pad=\"0 3\"{corner}>\
                 <text size=\"12\" weight=\"700\" color=\"{ink}\">{n}</text></box>\n",
            ));
        }
        out.push_str("</stack>\n");
    } else {
        out.push_str("<text>Nothing can be drawn until its sizes are measured.</text>\n");
    }
    for (i, el) in alt.elements.iter().enumerate() {
        let size = match c.geometry.get(&el.id) {
            Some(Some(g)) => format!("{} x {} m", metres(g.w), metres(g.d)),
            Some(None) => "not drawn: a size is unknown".into(),
            None => "nothing to draw".into(),
        };
        out.push_str(&format!(
            "<item id=\"row-{}-{}\" title=\"{}. {}\" subtitle=\"{}\" trailing=\"{}\"/>\n",
            alt.id,
            el.id,
            i + 1,
            escape(&el.name),
            escape(&size),
            escape(&element_cost(c, &el.id, &study.currency)),
        ));
    }
    out.push_str("</board>\n");
}

fn name_of<'a>(alt: &'a Alternative, id: &'a str) -> &'a str {
    alt.elements
        .iter()
        .find(|e| e.id == id)
        .map_or(id, |e| e.name.as_str())
}

fn cost_board(study: &Study, alt: &Alternative, c: &Computed, out: &mut String) {
    if c.lines.is_empty() {
        return;
    }
    out.push_str(&format!(
        "<board id=\"buy-{}\" name=\"Buy: {}\" size=\"phone\" h=\"hug\" pad=\"16\" gap=\"10\">\n\
         <table title=\"{}: to buy and to pay\" columns=\"What | Buy | {}\">\n",
        alt.id,
        escape(&alt.name),
        escape(&alt.name),
        escape(&study.currency),
    ));
    let cell = |s: &str| escape(&s.replace('|', "/"));
    for line in &c.lines {
        let buy = line.buy.map_or_else(
            || "unknown".into(),
            |b| format!("{} {}", written(b), line.unit),
        );
        let (cost, tone) = match line.cost {
            Some(v) => (money(v), ""),
            None => ("unknown".into(), " tone=\"warning\""),
        };
        out.push_str(&format!(
            "<tr{tone}>{} | {} | {cost}</tr>\n",
            cell(&format!("{}: {}", name_of(alt, &line.element), line.label)),
            cell(&buy)
        ));
    }
    out.push_str("</table>\n");
    out.push_str(&format!(
        "<text id=\"total-{}\" weight=\"700\">{}</text>\n",
        alt.id,
        escape(&cost_words(c, &study.currency))
    ));
    for missing in &c.totals.missing {
        out.push_str(&format!(
            "<text style=\"caption\">Not in the total: {}. {}.</text>\n",
            escape(name_of(alt, &missing.element)),
            escape(&missing.why)
        ));
    }
    out.push_str("</board>\n");
}

/// One part of a model, attached to the ground at `(x, z)` from its middle, `up` above it.
fn part(
    out: &mut String,
    id: &str,
    (w, h, d): (f64, f64, f64),
    (x, z): (f64, f64),
    up: f64,
    color: &str,
) {
    out.push_str(&format!(
        "<part id=\"{id}\" w=\"{}\" h=\"{}\" d=\"{}\" side=\"top\" gap=\"{}\" offset=\"{} 0 {}\" \
         color=\"{color}\"/>\n",
        written(w),
        written(h),
        written(d),
        written(up),
        written(x),
        written(z),
    ));
}

/// A canvas holding only one alternative's model, whose node names are the element ids: what a
/// model file and its binding are made from. `None` when nothing of it can be drawn.
pub fn model_canvas(alt: &Alternative, c: &Computed) -> Option<String> {
    model_board(alt, c, "").map(|board| format!("<canvas theme=\"light\">\n{board}</canvas>\n"))
}

/// The board holding one alternative's model. `prefix` keeps ids apart between alternatives.
fn model_board(alt: &Alternative, c: &Computed, prefix: &str) -> Option<String> {
    let all = drawn(alt, c);
    let (x0, y0, w, d) = extent(&all)?;
    let mut out = format!(
        "<board id=\"model-{}\" name=\"3D: {}\" size=\"auto\" pad=\"16\">\n\
         <model name=\"{}\" units=\"mm\" views=\"angled top\">\n\
         <part id=\"{prefix}ground\" w=\"{}\" h=\"{}\" d=\"{}\" color=\"#d8d0bd\">\n",
        alt.id,
        escape(&alt.name),
        escape(&alt.name),
        written(w + MARGIN),
        written(GROUND),
        written(d + MARGIN),
    );
    for (_, el, g) in all {
        // Plan x runs right and plan y comes towards the viewer, which is the model's x and z.
        let x = g.x + g.w / 2.0 - (x0 + w / 2.0);
        let z = g.y + g.d / 2.0 - (y0 + d / 2.0);
        let new = el.items.iter().any(|i| !i.labour);
        let t = POST.min(g.w).min(g.d).min(g.h);
        match el.kind.as_str() {
            "fence" | "roof" => {
                let color = if new { "#9a5b2e" } else { "#8a8378" };
                let (dx, dz) = ((g.w - t) / 2.0, (g.d - t) / 2.0);
                for (n, (px, pz)) in [(-dx, -dz), (dx, -dz), (dx, dz), (-dx, dz)]
                    .into_iter()
                    .enumerate()
                {
                    let id = format!("{prefix}{}-post{}", el.id, n + 1);
                    part(&mut out, &id, (t, g.h, t), (x + px, z + pz), 0.0, color);
                }
                if el.kind == "roof" {
                    let color = if new { "#0f766e" } else { "#a8a29e" };
                    let id = format!("{prefix}{}", el.id);
                    part(&mut out, &id, (g.w, t, g.d), (x, z), g.h, color);
                } else {
                    let up = g.h - t;
                    let rails = [
                        ("n", (g.w, t), (0.0, -dz)),
                        ("s", (g.w, t), (0.0, dz)),
                        ("w", (t, g.d), (-dx, 0.0)),
                        ("e", (t, g.d), (dx, 0.0)),
                    ];
                    for (side, (rw, rd), (px, pz)) in rails {
                        let id = format!("{prefix}{}-rail-{side}", el.id);
                        part(&mut out, &id, (rw, t, rd), (x + px, z + pz), up, color);
                    }
                }
            }
            _ => {
                let color = if new { "#0f766e" } else { "#a8a29e" };
                let id = format!("{prefix}{}", el.id);
                part(&mut out, &id, (g.w, g.h, g.d), (x, z), 0.0, color);
            }
        }
    }
    out.push_str("</part>\n</model>\n</board>\n");
    Some(out)
}

/// The whole canvas. `today` is the date shown on it.
pub fn canvas_markup(study: &Study, today: &str) -> Result<String, StudyError> {
    let all = compute_all(study)?;
    let old = change::stale(study)?;
    let mut out = String::from("<canvas theme=\"light\" accent=\"#0f766e\">\n");
    out.push_str(&format!(
        "<board id=\"compare\" name=\"Compare\" size=\"phone\" h=\"hug\" pad=\"16\" gap=\"10\">\n\
         <text style=\"title\">{}</text>\n<text style=\"caption\">{} · {}</text>\n\
         <table columns=\"Option | Known {} | Unknown\">\n",
        escape(&study.title),
        escape(&study.site),
        escape(today),
        escape(&study.currency),
    ));
    for c in &all {
        let tone = if c.totals.complete() {
            ""
        } else {
            " tone=\"warning\""
        };
        out.push_str(&format!(
            "<tr{tone}>{} | {} | {}</tr>\n",
            escape(&c.name.replace('|', "/")),
            money(c.totals.known()),
            c.totals.missing.len()
        ));
    }
    out.push_str("</table>\n");
    let unknown: Vec<&str> = study
        .measurements
        .iter()
        .filter(|m| m.current().is_none() && all.iter().any(|c| c.unmeasured.contains(&m.id)))
        .map(|m| m.label.as_str())
        .collect();
    if !unknown.is_empty() {
        out.push_str(&format!(
            "<text id=\"to-measure\">To measure: {}.</text>\n",
            escape(&unknown.join(", "))
        ));
    }
    if all.iter().any(|c| !c.totals.complete()) {
        out.push_str(
            "<text style=\"caption\">Unknown lines are not counted, so those costs are a floor, \
             not a total.</text>\n",
        );
    }
    if !old.is_empty() {
        out.push_str(&format!(
            "<note id=\"stale\" tone=\"orange\">Exported files are out of date for: {}.</note>\n",
            escape(&old.join(", "))
        ));
    }
    out.push_str("</board>\n");
    for (alt, c) in study.alternatives.iter().zip(&all) {
        plan_board(study, alt, c, &mut out);
        cost_board(study, alt, c, &mut out);
        if let Some(model) = model_board(alt, c, &format!("m.{}.", alt.id)) {
            out.push_str(&model);
        }
    }
    out.push_str("</canvas>\n");
    Ok(out)
}
