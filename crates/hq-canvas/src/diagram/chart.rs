//! Bar, line and donut charts from labels and numbers. The agent gives the data and never a
//! height in pixels, so a bar can only be as tall as its number.

use super::{Drawing, Fluid, block};
use crate::Finding;
use crate::layout::text::{Wrapped, widest_word, wrap};
use crate::model::{Element, Kind};
use crate::paint::{Align, Rect, Shape, Style};
use crate::theme::{Rgba, Theme};

/// The most points and series one chart shows and can still be read.
const MAX_POINTS: usize = 60;
const MAX_SERIES: usize = 8;
/// Narrow on purpose: a chart on its own is read on a phone, and a wide one shrinks its words.
const NATURAL: f32 = 400.0;
/// Wider than this and its words come out small on a phone.
const WIDEST: f32 = 520.0;
const PLOT: f32 = 220.0;
const SMALL: f32 = 13.0;
const TITLE: (f32, u16) = (16.0, 600);
/// The widest unit that fits inside a donut's ring.
const DONUT_UNIT: f32 = 90.0;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Shown {
    Bars,
    Line,
    Donut,
}

struct Series {
    name: String,
    values: Vec<f64>,
    color: Rgba,
}

struct Chart {
    id: String,
    shown: Shown,
    /// Which way the bars were asked to go; unset, they lie down when labels would not fit.
    across: Option<bool>,
    title: String,
    unit: String,
    labels: Vec<String>,
    series: Vec<Series>,
    theme: Theme,
}

/// The numbers in `values`, and the words that are not numbers. They are split at spaces,
/// semicolons and bars. A comma inside a number is a thousands mark when it groups by three
/// (`1,200,000`) and a separator otherwise (`4,5`).
fn numbers(values: &str) -> (Vec<f64>, Vec<String>) {
    let (mut out, mut bad) = (Vec::new(), Vec::new());
    let mut take = |word: &str| match word.trim_end_matches('%').parse::<f64>() {
        Ok(v) if v.is_finite() && v.abs() < 1e15 => out.push(v),
        _ => bad.push(word.to_string()),
    };
    for word in values.split(|c: char| c.is_whitespace() || c == ';' || c == '|') {
        let word = word.trim_matches(',');
        if word.is_empty() {
            continue;
        }
        let parts: Vec<&str> = word.split(',').collect();
        let head = parts[0].trim_start_matches(['-', '+']);
        let grouped = parts.len() > 1
            && (1..=3).contains(&head.len())
            && head != "0"
            && parts[1..].iter().all(|p| {
                let whole = p.split('.').next().unwrap_or_default();
                whole.trim_end_matches('%').len() == 3
            });
        if grouped {
            take(&parts.concat());
        } else {
            parts.iter().filter(|p| !p.is_empty()).for_each(|p| take(p));
        }
    }
    (out, bad)
}

fn split_labels(labels: &str) -> Vec<String> {
    let by = if labels.contains('|') { '|' } else { ',' };
    labels
        .split(by)
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

/// `1234567.5` as `1,234,567.5`.
fn full(v: f64) -> String {
    let text = format!("{:.2}", v.abs());
    let (whole, part) = text.split_once('.').unwrap_or((&text, ""));
    let mut out = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    let part = part.trim_end_matches('0');
    if !part.is_empty() {
        out.push('.');
        out.push_str(part);
    }
    if v < 0.0 && out != "0" {
        out.insert(0, '-');
    }
    out
}

/// A number short enough for an axis: `420k`, `1.2M`.
fn short(v: f64) -> String {
    let scaled = |by: f64, unit: &str| {
        let text = format!("{:.1}", v / by);
        format!("{}{unit}", text.strip_suffix(".0").unwrap_or(&text))
    };
    match v.abs() {
        a if a >= 1e9 => scaled(1e9, "B"),
        a if a >= 1e6 => scaled(1e6, "M"),
        a if a >= 1e4 => scaled(1e3, "k"),
        _ => full(v),
    }
}

/// An axis from a round number to a round number that holds zero and every value.
fn axis(min: f64, max: f64) -> (f64, f64, f64) {
    let (lo, mut hi) = (min.min(0.0), max.max(0.0));
    if hi - lo <= 1e-9 {
        hi = lo + 1.0;
    }
    let raw = (hi - lo) / 4.0;
    let mag = 10f64.powf(raw.log10().floor());
    let step = mag
        * [1.0, 2.0, 2.5, 5.0, 10.0]
            .into_iter()
            .find(|m| raw / mag <= *m + 1e-9)
            .unwrap_or(10.0);
    ((lo / step).floor() * step, (hi / step).ceil() * step, step)
}

fn line(path: String, color: Rgba, width: f32) -> Shape {
    Shape::Path(
        path,
        Style {
            stroke: Some((color, width)),
            ..Default::default()
        },
    )
}

fn filled(color: Rgba, radius: f32) -> Style {
    Style {
        fill: Some(color),
        radius,
        ..Default::default()
    }
}

/// The warm colours are dark enough to read as text, and as a block of paint that reads brown.
/// Bars and slices take a clearer amber.
fn fill(color: Rgba, theme: &Theme) -> Rgba {
    let warm = color == theme.warning || color == Rgba::rgb(0xb45309);
    if warm && !theme.dark {
        Rgba::rgb(0xd97706)
    } else {
        color
    }
}

impl Chart {
    fn words(&self, drawing: &mut Drawing, text: &str, x: f32, y: f32, anchor: Align, color: Rgba) {
        drawing.scene.text(Shape::Text {
            x,
            y,
            text: text.to_string(),
            size: SMALL,
            weight: 400,
            color,
            anchor,
            strike: false,
        });
    }

    fn title(&self, width: f32) -> Wrapped {
        wrap(&self.title, TITLE.0, TITLE.1, width, Some(3))
    }

    /// Where each legend entry sits, and how tall the legend is.
    fn legend(&self, width: f32) -> (Vec<(f32, f32)>, f32) {
        if self.series.len() < 2 || self.shown == Shown::Donut {
            return (Vec::new(), 0.0);
        }
        let (mut x, mut y) = (0.0, 0.0);
        let at = self
            .series
            .iter()
            .map(|s| {
                let w = 16.0 + crate::fonts::width(&s.name, SMALL, 400) + 16.0;
                if x > 0.0 && x + w - 16.0 > width {
                    x = 0.0;
                    y += 18.0;
                }
                let here = (x, y);
                x += w;
                here
            })
            .collect();
        (at, y + 26.0)
    }

    /// The title's width when the unit goes after it on the same line, and `None` when the unit
    /// needs a line of its own.
    fn unit_beside(&self, width: f32) -> Option<f32> {
        if self.title.is_empty() {
            return None;
        }
        let title = self.title(width);
        let unit = crate::fonts::width(&self.unit, SMALL, 400);
        (title.lines.len() == 1 && title.width + 8.0 + unit <= width).then_some(title.width)
    }

    /// Whether the unit is written above the plot. A donut writes it under its total.
    fn unit_in_head(&self) -> bool {
        !self.unit.is_empty()
            && (self.shown != Shown::Donut
                || crate::fonts::width(&self.unit, SMALL, 400) > DONUT_UNIT)
    }

    /// The height of the title, the unit and the legend.
    fn head(&self, width: f32) -> f32 {
        let title = if self.title.is_empty() {
            0.0
        } else {
            self.title(width).height() + 6.0
        };
        let unit = if self.unit_in_head() && self.unit_beside(width).is_none() {
            18.0
        } else {
            0.0
        };
        title + unit + self.legend(width).1
    }

    fn draw_head(&self, drawing: &mut Drawing, width: f32) -> f32 {
        let mut top = 0.0;
        if !self.title.is_empty() {
            let title = self.title(width);
            block(
                &mut drawing.scene,
                &title,
                (0.0, top),
                TITLE,
                self.theme.text,
                Align::Start,
            );
            if let Some(after) = self.unit_beside(width).filter(|_| self.unit_in_head()) {
                self.words(
                    drawing,
                    &self.unit,
                    after + 8.0,
                    top + title.baseline(0),
                    Align::Start,
                    self.theme.muted,
                );
            }
            top += title.height() + 6.0;
        }
        if self.unit_in_head() && self.unit_beside(width).is_none() {
            self.words(
                drawing,
                &self.unit,
                0.0,
                top + 12.0,
                Align::Start,
                self.theme.muted,
            );
            top += 18.0;
        }
        let (at, tall) = self.legend(width);
        for ((x, y), s) in at.iter().zip(&self.series) {
            drawing.scene.shapes.push(Shape::Rect(
                Rect {
                    x: *x,
                    y: top + y + 4.0,
                    w: 10.0,
                    h: 10.0,
                },
                filled(s.color, 3.0),
            ));
            self.words(
                drawing,
                &s.name,
                x + 16.0,
                top + y + 13.0,
                Align::Start,
                self.theme.text,
            );
        }
        top + tall
    }

    fn range(&self) -> (f64, f64) {
        let all = self.series.iter().flat_map(|s| s.values.iter().copied());
        all.fold((0.0, 0.0), |(lo, hi), v| (f64::min(lo, v), f64::max(hi, v)))
    }

    fn label_of(&self, i: usize) -> &str {
        self.labels.get(i).map_or("", String::as_str)
    }

    /// The labels under an upright chart, each in its own slot.
    fn under(&self, slot: f32) -> Vec<Wrapped> {
        (0..self.labels.len())
            .map(|i| {
                wrap(
                    self.label_of(i),
                    SMALL,
                    400,
                    (slot - 4.0).max(16.0),
                    Some(2),
                )
            })
            .collect()
    }

    /// The room the numbers up the side take.
    fn side(&self) -> f32 {
        let (min, max) = self.range();
        let (lo, hi, step) = axis(min, max);
        (0..=((hi - lo) / step).round() as usize)
            .map(|i| crate::fonts::width(&short(lo + step * i as f64), SMALL, 400))
            .fold(0.0, f32::max)
            + 8.0
    }

    /// Whether some label is wider than its place under an upright chart `width` wide.
    fn crowded(&self, width: f32) -> bool {
        let slot = (width - self.side()) / self.labels.len().max(1) as f32;
        self.under(slot).iter().any(|w| w.cut)
            || self
                .labels
                .iter()
                .any(|l| widest_word(l, SMALL, 400) > slot - 3.0)
    }

    fn lies(&self, width: f32) -> bool {
        self.shown == Shown::Bars && self.across.unwrap_or_else(|| self.crowded(width))
    }

    /// Bars standing up, or lines.
    fn upright(
        &self,
        drawing: &mut Drawing,
        top: f32,
        (width, height): (f32, f32),
        findings: &mut Vec<Finding>,
    ) {
        let (min, max) = self.range();
        let (lo, hi, step) = axis(min, max);
        let ticks = ((hi - lo) / step).round() as usize;
        let tick = |i: usize| lo + step * i as f64;
        let left = self.side();
        let n = self.labels.len();
        let slot = (width - left) / n as f32;
        // A line can name every second or third point and still be read; bars cannot.
        let every = if self.shown == Shown::Line && self.crowded(width) {
            let widest = self
                .labels
                .iter()
                .map(|l| crate::fonts::width(l, SMALL, 400))
                .fold(0.0, f32::max);
            (((widest + 8.0) / slot).ceil() as usize).max(1)
        } else {
            1
        };
        let under = if every > 1 {
            self.under(slot * every as f32)
        } else {
            self.under(slot)
        };
        if self.crowded(width * every as f32) {
            findings.push(Finding::new(
                &self.id,
                "its labels do not fit under the chart; use direction=\"right\", shorter labels or \
                 fewer points",
            ));
        }
        let foot = under.iter().map(Wrapped::height).fold(0.0, f32::max) + 6.0;
        let (ptop, pbottom) = (top + 16.0, (height - foot).max(top + 40.0));
        let y = |v: f64| pbottom - ((v - lo) / (hi - lo)) as f32 * (pbottom - ptop);
        for i in 0..=ticks {
            let at = y(tick(i));
            let color = if tick(i).abs() < step / 2.0 {
                self.theme.muted
            } else {
                self.theme.border
            };
            drawing.scene.shapes.push(line(
                format!("M {left:.1} {at:.1} H {width:.1}"),
                color,
                1.0,
            ));
            self.words(
                drawing,
                &short(tick(i)),
                left - 8.0,
                at + 4.0,
                Align::End,
                self.theme.muted,
            );
        }
        for (i, words) in under.iter().enumerate().step_by(every) {
            block(
                &mut drawing.scene,
                words,
                (left + slot * (i as f32 + 0.5), pbottom + 6.0),
                (SMALL, 400),
                self.theme.muted,
                Align::Center,
            );
        }
        let zero = y(0.0);
        if self.shown == Shown::Line {
            let x = |i: usize| left + slot * (i as f32 + 0.5);
            for s in &self.series {
                let path: String = s
                    .values
                    .iter()
                    .take(n)
                    .enumerate()
                    .map(|(i, v)| {
                        let to = if i == 0 { "M" } else { "L" };
                        format!("{to} {:.1} {:.1} ", x(i), y(*v))
                    })
                    .collect();
                drawing.scene.shapes.push(line(path, s.color, 2.5));
                for (i, v) in s.values.iter().take(n).enumerate() {
                    let dot = Rect {
                        x: x(i) - 3.5,
                        y: y(*v) - 3.5,
                        w: 7.0,
                        h: 7.0,
                    };
                    drawing
                        .scene
                        .shapes
                        .push(Shape::Ellipse(dot, filled(s.color, 0.0)));
                    let text = short(*v);
                    if self.series.len() == 1
                        && crate::fonts::width(&text, SMALL, 400) <= slot - 2.0
                    {
                        self.words(
                            drawing,
                            &text,
                            x(i),
                            y(*v) - 9.0,
                            Align::Center,
                            self.theme.text,
                        );
                    }
                }
            }
            return;
        }
        let count = self.series.len() as f32;
        let bar = (slot * 0.76 / count).clamp(1.5, 56.0);
        // Numbers are written over the bars only where none would run into its neighbour: side by
        // side they need to be clear of each other, or at clearly different heights.
        let mut written: Vec<(f32, f32, f32)> = Vec::new();
        for i in 0..n {
            let start = left + slot * (i as f32 + 0.5) - bar * count / 2.0;
            for (k, s) in self.series.iter().enumerate() {
                if let Some(v) = s.values.get(i) {
                    let w = crate::fonts::width(&short(*v), SMALL, 400);
                    written.push((start + bar * (k as f32 + 0.5), y(*v), w));
                }
            }
        }
        let fits = written.iter().all(|(_, _, w)| *w <= slot - 2.0)
            && written.windows(2).all(|p| {
                let (a, b) = (p[0], p[1]);
                (b.0 - a.0) >= (a.2 + b.2) / 2.0 + 2.0 || (a.1 - b.1).abs() >= SMALL + 2.0
            });
        for i in 0..n {
            let start = left + slot * (i as f32 + 0.5) - bar * count / 2.0;
            for (k, s) in self.series.iter().enumerate() {
                let Some(v) = s.values.get(i).copied() else {
                    continue;
                };
                let x = start + bar * k as f32;
                let end = y(v);
                let r = Rect {
                    x: x + 0.5,
                    y: end.min(zero),
                    w: (bar - 1.0).max(1.0),
                    h: (end - zero).abs(),
                };
                drawing
                    .scene
                    .shapes
                    .push(Shape::Rect(r, filled(s.color, 3.0)));
                if fits {
                    let at = if v < 0.0 {
                        r.bottom() + 13.0
                    } else {
                        r.y - 5.0
                    };
                    self.words(
                        drawing,
                        &short(v),
                        x + bar / 2.0,
                        at,
                        Align::Center,
                        self.theme.text,
                    );
                }
            }
        }
    }

    fn across_row(&self) -> f32 {
        if self.series.len() == 1 { 22.0 } else { 16.0 }
    }

    fn across_height(&self) -> f32 {
        self.labels.len() as f32 * (self.across_row() * self.series.len() as f32 + 10.0)
    }

    /// Bars lying across, one group of them per label.
    fn lying(&self, drawing: &mut Drawing, top: f32, width: f32, findings: &mut Vec<Finding>) {
        let widest = |texts: &mut dyn Iterator<Item = String>| {
            texts
                .map(|t| crate::fonts::width(&t, SMALL, 400))
                .fold(0.0, f32::max)
        };
        let names = widest(&mut self.labels.iter().cloned()).min(width * 0.4);
        let (min, max) = self.range();
        let numbers = widest(
            &mut self
                .series
                .iter()
                .flat_map(|s| s.values.iter().map(|v| full(*v))),
        ) + 8.0;
        let left = names + 10.0 + if min < 0.0 { numbers } else { 0.0 };
        let right = (width - numbers).max(left + 20.0);
        let span = if max - min > 0.0 { max - min } else { 1.0 };
        let x = |v: f64| left + ((v - min) / span) as f32 * (right - left);
        let zero = x(0.0);
        let row = self.across_row();
        let group = row * self.series.len() as f32;
        let mut y = top;
        let mut cut = false;
        for i in 0..self.labels.len() {
            let name = wrap(self.label_of(i), SMALL, 400, names + 1.0, Some(1));
            cut |= name.cut;
            block(
                &mut drawing.scene,
                &name,
                (names, y + (group - name.height()) / 2.0),
                (SMALL, 400),
                self.theme.text,
                Align::End,
            );
            for (k, s) in self.series.iter().enumerate() {
                let Some(v) = s.values.get(i).copied() else {
                    continue;
                };
                let end = x(v);
                let r = Rect {
                    x: end.min(zero),
                    y: y + row * k as f32 + 1.0,
                    w: (end - zero).abs(),
                    h: row - 2.0,
                };
                drawing
                    .scene
                    .shapes
                    .push(Shape::Rect(r, filled(s.color, 3.0)));
                let (at, anchor) = if v < 0.0 {
                    (r.x - 6.0, Align::End)
                } else {
                    (r.right() + 6.0, Align::Start)
                };
                self.words(
                    drawing,
                    &full(v),
                    at,
                    r.y + r.h / 2.0 + 4.0,
                    anchor,
                    self.theme.text,
                );
            }
            y += group + 10.0;
        }
        drawing.scene.shapes.push(line(
            format!("M {zero:.1} {top:.1} V {:.1}", y - 10.0),
            self.theme.muted,
            1.0,
        ));
        if cut {
            findings.push(Finding::new(
                &self.id,
                "a label is too long and is cut with an ellipsis",
            ));
        }
    }

    /// Whether the donut's key stands beside it, and the donut's height.
    fn donut_shape(&self, width: f32) -> (bool, f32) {
        let ring = width.min(180.0);
        let key = self.labels.len() as f32 * 22.0;
        if width >= ring + 24.0 + 220.0 {
            (true, ring.max(key))
        } else {
            (false, ring + 14.0 + key)
        }
    }

    fn donut(&self, drawing: &mut Drawing, top: f32, width: f32, findings: &mut Vec<Finding>) {
        let values: Vec<f64> = (0..self.labels.len())
            .map(|i| {
                let v = self.series[0].values.get(i).copied();
                v.unwrap_or(0.0).max(0.0)
            })
            .collect();
        let total: f64 = values.iter().sum();
        let (beside, _) = self.donut_shape(width);
        let ring = width.min(180.0);
        let color = |i: usize| {
            let c = fill(self.theme.series(i), &self.theme);
            if i >= 6 {
                c.alpha(0.55).over(self.theme.bg)
            } else {
                c
            }
        };
        let figures: Vec<String> = values
            .iter()
            .map(|v| {
                let share = if total > 0.0 { v / total * 100.0 } else { 0.0 };
                format!("{} · {share:.0}%", full(*v))
            })
            .collect();
        // The key is only as wide as its words, so a name and its number stay together.
        let widest = |texts: &[String]| {
            texts
                .iter()
                .map(|t| crate::fonts::width(t, SMALL, 400))
                .fold(0.0, f32::max)
        };
        let key = (16.0 + widest(&self.labels) + 28.0 + widest(&figures)).min(width.min(320.0));
        let (cx, cy) = (
            if beside { ring / 2.0 } else { width / 2.0 },
            top + ring / 2.0,
        );
        let (outer, inner) = (ring / 2.0, ring / 2.0 * 0.62);
        let at = |turn: f64, r: f32| {
            let angle = (turn * std::f64::consts::TAU) as f32 - std::f32::consts::FRAC_PI_2;
            (cx + r * angle.cos(), cy + r * angle.sin())
        };
        let mut done = 0.0;
        for (i, v) in values.iter().enumerate() {
            let share = if total > 0.0 { v / total } else { 0.0 };
            if share <= 0.0 {
                continue;
            }
            // A whole circle cannot be one arc, so it is drawn as two halves.
            let pieces = if share > 0.5 { 2 } else { 1 };
            for p in 0..pieces {
                let from = done + share * p as f64 / pieces as f64;
                let to = done + share * (p + 1) as f64 / pieces as f64;
                let (a, b) = (at(from, outer), at(to, outer));
                let (c, d) = (at(to, inner), at(from, inner));
                drawing.scene.shapes.push(Shape::Path(
                    format!(
                        "M {:.2} {:.2} A {outer} {outer} 0 0 1 {:.2} {:.2} L {:.2} {:.2} A {inner} \
                         {inner} 0 0 0 {:.2} {:.2} Z",
                        a.0, a.1, b.0, b.1, c.0, c.1, d.0, d.1
                    ),
                    filled(color(i), 0.0),
                ));
            }
            done += share;
        }
        let sum = short(total);
        let unit = !self.unit.is_empty() && !self.unit_in_head();
        if unit {
            self.words(
                drawing,
                &self.unit,
                cx,
                cy + 19.0,
                Align::Center,
                self.theme.muted,
            );
        }
        drawing.scene.text(Shape::Text {
            x: cx,
            y: cy + if unit { 1.0 } else { 7.0 },
            text: sum,
            size: 20.0,
            weight: 700,
            color: self.theme.text,
            anchor: Align::Center,
            strike: false,
        });
        let (kx, mut ky) = if beside {
            (ring + 24.0, top)
        } else {
            ((width - key) / 2.0, top + ring + 14.0)
        };
        let end = width.min(kx + key);
        let mut cut = false;
        for (i, figure) in figures.iter().enumerate() {
            let room = end - kx - 16.0 - crate::fonts::width(figure, SMALL, 400) - 10.0;
            let name = wrap(self.label_of(i), SMALL, 400, room.max(24.0), Some(1));
            cut |= name.cut;
            drawing.scene.shapes.push(Shape::Rect(
                Rect {
                    x: kx,
                    y: ky + 5.0,
                    w: 10.0,
                    h: 10.0,
                },
                filled(color(i), 3.0),
            ));
            block(
                &mut drawing.scene,
                &name,
                (kx + 16.0, ky + 1.0),
                (SMALL, 400),
                self.theme.text,
                Align::Start,
            );
            self.words(
                drawing,
                figure,
                end,
                ky + 14.0,
                Align::End,
                self.theme.muted,
            );
            ky += 22.0;
        }
        if cut {
            findings.push(Finding::new(
                &self.id,
                "a label is too long and is cut with an ellipsis",
            ));
        }
        if total <= 0.0 {
            findings.push(Finding::new(&self.id, "a donut needs values above zero"));
        }
    }
}

impl Fluid for Chart {
    fn natural_width(&self) -> f32 {
        // Many points want a wider page than the usual.
        if self.shown == Shown::Donut || self.across == Some(true) {
            NATURAL
        } else {
            let groups = self.labels.len() as f32;
            (groups * (self.series.len() as f32 * 36.0 + 14.0) + 50.0).clamp(NATURAL, WIDEST)
        }
    }

    fn min_width(&self) -> f32 {
        220.0
    }

    fn fills_height(&self, width: f32) -> bool {
        !self.labels.is_empty() && self.shown != Shown::Donut && !self.lies(width)
    }

    fn height(&self, width: f32) -> f32 {
        let body = if self.labels.is_empty() || self.series.is_empty() {
            40.0
        } else if self.shown == Shown::Donut {
            self.donut_shape(width).1
        } else if self.lies(width) {
            self.across_height()
        } else {
            PLOT
        };
        self.head(width) + body
    }

    fn draw(&self, width: f32, height: f32, findings: &mut Vec<Finding>) -> Drawing {
        let mut drawing = Drawing {
            w: width,
            h: height,
            ..Default::default()
        };
        let top = self.draw_head(&mut drawing, width);
        if self.labels.is_empty() || self.series.is_empty() {
            return drawing;
        }
        match self.shown {
            Shown::Donut => self.donut(&mut drawing, top, width, findings),
            Shown::Bars if self.lies(width) => self.lying(&mut drawing, top, width, findings),
            _ => self.upright(&mut drawing, top, (width, height), findings),
        }
        drawing
    }
}

pub(crate) fn chart(el: &Element, theme: &Theme, findings: &mut Vec<Finding>) -> Box<dyn Fluid> {
    let mut say = |id: &str, message: String| findings.push(Finding::new(id, message));
    let shown = match el.attr("type").unwrap_or("bar") {
        "bar" => Shown::Bars,
        "line" => Shown::Line,
        "donut" | "pie" => Shown::Donut,
        other => {
            say(
                &el.id,
                format!("`{other}` is not a chart type; use bar, line or donut"),
            );
            Shown::Bars
        }
    };
    let mut labels = split_labels(el.attr("labels").unwrap_or_default());
    if labels.len() > MAX_POINTS {
        say(
            &el.id,
            format!("only the first {MAX_POINTS} points are drawn"),
        );
        labels.truncate(MAX_POINTS);
    }
    let children: Vec<&Element> = el
        .children
        .iter()
        .filter(|c| c.kind == Kind::Series)
        .collect();
    let most = if shown == Shown::Donut { 1 } else { MAX_SERIES };
    if children.len() > most {
        say(
            &el.id,
            format!("this chart draws {most} series; the others are left out"),
        );
    }
    let series: Vec<Series> = children
        .iter()
        .take(most)
        .enumerate()
        .map(|(i, s)| {
            let (values, bad) = numbers(s.attr("values").unwrap_or_default());
            if let Some(word) = bad.first() {
                say(
                    &s.id,
                    format!("`{word}` is not a number; put the unit in the chart's `unit`"),
                );
            }
            if values.len() != labels.len() {
                say(
                    &s.id,
                    format!("has {} values for {} labels", values.len(), labels.len()),
                );
            }
            Series {
                name: s
                    .attr("name")
                    .map_or_else(|| format!("Series {}", i + 1), str::to_string),
                values,
                color: fill(
                    s.attr("tone")
                        .and_then(|t| theme.color(t))
                        .unwrap_or_else(|| theme.series(i)),
                    theme,
                ),
            }
        })
        .collect();
    if labels.is_empty() || series.is_empty() {
        say(
            &el.id,
            "needs `labels` and at least one <series values=\"…\">".to_string(),
        );
    }
    Box::new(Chart {
        id: el.id.clone(),
        shown,
        across: el.attr("direction").map(|d| d == "right"),
        title: el.attr("title").unwrap_or_default().to_string(),
        unit: el.attr("unit").unwrap_or_default().to_string(),
        labels,
        series,
        theme: theme.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_read_as_a_person_would_write_them() {
        assert_eq!(numbers("120 90 140").0, [120.0, 90.0, 140.0]);
        assert_eq!(numbers("120, 90, 140").0, [120.0, 90.0, 140.0]);
        assert_eq!(
            numbers("1,200,000 420,000 -3,500.5").0,
            [1_200_000.0, 420_000.0, -3500.5]
        );
        assert_eq!(numbers("4,5,6").0, [4.0, 5.0, 6.0]);
        assert_eq!(numbers("40%; 60%").0, [40.0, 60.0]);
        assert_eq!(numbers("UGX 5").1, ["UGX"]);
        assert_eq!(numbers("NaN inf").1, ["NaN", "inf"]);
    }

    #[test]
    fn numbers_are_written_back_short_or_in_full() {
        assert_eq!(full(1_234_567.5), "1,234,567.5");
        assert_eq!(full(-900.0), "-900");
        assert_eq!(short(420_000.0), "420k");
        assert_eq!(short(1_250_000.0), "1.2M");
        assert_eq!(short(9_500.0), "9,500");
    }

    #[test]
    fn an_axis_holds_every_value_and_zero_on_round_steps() {
        assert_eq!(axis(0.0, 87.0), (0.0, 100.0, 25.0));
        assert_eq!(axis(-30.0, 70.0), (-50.0, 75.0, 25.0));
        assert_eq!(axis(0.0, 0.0), (0.0, 1.0, 0.25));
    }
}
