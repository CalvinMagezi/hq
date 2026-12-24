//! A chart in a note: the JSON of `docs/CHART_BLOCKS.md`, kept as data so each writer can choose.
//!
//! PDF, PNG and SVG draw a bar, line, pie or donut chart ([`Chart::svg`] is the drawing, which
//! Typst places as a picture). Every other writer, and any chart this module cannot draw (area,
//! stacked, scatter, or one past the drawing limits), gets the same numbers as a table
//! ([`Chart::table`]), so nothing is ever dropped.

use std::fmt::Write as _;

use serde_json::Value;

use crate::doc::{Align, Block, Inline, Table};

/// Most categories and series a drawn line or bar chart carries. More is shown as a table.
const MAX_LABELS: usize = 50;
const MAX_SERIES: usize = 6;
/// Most slices of a drawn pie or donut.
const MAX_SLICES: usize = 12;
/// Longest text printed in a title, a legend entry or an axis title.
const MAX_TEXT: usize = 120;
/// Longest label under an axis tick.
const MAX_TICK_LABEL: usize = 10;

/// Fixed colours, in series order (and slice order for a pie). A chart cannot choose its own.
const PALETTE: [&str; 12] = [
    "#1f77b4", "#e07b00", "#2a9d5c", "#c0392b", "#8e5bb5", "#7f6a58", "#d6568f", "#5f6b73",
    "#b5a800", "#17a2b8", "#7a3b1d", "#3d5a80",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Line,
    Bar,
    Area,
    Stacked,
    Scatter,
    Pie,
    Donut,
}

impl Kind {
    fn parse(s: &str) -> Option<Kind> {
        Some(match s {
            "line" => Kind::Line,
            "bar" => Kind::Bar,
            "area" => Kind::Area,
            "stacked" => Kind::Stacked,
            "scatter" => Kind::Scatter,
            "pie" => Kind::Pie,
            "donut" => Kind::Donut,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    pub name: String,
    pub values: Vec<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Chart {
    pub kind: Kind,
    pub title: Option<String>,
    pub x_label: Option<String>,
    pub y_label: Option<String>,
    pub labels: Vec<String>,
    pub series: Vec<Series>,
    /// The same numbers as a table, built once so the tabular writers can borrow it.
    table: Table,
}

// Every number is finite (`parse` refuses the rest), so equality is reflexive.
impl Eq for Chart {}

fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn clip(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_owned()
    } else {
        let mut t: String = s.chars().take(max.saturating_sub(1)).collect();
        t.push('…');
        t
    }
}

fn opt_text(v: &Value, key: &str) -> Option<String> {
    v.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| clip(s, MAX_TEXT))
}

/// A whole number without a decimal part, anything else to two places.
fn plain_number(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        format!("{n:.2}")
    }
}

/// `168,000` or `1,234.50`, for a legend.
fn grouped(n: f64) -> String {
    let s = plain_number(n.abs());
    let (int, frac) = match s.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (s.as_str(), None),
    };
    let mut out = String::new();
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if let Some(f) = frac {
        out.push('.');
        out.push_str(f);
    }
    if n < 0.0 { format!("-{out}") } else { out }
}

/// `12k`, `1.5M`, `0.25`: short enough for an axis.
fn compact(n: f64) -> String {
    let a = n.abs();
    let (v, unit) = if a >= 1e9 {
        (n / 1e9, "B")
    } else if a >= 1e6 {
        (n / 1e6, "M")
    } else if a >= 1e4 {
        (n / 1e3, "k")
    } else {
        (n, "")
    };
    let s = if v.fract().abs() < 1e-9 {
        format!("{}", v as i64)
    } else if v.abs() < 10.0 {
        format!("{v:.2}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned()
    } else {
        format!("{v:.1}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned()
    };
    format!("{s}{unit}")
}

impl Chart {
    /// Read the JSON of a `chart` block. `None` when it is not a chart: not JSON, an unknown type,
    /// labels or series missing, a series with the wrong number of values, or a value that is not
    /// a finite number.
    pub fn parse(json: &str) -> Option<Chart> {
        let v: Value = serde_json::from_str(json).ok()?;
        let kind = Kind::parse(v.get("type")?.as_str()?)?;
        let labels: Vec<String> = v.get("labels")?.as_array()?.iter().map(text).collect();
        let mut series = Vec::new();
        for s in v.get("series")?.as_array()? {
            let values: Vec<f64> = s
                .get("values")?
                .as_array()?
                .iter()
                .map(|n| n.as_f64().filter(|n| n.is_finite()))
                .collect::<Option<_>>()?;
            if values.len() != labels.len() {
                return None;
            }
            series.push(Series {
                name: opt_text(s, "name").unwrap_or_else(|| "Value".to_owned()),
                values,
            });
        }
        if labels.is_empty() || series.is_empty() {
            return None;
        }
        let x_label = opt_text(&v, "xLabel");
        let table = build_table(&labels, &series, x_label.as_deref());
        Some(Chart {
            kind,
            title: opt_text(&v, "title"),
            x_label,
            y_label: opt_text(&v, "yLabel"),
            labels,
            series,
            table,
        })
    }

    /// The numbers as a table: one row per label, one column per series.
    pub fn table(&self) -> &Table {
        &self.table
    }

    /// Whether [`Chart::svg`] can draw this chart. Otherwise a writer shows [`Chart::table`].
    pub fn drawable(&self) -> bool {
        match self.kind {
            Kind::Bar | Kind::Line => {
                self.labels.len() <= MAX_LABELS && self.series.len() <= MAX_SERIES
            }
            Kind::Pie | Kind::Donut => {
                let v = &self.series[0].values;
                v.len() <= MAX_SLICES && v.iter().all(|n| *n >= 0.0) && v.iter().sum::<f64>() > 0.0
            }
            Kind::Area | Kind::Stacked | Kind::Scatter => false,
        }
    }

    /// What a writer that cannot draw the chart shows instead: the title in bold, then the table.
    pub fn as_blocks(&self) -> Vec<Block> {
        let mut out = Vec::new();
        if let Some(t) = &self.title {
            out.push(Block::Paragraph(vec![Inline::Strong(vec![Inline::Text(
                t.clone(),
            )])]));
        }
        out.push(Block::Table(self.table.clone()));
        out
    }

    /// The chart drawn as a standalone SVG, or `None` when [`Chart::drawable`] is false.
    pub fn svg(&self) -> Option<String> {
        if !self.drawable() {
            return None;
        }
        Some(match self.kind {
            Kind::Bar | Kind::Line => self.cartesian(),
            _ => self.round(),
        })
    }

    /// [`Chart::svg`] with the first series (the only one, in most charts) in the document's own
    /// accent, six hex digits with or without `#`. The house accent, or anything that is not a
    /// colour, leaves the house palette.
    pub fn svg_in(&self, accent: &str) -> Option<String> {
        let hex = accent.trim_start_matches('#');
        let svg = self.svg()?;
        let house = crate::theme::DEFAULT_ACCENT.trim_start_matches('#');
        if hex.len() == 6
            && hex.bytes().all(|b| b.is_ascii_hexdigit())
            && !hex.eq_ignore_ascii_case(house)
        {
            Some(svg.replace(PALETTE[0], &format!("#{hex}")))
        } else {
            Some(svg)
        }
    }

    /// [`Chart::svg_in`] with its words in the brand's own font, when the kit names one.
    pub fn svg_for(&self, accent: &str, brand: Option<&crate::BrandLook>) -> Option<String> {
        let svg = self.svg_in(accent)?;
        Some(match brand.and_then(|b| b.font.as_deref()) {
            Some(font) => svg.replacen(FONTS, &format!("{}, {FONTS}", xml(font)), 1),
            None => svg,
        })
    }

    fn header(&self, svg: &mut String, width: f64) -> f64 {
        let mut y = 8.0;
        if let Some(t) = &self.title {
            let _ = writeln!(
                svg,
                r##"<text x="{}" y="22" font-size="15" font-weight="bold" fill="#222">{}</text>"##,
                f(width / 2.0),
                xml(t)
            );
            y = 38.0;
        }
        y
    }

    fn cartesian(&self) -> String {
        const W: f64 = 640.0;
        const H: f64 = 320.0;
        let mut svg = open(W, H);
        let top = self.header(&mut svg, W) + 6.0;
        let legend = self.series.len() > 1;
        let (left, right) = (58.0, 16.0);
        let bottom = H
            - 34.0
            - if legend { 18.0 } else { 0.0 }
            - if self.x_label.is_some() { 16.0 } else { 0.0 };
        let left = if self.y_label.is_some() {
            left + 14.0
        } else {
            left
        };
        let (px0, px1, py0, py1) = (left, W - right, top, bottom);

        let all = self.series.iter().flat_map(|s| s.values.iter().copied());
        let (mut lo, mut hi) = all.fold((f64::MAX, f64::MIN), |(l, h), n| (l.min(n), h.max(n)));
        if self.kind == Kind::Bar {
            lo = lo.min(0.0);
            hi = hi.max(0.0);
        } else if lo > 0.0 && lo < hi * 0.5 {
            lo = 0.0;
        }
        let (lo, hi, step) = nice_range(lo, hi);
        let ys = |n: f64| py1 - (n - lo) / (hi - lo) * (py1 - py0);

        // Gridlines and y ticks.
        let mut t = lo;
        while t <= hi + step * 1e-6 {
            let y = ys(t);
            let _ = writeln!(
                svg,
                r##"<line x1="{}" y1="{}" x2="{}" y2="{}" stroke="#d9d9d9" stroke-width="0.8"/>"##,
                f(px0),
                f(y),
                f(px1),
                f(y)
            );
            let _ = writeln!(
                svg,
                r##"<text x="{}" y="{}" font-size="10.5" text-anchor="end" fill="#555">{}</text>"##,
                f(px0 - 6.0),
                f(y + 3.5),
                xml(&compact(t))
            );
            t += step;
        }
        let zero = ys(0.0).clamp(py0, py1);
        let _ = writeln!(
            svg,
            r##"<line x1="{}" y1="{}" x2="{}" y2="{}" stroke="#888" stroke-width="1"/>"##,
            f(px0),
            f(zero),
            f(px1),
            f(zero)
        );

        let n = self.labels.len();
        let band = (px1 - px0) / n as f64;
        let ns = self.series.len();
        match self.kind {
            Kind::Bar => {
                let group = band * 0.72;
                let each = group / ns as f64;
                for (si, s) in self.series.iter().enumerate() {
                    for (i, v) in s.values.iter().enumerate() {
                        let x = px0 + band * i as f64 + (band - group) / 2.0 + each * si as f64;
                        let (a, b) = (ys(*v), zero);
                        let _ = writeln!(
                            svg,
                            r#"<rect x="{}" y="{}" width="{}" height="{}" fill="{}"/>"#,
                            f(x),
                            f(a.min(b)),
                            f((each - 1.0).max(1.0)),
                            f((a - b).abs().max(0.5)),
                            PALETTE[si % PALETTE.len()]
                        );
                    }
                }
            }
            _ => {
                for (si, s) in self.series.iter().enumerate() {
                    let colour = PALETTE[si % PALETTE.len()];
                    let pts: Vec<String> = s
                        .values
                        .iter()
                        .enumerate()
                        .map(|(i, v)| format!("{},{}", f(px0 + band * (i as f64 + 0.5)), f(ys(*v))))
                        .collect();
                    let _ = writeln!(
                        svg,
                        r#"<polyline points="{}" fill="none" stroke="{colour}" stroke-width="2.2" stroke-linejoin="round" stroke-linecap="round"/>"#,
                        pts.join(" ")
                    );
                    if n <= 30 {
                        for p in &pts {
                            let (x, y) = p.split_once(',').unwrap_or(("0", "0"));
                            let _ = writeln!(
                                svg,
                                r##"<circle cx="{x}" cy="{y}" r="3" fill="{colour}" stroke="#fff" stroke-width="1"/>"##
                            );
                        }
                    }
                }
            }
        }

        // x labels, thinned so neighbours do not overlap.
        let widest = self
            .labels
            .iter()
            .map(|l| l.chars().count().min(MAX_TICK_LABEL))
            .max()
            .unwrap_or(1) as f64;
        let stride = ((widest * 6.2 + 6.0) / band).ceil().max(1.0) as usize;
        for (i, l) in self.labels.iter().enumerate().step_by(stride) {
            let _ = writeln!(
                svg,
                r##"<text x="{}" y="{}" font-size="10.5" text-anchor="middle" fill="#555">{}</text>"##,
                f(px0 + band * (i as f64 + 0.5)),
                f(py1 + 15.0),
                xml(&clip(l, MAX_TICK_LABEL))
            );
        }
        if let Some(x) = &self.x_label {
            let _ = writeln!(
                svg,
                r##"<text x="{}" y="{}" font-size="11" text-anchor="middle" fill="#333">{}</text>"##,
                f((px0 + px1) / 2.0),
                f(py1 + 32.0),
                xml(x)
            );
        }
        if let Some(y) = &self.y_label {
            let (cx, cy) = (14.0, (py0 + py1) / 2.0);
            let _ = writeln!(
                svg,
                r##"<text x="{cx}" y="{}" font-size="11" text-anchor="middle" fill="#333" transform="rotate(-90 {cx} {})">{}</text>"##,
                f(cy),
                f(cy),
                xml(y)
            );
        }
        if legend {
            let mut x = px0;
            let y = H - 10.0;
            for (si, s) in self.series.iter().enumerate() {
                let name = clip(&s.name, 24);
                let _ = writeln!(
                    svg,
                    r##"<rect x="{}" y="{}" width="10" height="10" rx="2" fill="{}"/><text x="{}" y="{}" font-size="11" fill="#333">{}</text>"##,
                    f(x),
                    f(y - 9.0),
                    PALETTE[si % PALETTE.len()],
                    f(x + 14.0),
                    f(y),
                    xml(&name)
                );
                x += 14.0 + name.chars().count() as f64 * 6.2 + 16.0;
            }
        }
        svg.push_str("</svg>\n");
        svg
    }

    fn round(&self) -> String {
        const W: f64 = 640.0;
        let values = &self.series[0].values;
        let total: f64 = values.iter().sum();
        let rows = values.len() as f64;
        let top = {
            let mut probe = String::new();
            self.header(&mut probe, W) + 10.0
        };
        let r = 105.0;
        let h = (top + 2.0 * r + 14.0).max(top + rows * 20.0 + 14.0);
        let mut svg = open(W, h);
        self.header(&mut svg, W);
        let (cx, cy) = (r + 24.0, top + r);
        let inner = if self.kind == Kind::Donut {
            r * 0.58
        } else {
            0.0
        };

        let mut start = -std::f64::consts::FRAC_PI_2;
        let nonzero = values.iter().filter(|v| **v > 0.0).count();
        for (i, v) in values.iter().enumerate() {
            if *v <= 0.0 {
                continue;
            }
            let colour = PALETTE[i % PALETTE.len()];
            if nonzero == 1 {
                let _ = writeln!(
                    svg,
                    r#"<circle cx="{}" cy="{}" r="{}" fill="{colour}"/>"#,
                    f(cx),
                    f(cy),
                    f(r)
                );
                continue;
            }
            let sweep = v / total * std::f64::consts::TAU;
            let end = start + sweep;
            let pt = |rad: f64, a: f64| (cx + rad * a.cos(), cy + rad * a.sin());
            let large = i32::from(sweep > std::f64::consts::PI);
            let (x0, y0) = pt(r, start);
            let (x1, y1) = pt(r, end);
            let d = if inner > 0.0 {
                let (x2, y2) = pt(inner, end);
                let (x3, y3) = pt(inner, start);
                format!(
                    "M{},{} A{r},{r} 0 {large} 1 {},{} L{},{} A{inner},{inner} 0 {large} 0 {},{} Z",
                    f(x0),
                    f(y0),
                    f(x1),
                    f(y1),
                    f(x2),
                    f(y2),
                    f(x3),
                    f(y3),
                    r = f(r),
                    inner = f(inner)
                )
            } else {
                format!(
                    "M{},{} L{},{} A{r},{r} 0 {large} 1 {},{} Z",
                    f(cx),
                    f(cy),
                    f(x0),
                    f(y0),
                    f(x1),
                    f(y1),
                    r = f(r)
                )
            };
            let _ = writeln!(
                svg,
                r##"<path d="{d}" fill="{colour}" stroke="#fff" stroke-width="1.5"/>"##
            );
            start = end;
        }
        if inner > 0.0 {
            let _ = writeln!(
                svg,
                r##"<text x="{}" y="{}" font-size="18" font-weight="bold" text-anchor="middle" fill="#222">{}</text><text x="{}" y="{}" font-size="10.5" text-anchor="middle" fill="#555">Total</text>"##,
                f(cx),
                f(cy + 2.0),
                xml(&compact(total)),
                f(cx),
                f(cy + 18.0)
            );
        }

        // Legend: swatch, label, value and share.
        let lx = cx + r + 40.0;
        let mut y = (cy - rows * 20.0 / 2.0 + 14.0).max(top + 10.0);
        for (i, v) in values.iter().enumerate() {
            let label = clip(&self.labels[i], 26);
            let _ = writeln!(
                svg,
                r##"<rect x="{}" y="{}" width="11" height="11" rx="2" fill="{}"/><text x="{}" y="{}" font-size="11.5" fill="#222">{}</text><text x="{}" y="{}" font-size="11.5" text-anchor="end" fill="#444">{}  ({}%)</text>"##,
                f(lx),
                f(y - 9.5),
                PALETTE[i % PALETTE.len()],
                f(lx + 17.0),
                f(y),
                xml(&label),
                f((lx + 300.0).min(W - 12.0)),
                f(y),
                xml(&grouped(*v)),
                xml(&percent(*v / total * 100.0))
            );
            y += 20.0;
        }
        svg.push_str("</svg>\n");
        svg
    }
}

fn percent(p: f64) -> String {
    if p >= 10.0 || p == 0.0 {
        format!("{p:.0}")
    } else {
        format!("{p:.1}")
    }
}

fn build_table(labels: &[String], series: &[Series], x_label: Option<&str>) -> Table {
    let cell = |s: &str| vec![Inline::Text(s.to_owned())];
    let mut header = vec![cell(x_label.unwrap_or("Label"))];
    header.extend(series.iter().map(|s| cell(&s.name)));
    let rows = labels
        .iter()
        .enumerate()
        .map(|(i, l)| {
            let mut row = vec![cell(l)];
            row.extend(series.iter().map(|s| cell(&plain_number(s.values[i]))));
            row
        })
        .collect();
    let mut aligns = vec![Align::Left];
    aligns.extend(series.iter().map(|_| Align::Right));
    Table {
        aligns,
        header,
        rows,
    }
}

/// An axis from `lo` to `hi` in round steps, about five of them: `(start, end, step)`.
fn nice_range(lo: f64, hi: f64) -> (f64, f64, f64) {
    let span = if hi > lo { hi - lo } else { hi.abs().max(1.0) };
    let rough = span / 5.0;
    let mag = 10f64.powf(rough.log10().floor());
    let unit = [1.0, 2.0, 2.5, 5.0, 10.0]
        .into_iter()
        .find(|u| u * mag >= rough)
        .unwrap_or(10.0);
    let step = unit * mag;
    let start = (lo / step).floor() * step;
    let mut end = (hi / step).ceil() * step;
    if end <= start {
        end = start + step;
    }
    (start, end, step)
}

/// The fonts a chart asks for, best first.
const FONTS: &str = "Noto Sans, Libertinus Serif, DejaVu Sans, Roboto, sans-serif";

fn open(w: f64, h: f64) -> String {
    format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\" font-family=\"{FONTS}\">\n",
        w = f(w),
        h = f(h)
    )
}

/// A coordinate with at most two decimals.
fn f(n: f64) -> String {
    let s = format!("{n:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chart(kind: &str, extra: &str) -> String {
        format!(
            r#"{{"type":"{kind}","title":"Sales & stock","labels":["Sugar","Salt","Rice"],"series":[{{"name":"Value","values":[168000,45000,90500.5]}}{extra}]}}"#
        )
    }

    #[test]
    fn a_chart_block_is_read_and_its_table_matches_the_old_snapshot_table() {
        let c = Chart::parse(&chart("bar", "")).unwrap();
        assert_eq!(c.kind, Kind::Bar);
        assert_eq!(c.title.as_deref(), Some("Sales & stock"));
        let t = c.table();
        assert_eq!(t.columns(), 2);
        assert_eq!(crate::doc::plain_text(&t.header[0]), "Label");
        assert_eq!(crate::doc::plain_text(&t.rows[0][1]), "168000");
        assert_eq!(crate::doc::plain_text(&t.rows[2][1]), "90500.50");
    }

    #[test]
    fn data_that_is_not_a_chart_is_refused() {
        for bad in [
            "not json",
            r#"{"type":"radar","labels":["a"],"series":[{"name":"x","values":[1]}]}"#,
            r#"{"type":"bar","labels":["a","b"],"series":[{"name":"x","values":[1]}]}"#,
            r#"{"type":"bar","labels":["a"],"series":[{"name":"x","values":[null]}]}"#,
            r#"{"type":"bar","labels":[],"series":[]}"#,
            r#"{"type":"bar","labels":["a"],"series":[{"name":"x","values":["3"]}]}"#,
        ] {
            assert!(Chart::parse(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn bar_line_pie_and_donut_are_drawn_the_rest_fall_back_to_the_table() {
        for kind in ["bar", "line", "pie", "donut"] {
            let c = Chart::parse(&chart(kind, "")).unwrap();
            let svg = c.svg().unwrap_or_else(|| panic!("{kind} is drawn"));
            assert!(svg.starts_with("<svg"), "{kind}");
            assert!(svg.contains("Sales &amp; stock"), "{kind}: title escaped");
            assert!(svg.trim_end().ends_with("</svg>"), "{kind}");
        }
        for kind in ["area", "stacked", "scatter"] {
            let c = Chart::parse(&chart(kind, "")).unwrap();
            assert!(c.svg().is_none(), "{kind} stays a table");
        }
    }

    #[test]
    fn a_chart_past_the_limits_or_a_pie_that_cannot_be_drawn_is_a_table() {
        let labels: Vec<String> = (0..51).map(|i| format!("\"L{i}\"")).collect();
        let values = vec!["1"; 51].join(",");
        let big = format!(
            r#"{{"type":"line","labels":[{}],"series":[{{"name":"s","values":[{values}]}}]}}"#,
            labels.join(",")
        );
        assert!(Chart::parse(&big).unwrap().svg().is_none());
        let negative =
            r#"{"type":"pie","labels":["a","b"],"series":[{"name":"s","values":[3,-1]}]}"#;
        assert!(Chart::parse(negative).unwrap().svg().is_none());
        let zero = r#"{"type":"pie","labels":["a","b"],"series":[{"name":"s","values":[0,0]}]}"#;
        assert!(Chart::parse(zero).unwrap().svg().is_none());
    }

    #[test]
    fn a_single_slice_and_a_flat_series_still_draw() {
        let one = r#"{"type":"donut","labels":["a","b"],"series":[{"name":"s","values":[5,0]}]}"#;
        assert!(
            Chart::parse(one)
                .unwrap()
                .svg()
                .unwrap()
                .contains("<circle")
        );
        let flat =
            r#"{"type":"line","labels":["a","b","c"],"series":[{"name":"s","values":[4,4,4]}]}"#;
        let svg = Chart::parse(flat).unwrap().svg().unwrap();
        assert!(!svg.contains("NaN") && !svg.contains("inf"), "{svg}");
        let zeros = r#"{"type":"bar","labels":["a"],"series":[{"name":"s","values":[0]}]}"#;
        let svg = Chart::parse(zeros).unwrap().svg().unwrap();
        assert!(!svg.contains("NaN") && !svg.contains("inf"), "{svg}");
    }

    #[test]
    fn numbers_read_short_on_an_axis_and_grouped_in_a_legend() {
        assert_eq!(compact(168000.0), "168k");
        assert_eq!(compact(1_500_000.0), "1.5M");
        assert_eq!(compact(2.5), "2.5");
        assert_eq!(grouped(168000.0), "168,000");
        assert_eq!(grouped(-1234.5), "-1,234.50");
        let (lo, hi, step) = nice_range(0.0, 168000.0);
        assert!(lo <= 0.0 && hi >= 168000.0 && step > 0.0);
    }
}
