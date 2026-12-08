//! The charts of an `.xlsx` workbook, as far as a note can draw them again: for each chart on a
//! sheet, its type, title and series with the cell ranges they read. The workbook import turns
//! these into `plot` blocks over the imported cells, so a chart keeps following its data.
//!
//! Nothing is evaluated and nothing is returned for a chart this cannot place: a chart of a kind
//! HQ does not draw, a series that reads something other than one block of cells, and so on. The
//! caller counts the charts it was given against the ones the file holds.

use std::collections::HashMap;

use super::chart::{C, child_c, kind, title_of};
use super::package::{Limits, Package, attr, is, parse_xml, read_rels, resolve_part};

const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";

/// A block of cells on one sheet, one-based and inclusive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CellRange {
    pub sheet: String,
    pub col1: u32,
    pub row1: u32,
    pub col2: u32,
    pub row2: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SeriesRefs {
    /// A literal name, or the cell range the name is read from.
    pub name: Option<String>,
    pub name_ref: Option<CellRange>,
    /// The labels (or x values of a scatter chart).
    pub categories: Option<CellRange>,
    pub values: Option<CellRange>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkbookChart {
    /// The sheet the chart sits on.
    pub on_sheet: String,
    /// `bar`, `stacked`, `line`, `area`, `pie`, `donut` or `scatter`.
    pub kind: String,
    pub title: Option<String>,
    pub series: Vec<SeriesRefs>,
}

/// The charts of a workbook that HQ draws, in sheet order. Anything unreadable gives none.
pub fn read_charts(bytes: &[u8], limits: &Limits) -> Vec<WorkbookChart> {
    read(bytes, limits).unwrap_or_default()
}

fn read(bytes: &[u8], limits: &Limits) -> Option<Vec<WorkbookChart>> {
    let mut pkg = Package::open(bytes, limits).ok()?;
    let max = pkg.nodes_limit();
    let book = pkg.read_text("xl/workbook.xml").ok()??;
    let book_rels = read_rels(&pkg.read_text("xl/_rels/workbook.xml.rels").ok()??, max);
    let doc = parse_xml(&book, false, max).ok()?;
    let mut out = Vec::new();
    for sheet in doc.descendants().filter(|n| is(*n, MAIN, "sheet")) {
        let (Some(name), Some(id)) = (sheet.attribute("name"), attr(sheet, R, "id")) else {
            continue;
        };
        let Some((target, false)) = book_rels.get(id) else {
            continue;
        };
        let part = resolve_part("xl", target);
        for drawing in related(&mut pkg, &part, "/drawing", max) {
            for chart in related(&mut pkg, &drawing, "/chart", max) {
                if let Some(xml) = pkg.read_text(&chart).ok().flatten()
                    && let Some(c) = one_chart(&xml, name, max)
                {
                    out.push(c);
                }
            }
        }
    }
    Some(out)
}

/// The parts `part` points to through a relationship whose type ends in `suffix`.
fn related(pkg: &mut Package<'_>, part: &str, suffix: &str, max: u32) -> Vec<String> {
    let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
    let rels_path = format!("{dir}/_rels/{file}.rels");
    let Some(xml) = pkg.read_text(&rels_path).ok().flatten() else {
        return Vec::new();
    };
    let Ok(doc) = parse_xml(&xml, false, max) else {
        return Vec::new();
    };
    let ids: HashMap<String, (String, bool)> = read_rels(&xml, max);
    let mut out = Vec::new();
    // Relationship order is the file's own, not the hash map's.
    for n in doc.descendants().filter(|n| n.is_element()) {
        let (Some(id), Some(ty)) = (n.attribute("Id"), n.attribute("Type")) else {
            continue;
        };
        if ty.ends_with(suffix)
            && let Some((target, false)) = ids.get(id)
        {
            let resolved = resolve_part(dir, target);
            if pkg.has(&resolved) {
                out.push(resolved);
            }
        }
    }
    out
}

fn one_chart(xml: &str, on_sheet: &str, max: u32) -> Option<WorkbookChart> {
    let doc = parse_xml(xml, false, max).ok()?;
    let chart = doc.descendants().find(|n| is(*n, C, "chart"))?;
    let area = chart.children().find(|n| is(*n, C, "plotArea"))?;
    let plot = area
        .children()
        .find(|n| n.is_element() && kind(*n).is_some())?;
    let mut ty = kind(plot)?.to_string();
    let grouping = child_c(plot, "grouping")
        .and_then(|n| n.attribute("val"))
        .unwrap_or("");
    if ty == "bar" && matches!(grouping, "stacked" | "percentStacked") {
        ty = "stacked".into();
    }
    let scatter = ty == "scatter";
    let mut series = Vec::new();
    for ser in plot.children().filter(|n| is(*n, C, "ser")) {
        let tx = child_c(ser, "tx");
        let name_ref = tx
            .and_then(|t| t.descendants().find(|n| is(*n, C, "f")))
            .and_then(|f| f.text())
            .and_then(parse_range);
        let name = tx
            .and_then(|t| t.descendants().find(|n| is(*n, C, "v")))
            .and_then(|v| v.text())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let formula = |tag: &str| {
            child_c(ser, tag)
                .and_then(|n| n.descendants().find(|d| is(*d, C, "f")))
                .and_then(|f| f.text())
                .and_then(parse_range)
        };
        series.push(SeriesRefs {
            name,
            name_ref,
            categories: formula(if scatter { "xVal" } else { "cat" }),
            values: formula(if scatter { "yVal" } else { "val" }),
        });
    }
    if series.is_empty() {
        return None;
    }
    Some(WorkbookChart {
        on_sheet: on_sheet.to_string(),
        kind: ty,
        title: title_of(chart),
        series,
    })
}

/// `Sheet1!$B$2:$B$13`, `'My sheet'!B2:B13` or a single cell. A union, a name or a 3D range is
/// not one block of cells and gives `None`.
pub fn parse_range(text: &str) -> Option<CellRange> {
    let text = text.trim();
    let (sheet, cells) = text.rsplit_once('!')?;
    let sheet = match sheet.strip_prefix('\'') {
        Some(inner) => inner.strip_suffix('\'')?.replace("''", "'"),
        None => sheet.to_string(),
    };
    if sheet.is_empty() || sheet.contains(':') || cells.contains(',') || cells.contains('(') {
        return None;
    }
    let (a, b) = cells.split_once(':').unwrap_or((cells, cells));
    let (col1, row1) = cell(a)?;
    let (col2, row2) = cell(b)?;
    Some(CellRange {
        sheet,
        col1: col1.min(col2),
        row1: row1.min(row2),
        col2: col1.max(col2),
        row2: row1.max(row2),
    })
}

fn cell(text: &str) -> Option<(u32, u32)> {
    let text = text.replace('$', "");
    let split = text.find(|c: char| c.is_ascii_digit())?;
    let (letters, digits) = text.split_at(split);
    if letters.is_empty() || letters.len() > 3 || !letters.chars().all(|c| c.is_ascii_alphabetic())
    {
        return None;
    }
    let col = letters
        .to_ascii_uppercase()
        .bytes()
        .fold(0u32, |n, b| n * 26 + u32::from(b - b'A') + 1);
    let row: u32 = digits.parse().ok()?;
    (row > 0 && col <= 16_384).then_some((col, row))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_are_read_with_or_without_quotes_and_dollars() {
        let r = parse_range("Sheet1!$B$2:$B$13").unwrap();
        assert_eq!(
            (r.sheet.as_str(), r.col1, r.row1, r.col2, r.row2),
            ("Sheet1", 2, 2, 2, 13)
        );
        let r = parse_range("'Q1 ''24'!A1:C3").unwrap();
        assert_eq!(r.sheet, "Q1 '24");
        assert_eq!((r.col2, r.row2), (3, 3));
        let one = parse_range("S!C5").unwrap();
        assert_eq!((one.col1, one.row1, one.col2, one.row2), (3, 5, 3, 5));
        assert!(parse_range("(S!A1:A2,S!C1:C2)").is_none());
        assert!(parse_range("A1:B2").is_none(), "no sheet named");
        assert!(parse_range("S!Total").is_none());
    }
}
