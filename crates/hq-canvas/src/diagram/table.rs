//! A table: comparisons, decisions, price lists. Columns are sized from what they hold, numbers
//! line up on the right, and a row with a `tone` stands out.

use super::{Drawing, Fluid, block, mark};
use crate::Finding;
use crate::layout::text::{Wrapped, widest_word, wrap};
use crate::model::{Element, Kind};
use crate::paint::{Align, Rect, Shape, Style};
use crate::theme::{Rgba, Theme};

const SIZE: f32 = 14.0;
const PAD_X: f32 = 12.0;
const PAD_Y: f32 = 8.0;
/// A column takes no more than this before others have had their share.
const WIDE: f32 = 280.0;
const MAX_COLUMNS: usize = 12;
const MAX_ROWS: usize = 200;
const TITLE: (f32, u16) = (16.0, 600);

struct Row {
    id: String,
    cells: Vec<String>,
    tone: Option<Rgba>,
}

struct Table {
    id: String,
    title: String,
    head: Vec<String>,
    rows: Vec<Row>,
    /// Whether each column holds only figures.
    figures: Vec<bool>,
    theme: Theme,
}

fn cells(text: &str) -> Vec<String> {
    let text = text.trim();
    let text = text.strip_prefix('|').unwrap_or(text);
    let text = text.strip_suffix('|').unwrap_or(text);
    text.split('|').map(|c| c.trim().to_string()).collect()
}

/// `40,000`, `12%`, `UGX 5,000`, `-3.5`.
fn figure(cell: &str) -> bool {
    let cell = cell.trim();
    let rest = match cell.split_once(' ') {
        Some((unit, rest))
            if unit.len() <= 4 && unit.chars().all(|c| c.is_ascii_uppercase() || c == '$') =>
        {
            rest
        }
        _ => cell.trim_start_matches(['$', '€', '£']),
    };
    let rest = rest.trim_start_matches(['-', '+']).trim_end_matches('%');
    rest.starts_with(|c: char| c.is_ascii_digit())
        && rest
            .chars()
            .all(|c| c.is_ascii_digit() || c == ',' || c == '.')
}

impl Table {
    fn weight(&self, column: usize) -> u16 {
        if column == 0 { 600 } else { 400 }
    }

    fn all_rows(&self) -> impl Iterator<Item = (&[String], bool)> {
        std::iter::once((self.head.as_slice(), true))
            .filter(|(h, _)| !h.is_empty())
            .chain(self.rows.iter().map(|r| (r.cells.as_slice(), false)))
    }

    fn columns(&self) -> usize {
        self.figures.len()
    }

    /// The widest each column wants to be, and the narrowest it can be without breaking a word.
    fn wants(&self) -> (Vec<f32>, Vec<f32>) {
        let n = self.columns();
        let (mut want, mut least) = (vec![PAD_X * 2.0 + 16.0; n], vec![PAD_X * 2.0 + 16.0; n]);
        for (row, head) in self.all_rows() {
            for (i, cell) in row.iter().enumerate().take(n) {
                let weight = if head { 600 } else { self.weight(i) };
                let whole = wrap(cell, SIZE, weight, f32::MAX, None).width;
                want[i] = want[i].max(whole.min(WIDE).ceil() + PAD_X * 2.0 + 1.0);
                // A figure is never broken: `UGX` on one line and `22,000` on the next misleads.
                let unbroken = if !head && self.figures[i] {
                    whole
                } else {
                    widest_word(cell, SIZE, weight)
                };
                least[i] = least[i].max(unbroken.ceil() + PAD_X * 2.0 + 1.0);
            }
        }
        for (w, l) in want.iter_mut().zip(&least) {
            *w = w.max(*l);
        }
        (want, least)
    }

    /// The width of each column in a table `width` wide.
    fn widths(&self, width: f32) -> Vec<f32> {
        let (want, least) = self.wants();
        let (all_want, all_least): (f32, f32) = (want.iter().sum(), least.iter().sum());
        if all_want <= width {
            want.iter().map(|w| w * width / all_want.max(1.0)).collect()
        } else if all_least < width {
            let spare = (width - all_least) / (all_want - all_least).max(1.0);
            want.iter()
                .zip(&least)
                .map(|(w, l)| l + (w - l) * spare)
                .collect()
        } else {
            least
                .iter()
                .map(|l| l * width / all_least.max(1.0))
                .collect()
        }
    }

    fn set(&self, row: &[String], head: bool, widths: &[f32]) -> (Vec<Wrapped>, f32) {
        let set: Vec<Wrapped> = widths
            .iter()
            .enumerate()
            .map(|(i, w)| {
                let cell = row.get(i).map_or("", String::as_str);
                let weight = if head { 600 } else { self.weight(i) };
                wrap(cell, SIZE, weight, w - PAD_X * 2.0, None)
            })
            .collect();
        let tall = set.iter().map(Wrapped::height).fold(0.0, f32::max) + PAD_Y * 2.0;
        (set, tall)
    }

    fn title_height(&self, width: f32) -> f32 {
        if self.title.is_empty() {
            0.0
        } else {
            wrap(&self.title, TITLE.0, TITLE.1, width, Some(3)).height() + 8.0
        }
    }
}

impl Fluid for Table {
    fn natural_width(&self) -> f32 {
        let title = wrap(&self.title, TITLE.0, TITLE.1, 480.0, None).width;
        // Past this its words come out too small on a phone, so cells wrap instead.
        self.wants()
            .0
            .iter()
            .sum::<f32>()
            .max(title)
            .min(520.0)
            .max(self.min_width())
            .max(240.0)
    }

    fn min_width(&self) -> f32 {
        self.wants().1.iter().sum::<f32>().max(160.0)
    }

    fn height(&self, width: f32) -> f32 {
        let widths = self.widths(width);
        let rows: f32 = self
            .all_rows()
            .map(|(row, head)| self.set(row, head, &widths).1)
            .sum();
        self.title_height(width) + rows.max(24.0)
    }

    fn draw(&self, width: f32, height: f32, findings: &mut Vec<Finding>) -> Drawing {
        let mut drawing = Drawing {
            w: width,
            h: height,
            ..Default::default()
        };
        let scene = &mut drawing.scene;
        let mut y = 0.0;
        if !self.title.is_empty() {
            let title = wrap(&self.title, TITLE.0, TITLE.1, width, Some(3));
            block(
                scene,
                &title,
                (0.0, y),
                TITLE,
                self.theme.text,
                Align::Start,
            );
            y += self.title_height(width);
        }
        if self.columns() == 0 {
            return drawing;
        }
        if self.wants().1.iter().sum::<f32>() > width + 1.0 {
            findings.push(Finding::new(
                &self.id,
                "has too many columns for this width, so words are broken; drop a column or give it \
                 a wider board",
            ));
        }
        let widths = self.widths(width);
        let top = y;
        let mut rows = self.rows.iter();
        for (row, head) in self.all_rows() {
            let (set, tall) = self.set(row, head, &widths);
            let meta = if head { None } else { rows.next() };
            let fill = if head {
                Some(self.theme.surface)
            } else {
                meta.and_then(|r| r.tone)
                    .map(|t| self.theme.tinted(t, 0.14).0)
            };
            let band = Rect {
                x: 0.0,
                y,
                w: width,
                h: tall,
            };
            if let Some(fill) = fill {
                let style = |radius| Style {
                    fill: Some(fill),
                    radius,
                    ..Default::default()
                };
                let (first, last) = (y <= top, y + tall >= height - 0.5);
                if first || last {
                    // The outer corners are round; a square patch keeps the inner edge straight.
                    scene.shapes.push(Shape::Rect(band, style(8.0)));
                    if !(first && last) {
                        let inner = Rect {
                            y: if first { y + tall / 2.0 } else { y },
                            h: tall / 2.0,
                            ..band
                        };
                        scene.shapes.push(Shape::Rect(inner, style(0.0)));
                    }
                } else {
                    scene.shapes.push(Shape::Rect(band, style(0.0)));
                }
            }
            if y > top {
                scene.shapes.push(Shape::Path(
                    format!("M 0 {y:.1} H {width:.1}"),
                    Style {
                        stroke: Some((self.theme.border, 1.0)),
                        ..Default::default()
                    },
                ));
            }
            let mut x = 0.0;
            for (i, words) in set.iter().enumerate() {
                let (at, anchor) = if self.figures[i] {
                    (x + widths[i] - PAD_X, Align::End)
                } else {
                    (x + PAD_X, Align::Start)
                };
                let weight = if head { 600 } else { self.weight(i) };
                let color = if head {
                    self.theme.muted
                } else {
                    self.theme.text
                };
                block(scene, words, (at, y + PAD_Y), (SIZE, weight), color, anchor);
                x += widths[i];
            }
            if let Some(r) = meta {
                mark(scene, &r.id, "tr", 1, band, &r.cells.join(" | "));
            }
            y += tall;
        }
        scene.shapes.push(Shape::Rect(
            Rect {
                x: 0.5,
                y: top + 0.5,
                w: width - 1.0,
                h: (y - top - 1.0).max(0.0),
            },
            Style {
                stroke: Some((self.theme.border, 1.0)),
                radius: 8.0,
                ..Default::default()
            },
        ));
        drawing
    }
}

pub(crate) fn table(el: &Element, theme: &Theme, findings: &mut Vec<Finding>) -> Box<dyn Fluid> {
    let head = el.attr("columns").map(cells).unwrap_or_default();
    let mut rows: Vec<Row> = el
        .children
        .iter()
        .filter(|c| c.kind == Kind::Tr)
        .map(|r| Row {
            id: r.id.clone(),
            cells: cells(&r.text),
            tone: r.attr("tone").and_then(|t| theme.color(t)),
        })
        .collect();
    if rows.len() > MAX_ROWS {
        findings.push(Finding::new(
            &el.id,
            format!("only the first {MAX_ROWS} rows are drawn"),
        ));
        rows.truncate(MAX_ROWS);
    }
    let mut n = rows
        .iter()
        .map(|r| r.cells.len())
        .chain([head.len()])
        .max()
        .unwrap_or(0);
    if rows.is_empty() {
        findings.push(Finding::new(
            &el.id,
            "needs rows: <tr>First cell | second cell</tr>",
        ));
    }
    if n > MAX_COLUMNS {
        findings.push(Finding::new(
            &el.id,
            format!("only the first {MAX_COLUMNS} columns are drawn"),
        ));
        n = MAX_COLUMNS;
    }
    if !head.is_empty() {
        for r in rows.iter().filter(|r| r.cells.len() != head.len()) {
            findings.push(Finding::new(
                &r.id,
                format!("has {} cells for {} columns", r.cells.len(), head.len()),
            ));
        }
    }
    let figures = (0..n)
        .map(|i| {
            let mut held = rows
                .iter()
                .filter_map(|r| r.cells.get(i))
                .filter(|c| !c.is_empty() && c.as_str() != "-")
                .peekable();
            held.peek().is_some() && held.all(|c| figure(c))
        })
        .collect();
    Box::new(Table {
        id: el.id.clone(),
        title: el.attr("title").unwrap_or_default().to_string(),
        head,
        rows,
        figures,
        theme: theme.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn figures_are_told_from_words() {
        for yes in ["40,000", "12%", "UGX 5,000", "-3.5", "$12", "+4"] {
            assert!(figure(yes), "{yes}");
        }
        for no in ["Low", "3 days", "PR 12 open", "v1.2.3 beta", ""] {
            assert!(!figure(no), "{no}");
        }
    }
}
