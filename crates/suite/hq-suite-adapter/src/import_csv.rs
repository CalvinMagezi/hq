//! A `.csv` or `.tsv` file as one native sheet note (bank and mobile-money statements, exports
//! from other tools), on this machine. The first row is the header. A column of dates becomes a
//! `date` column (cells hold the spreadsheet serial, like an imported workbook), a column of
//! numbers `int` or `num` (a thousands comma is dropped), anything else `text`. A column with a
//! leading zero in a value stays text, so a phone or account number keeps its zero.

use std::path::Path;

use anyhow::{Context, Result, bail};
use hq_suite_md::{BlockType, Grid, TypedBlock};

use crate::author::write_note;
use crate::import::{DEFAULT_FOLDER, ImportOptions, ImportReport, SheetReport, serial_of};

/// Largest file read, in bytes.
const MAX_BYTES: u64 = 16 * 1024 * 1024;

pub(crate) fn import_csv(vault: &Path, file: &Path, opts: &ImportOptions) -> Result<ImportReport> {
    let meta =
        std::fs::metadata(file).with_context(|| format!("{} cannot be read", file.display()))?;
    if meta.len() > MAX_BYTES {
        bail!("that file is larger than {} MB", MAX_BYTES / 1024 / 1024);
    }
    let bytes =
        std::fs::read(file).with_context(|| format!("{} cannot be read", file.display()))?;
    let text = String::from_utf8_lossy(&bytes);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let first_line = text.lines().next().unwrap_or("");
    // On a tie the later one wins, so a tab beats a semicolon beats a comma.
    let delimiter = b",;\t"
        .iter()
        .copied()
        .max_by_key(|d| first_line.bytes().filter(|b| b == d).count())
        .filter(|d| first_line.bytes().any(|b| b == *d))
        .unwrap_or(b',');
    let mut reader = csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .has_headers(false)
        .flexible(true)
        .from_reader(text.as_bytes());
    let mut records: Vec<Vec<String>> = Vec::new();
    for rec in reader.records() {
        let rec = rec.map_err(|e| anyhow::anyhow!("the file is not readable as CSV: {e}"))?;
        records.push(rec.iter().map(|c| c.trim().to_string()).collect());
    }
    while records
        .last()
        .is_some_and(|r| r.iter().all(String::is_empty))
    {
        records.pop();
    }
    if records.is_empty() {
        bail!("that file has no rows");
    }
    let cols = records.iter().map(Vec::len).max().unwrap_or(0);
    if cols == 0 || records.len() * cols > hq_suite_md::sheet::MAX_INLINE_CELLS {
        bail!(
            "that file has {} rows by {cols} columns, more than a note keeps inline",
            records.len()
        );
    }
    for r in &mut records {
        r.resize(cols, String::new());
    }
    // The header: no empty or repeated names.
    let mut seen = std::collections::HashSet::new();
    let mut renamed = 0;
    for (i, h) in records[0].iter_mut().enumerate() {
        if h.is_empty() {
            *h = format!("column {}", i + 1);
            renamed += 1;
        }
        let mut name = h.clone();
        let mut n = 2;
        while !seen.insert(name.to_lowercase()) {
            name = format!("{h} ({n})");
            n += 1;
            renamed += 1;
        }
        *h = name;
    }
    let mut types = Vec::new();
    for c in 0..cols {
        let cells: Vec<&str> = records[1..]
            .iter()
            .map(|r| r[c].as_str())
            .filter(|v| !v.is_empty())
            .collect();
        types.push(column_type(&cells));
    }
    // Cells in the form the note holds them.
    let rows: Vec<Vec<String>> = records[1..]
        .iter()
        .map(|r| {
            r.iter()
                .enumerate()
                .map(|(c, v)| match (types[c], v.is_empty()) {
                    (_, true) => String::new(),
                    ("date", _) => {
                        serial_of(v).map_or_else(|| v.clone(), hq_suite_calc::format_number)
                    }
                    ("int" | "num", _) => v.replace(',', ""),
                    _ => v.clone(),
                })
                .collect()
        })
        .collect();
    let sheet_name = file
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Sheet1".into());
    let sheet_name: String = sheet_name
        .chars()
        .map(|c| if c.is_control() || c == '"' { ' ' } else { c })
        .collect();
    let grid = Grid {
        header: records[0].clone(),
        rows,
    };
    let types_joined = types.join(",");
    let block = TypedBlock::new(
        BlockType::Sheet,
        &[
            ("name", sheet_name.as_str()),
            ("types", types_joined.as_str()),
        ],
        &grid.render("\n"),
    )
    .render("\n");
    let title = opts
        .title
        .clone()
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| sheet_name.clone());
    let body = format!("# {title}\n\n{block}\n");
    let mut report = ImportReport {
        bytes: body.len(),
        ..ImportReport::default()
    };
    report.sheets.push(SheetReport {
        name: sheet_name,
        rows: records.len(),
        cols,
        renamed_headers: renamed,
        ..SheetReport::default()
    });
    report.path = write_note(
        vault,
        "sheet",
        &title,
        Some(opts.folder.as_deref().unwrap_or(DEFAULT_FOLDER)),
        &body,
    )?;
    Ok(report)
}

/// `date` when every value is an ISO date, `int` or `num` when every value is a number (and none
/// has a leading zero), otherwise `text`.
fn column_type(cells: &[&str]) -> &'static str {
    if cells.is_empty() {
        return "text";
    }
    if cells.iter().all(|v| is_iso_date(v)) {
        return "date";
    }
    let numbers: Option<Vec<f64>> = cells.iter().map(|v| as_number(v)).collect();
    match numbers {
        Some(n) if n.iter().all(|x| x.fract() == 0.0) && cells.iter().all(|v| !v.contains('.')) => {
            "int"
        }
        Some(_) => "num",
        None => "text",
    }
}

fn is_iso_date(v: &str) -> bool {
    let date = v.get(..10).unwrap_or("");
    let rest = &v[date.len()..];
    (rest.is_empty() || (rest.len() >= 9 && (rest.starts_with('T') || rest.starts_with(' '))))
        && chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").is_ok()
        && serial_of(&v.replacen(' ', "T", 1)).is_some()
}

/// A number, with thousands commas allowed, that does not hide a leading zero.
fn as_number(v: &str) -> Option<f64> {
    let t = v.trim();
    let body = t.strip_prefix('-').unwrap_or(t);
    if body.len() > 1 && body.starts_with('0') && !body.starts_with("0.") {
        return None;
    }
    let cleaned = if body.contains(',') {
        let (int, _) = body.split_once('.').unwrap_or((body, ""));
        let groups: Vec<&str> = int.split(',').collect();
        let ok = groups[0].len() <= 3
            && !groups[0].is_empty()
            && groups[1..].iter().all(|g| g.len() == 3)
            && groups.iter().all(|g| g.chars().all(|c| c.is_ascii_digit()));
        if !ok {
            return None;
        }
        t.replace(',', "")
    } else {
        t.to_string()
    };
    cleaned.parse::<f64>().ok().filter(|n| n.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_are_typed_from_their_values() {
        assert_eq!(column_type(&["2026-11-03", "2026-11-04"]), "date");
        assert_eq!(column_type(&["15000", "-300"]), "int");
        assert_eq!(column_type(&["1,500", "250,000"]), "int");
        assert_eq!(column_type(&["1.5", "2"]), "num");
        assert_eq!(column_type(&["0770000001", "0770000002"]), "text");
        assert_eq!(column_type(&["12", "n/a"]), "text");
        assert_eq!(column_type(&["1,5", "2"]), "text");
        assert_eq!(column_type(&[]), "text");
    }
}
