//! Reading an `.xlsx` workbook into one native sheet note, on this machine, with no network and no
//! model: `hq suite import-workbook`.
//!
//! Each visible tab becomes one `sheet` block of the note (so a formula can still read another tab
//! by name), the first row of the tab is the block's header row, and cell positions are kept, so
//! `B7` is still `B7`. A formula the engine can calculate is kept as a formula. A formula it cannot
//! (`ARRAYFORMULA`, `FILTER`, `SORT`, `MAP`, `GOOGLEFINANCE`, syntax it cannot read, a shared
//! formula whose text cannot be trusted) is replaced by the value the file saved for it, and the
//! report says how many and which functions were the cause. A kept formula whose answer differs
//! from the saved one is listed, so nothing is silently wrong. The report holds sheet names, cell
//! addresses and counts, never a value.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

use anyhow::{Context, Result, bail};
use hq_convert::ingest::{
    FormulaCaps, FormulaCell, FormulaSheet, Limits, ValueKind, read_formulas,
};
use hq_suite_calc::{CalcError, FUNCTIONS, Value, Workbook, column_name};
use hq_suite_md::{BlockType, Grid, TypedBlock};

use crate::author::write_note;
use crate::calc::functions_in;

/// Where an imported workbook goes when the caller names no folder. `_data` is private: agent
/// read tools refuse it and the search index never walks it.
pub const DEFAULT_FOLDER: &str = "_data/imports";

/// Longest formula kept as a formula. Longer ones are saved as their value.
const MAX_FORMULA_CHARS: usize = 2000;
/// Cells over which a mismatch list stops growing.
const MAX_LISTED: usize = 12;
/// A result this close to the saved one is the same number.
const ABSOLUTE_TOLERANCE: f64 = 1e-6;
const RELATIVE_TOLERANCE: f64 = 1e-9;

#[derive(Debug, Clone, Default)]
pub struct ImportOptions {
    /// The note's title. Default: the file's name without `.xlsx`.
    pub title: Option<String>,
    /// A vault folder. Default: [`DEFAULT_FOLDER`].
    pub folder: Option<String>,
}

#[derive(Debug, Default)]
pub struct SheetReport {
    pub name: String,
    pub rows: usize,
    pub cols: usize,
    /// Formulas the note keeps and calculates.
    pub kept: usize,
    /// Formulas replaced by the value the file saved.
    pub frozen: usize,
    /// Kept formulas whose answer differs from the saved one (cell addresses, at most a few).
    pub differs: Vec<String>,
    pub differs_total: usize,
    /// Text cells that read as a number (an account number, a phone number): the note's engine
    /// reads them as numbers, and a leading zero shows as it is typed only in the cell's text.
    pub text_as_number: usize,
    /// Header cells given a ` (2)` so two columns do not share a name.
    pub renamed_headers: usize,
}

#[derive(Debug, Default)]
pub struct ImportReport {
    pub path: String,
    pub sheets: Vec<SheetReport>,
    pub hidden_skipped: Vec<String>,
    /// Kept formulas that use `TODAY` or `NOW`, which are not compared with the saved value.
    pub volatile: usize,
    /// Kept formulas the file holds no saved answer for, so there was nothing to compare.
    pub unsaved: usize,
    /// Charts the workbook holds, and how many of them came across as `plot` blocks.
    pub charts_found: usize,
    pub charts_kept: usize,
    /// Why formulas were frozen: a function name, or a short phrase.
    pub frozen_by: BTreeMap<String, usize>,
    pub bytes: usize,
}

struct Tab<'a> {
    sheet: &'a FormulaSheet,
    rows: usize,
    cols: usize,
    /// (row, col) -> index into `sheet.cells`.
    at: BTreeMap<(u32, u32), usize>,
}

fn is_known_function(name: &str) -> bool {
    matches!(name, "TODAY" | "NOW") || FUNCTIONS.contains(&name)
}

/// A date cell's `YYYY-MM-DD[THH:MM:SS]` text as a spreadsheet serial (days since 1899-12-30).
pub(crate) fn serial_of(iso: &str) -> Option<f64> {
    let epoch = chrono::NaiveDate::from_ymd_opt(1899, 12, 30)?.and_hms_opt(0, 0, 0)?;
    let when = chrono::NaiveDateTime::parse_from_str(iso, "%Y-%m-%dT%H:%M:%S")
        .ok()
        .or_else(|| {
            chrono::NaiveDate::parse_from_str(iso, "%Y-%m-%d")
                .ok()?
                .and_hms_opt(0, 0, 0)
        })?;
    Some((when - epoch).num_seconds() as f64 / 86_400.0)
}

fn number_text(n: f64) -> String {
    hq_suite_calc::format_number(n)
}

/// What the note will say in a cell whose formula is not kept.
fn saved_text(cell: &FormulaCell) -> String {
    match cell.kind {
        ValueKind::Date => serial_of(&cell.value).map_or_else(|| cell.value.clone(), number_text),
        _ => cell.value.clone(),
    }
}

/// Why a formula cannot be kept as a formula, or `None` if it can.
fn why_frozen(
    cell: &FormulaCell,
    formula: &str,
    row: u32,
    wb: &Workbook,
    sheet: usize,
) -> Option<String> {
    if cell.shared || formula.is_empty() {
        return Some("a shared formula (its text cannot be trusted)".into());
    }
    if row == 0 {
        return Some("a formula in a header row".into());
    }
    if formula.chars().count() > MAX_FORMULA_CHARS || formula.contains(['\n', '\r']) {
        return Some("a formula too long or with a line break".into());
    }
    let unknown: Vec<String> = functions_in(formula)
        .into_iter()
        .map(|f| f.strip_prefix("XLFN.").map(str::to_string).unwrap_or(f))
        .filter(|f| !is_known_function(f))
        .collect();
    if let Some(first) = unknown.into_iter().next() {
        return Some(first);
    }
    if !wb.formula_parses(sheet, formula) {
        return Some("syntax the engine cannot read".into());
    }
    None
}

fn same_as_saved(ours: &Value, cell: &FormulaCell) -> bool {
    match (ours, cell.kind) {
        (Value::Num(a), ValueKind::Number | ValueKind::Date) => {
            let b = if cell.kind == ValueKind::Date {
                serial_of(&cell.value)
            } else {
                cell.value.parse::<f64>().ok()
            };
            b.is_some_and(|b| {
                let diff = (a - b).abs();
                diff <= ABSOLUTE_TOLERANCE || diff <= RELATIVE_TOLERANCE * a.abs().max(b.abs())
            })
        }
        (Value::Text(a), ValueKind::Text) => *a == cell.value,
        (Value::Text(a), ValueKind::Empty) => a.is_empty(),
        (Value::Empty, ValueKind::Empty) => true,
        (Value::Empty, ValueKind::Text) => cell.value.is_empty(),
        (Value::Bool(a), ValueKind::Bool) => *a == (cell.value == "TRUE"),
        (Value::Err(_), ValueKind::Error) => true,
        _ => false,
    }
}

fn looks_like_number(text: &str) -> bool {
    let t = text.trim();
    t.parse::<f64>().is_ok_and(f64::is_finite)
        || matches!(t.to_ascii_uppercase().as_str(), "TRUE" | "FALSE")
}

/// Imports the workbook at `file` as one note in `vault`. Never replaces a note.
pub fn import_workbook(vault: &Path, file: &Path, opts: &ImportOptions) -> Result<ImportReport> {
    if matches!(
        file.extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("csv" | "tsv")
    ) {
        return crate::import_csv::import_csv(vault, file, opts);
    }
    let bytes =
        std::fs::read(file).with_context(|| format!("{} cannot be read", file.display()))?;
    let book = read_formulas(&bytes, &Limits::default(), &FormulaCaps::default())
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let mut report = ImportReport::default();
    let mut tabs: Vec<Tab> = Vec::new();
    for sheet in &book {
        if !sheet.visible {
            report.hidden_skipped.push(sheet.name.clone());
            continue;
        }
        let mut at = BTreeMap::new();
        let (mut rows, mut cols) = (0usize, 0usize);
        for (i, c) in sheet.cells.iter().enumerate() {
            at.insert((c.row, c.col), i);
            rows = rows.max(c.row as usize + 1);
            cols = cols.max(c.col as usize + 1);
        }
        if rows == 0 {
            continue;
        }
        if rows * cols > hq_suite_md::sheet::MAX_INLINE_CELLS {
            bail!(
                "the tab `{}` spans {rows} rows by {cols} columns, more than a note keeps inline",
                sheet.name
            );
        }
        tabs.push(Tab {
            sheet,
            rows,
            cols,
            at,
        });
    }
    if tabs.is_empty() {
        bail!("that workbook has no visible tab with anything in it");
    }

    // The engine, loaded with exactly the text the note will hold.
    let mut wb = Workbook::new();
    for t in &tabs {
        wb.add_sheet(&t.sheet.name);
    }
    // The cells (row, column) each tab keeps as formulas.
    let mut kept_cells: Vec<BTreeSet<(u32, u32)>> = Vec::new();
    let mut texts: Vec<Vec<Vec<String>>> = Vec::new();
    for (si, t) in tabs.iter().enumerate() {
        let mut grid = vec![vec![String::new(); t.cols]; t.rows];
        let mut kept_here = BTreeSet::new();
        let mut sr = SheetReport {
            name: t.sheet.name.clone(),
            rows: t.rows,
            cols: t.cols,
            ..SheetReport::default()
        };
        for (&(row, col), &i) in &t.at {
            let cell = &t.sheet.cells[i];
            let formula = cell.formula.as_deref();
            let kept = match formula {
                Some(f) => match why_frozen(cell, f, row, &wb, si) {
                    None => Some(f.to_string()),
                    Some(why) => {
                        sr.frozen += 1;
                        *report.frozen_by.entry(why).or_default() += 1;
                        None
                    }
                },
                None => None,
            };
            let text = match &kept {
                Some(f) => format!("={f}"),
                None => saved_text(cell),
            };
            if kept.is_some() {
                sr.kept += 1;
                kept_here.insert((row, col));
            } else if cell.kind == ValueKind::Text && looks_like_number(&text) {
                sr.text_as_number += 1;
            }
            grid[row as usize][col as usize] = text;
        }
        // A header row cannot repeat a name.
        let mut seen = std::collections::HashSet::new();
        for cell in &mut grid[0] {
            if !cell.is_empty() && !seen.insert(cell.clone()) {
                let base = cell.clone();
                let mut n = 2;
                while !seen.insert(format!("{base} ({n})")) {
                    n += 1;
                }
                *cell = format!("{base} ({n})");
                sr.renamed_headers += 1;
            }
        }
        for (r, row) in grid.iter().enumerate() {
            for (c, text) in row.iter().enumerate().filter(|(_, t)| !t.trim().is_empty()) {
                wb.set(si, c as u32, r as u32, text);
            }
        }
        report.sheets.push(sr);
        kept_cells.push(kept_here);
        texts.push(grid);
    }
    wb.set_clock(unix_days_now());

    // A kept formula that still cannot be calculated (a defined name, a refusal inside a function)
    // is saved as its value too, until none is left.
    for _ in 0..3 {
        let mut changed = false;
        for (si, t) in tabs.iter().enumerate() {
            let stuck: Vec<(u32, u32)> = kept_cells[si]
                .iter()
                .copied()
                .filter(|&(row, col)| wb.get(si, col, row) == Value::Err(CalcError::Name))
                .collect();
            for (row, col) in stuck {
                let text = saved_text(&t.sheet.cells[t.at[&(row, col)]]);
                wb.set(si, col, row, &text);
                texts[si][row as usize][col as usize] = text;
                kept_cells[si].remove(&(row, col));
                let sr = &mut report.sheets[si];
                sr.kept -= 1;
                sr.frozen += 1;
                *report
                    .frozen_by
                    .entry("reads something that cannot be calculated".into())
                    .or_default() += 1;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }

    // Compare what the engine now says with what the file saved.
    for (si, t) in tabs.iter().enumerate() {
        for &(row, col) in &kept_cells[si] {
            let cell = &t.sheet.cells[t.at[&(row, col)]];
            let upper = texts[si][row as usize][col as usize].to_ascii_uppercase();
            if upper.contains("TODAY(") || upper.contains("NOW(") {
                report.volatile += 1;
                continue;
            }
            // A file written by a program that does not calculate (a script, a library) saves no
            // answer to compare with: nothing to disagree with, and the report says so.
            if cell.kind == ValueKind::Empty && cell.value.is_empty() {
                report.unsaved += 1;
                continue;
            }
            if !same_as_saved(&wb.get(si, col, row), cell) {
                let sr = &mut report.sheets[si];
                sr.differs_total += 1;
                if sr.differs.len() < MAX_LISTED {
                    sr.differs.push(format!("{}{}", column_name(col), row + 1));
                }
            }
        }
    }

    // A column is a date column when most of its numbers are dates, and a number column when
    // every cell in it is a number or a formula: a file written as numbers must stay numbers
    // when it is written out again, or `SUM` over it would add up text and answer 0.
    let codes = hq_convert::ingest::number_codes(&bytes, &Limits::default());
    let blocks: Vec<String> = tabs
        .iter()
        .enumerate()
        .map(|(si, t)| {
            // A title above the column names: the rows down to the names are headings, and the
            // column types come from the rows under them.
            let head = header_row(t, &texts[si]);
            let types: Vec<String> = (0..t.cols)
                .map(|c| {
                    let (mut dates, mut numbers, mut others) = (0usize, 0usize, 0usize);
                    let (mut formulas, mut fractions) = (0usize, 0usize);
                    for (r, row) in texts[si].iter().enumerate().skip(head + 1) {
                        if kept_cells[si].contains(&(r as u32, c as u32)) {
                            formulas += 1;
                        } else if let Some(&i) = t.at.get(&(r as u32, c as u32)) {
                            match t.sheet.cells[i].kind {
                                ValueKind::Date => dates += 1,
                                ValueKind::Number => {
                                    numbers += 1;
                                    if row[c].trim().parse::<f64>().is_ok_and(|n| n.fract() != 0.0)
                                    {
                                        fractions += 1;
                                    }
                                }
                                _ if row[c].trim().is_empty() => {}
                                _ => others += 1,
                            }
                        }
                    }
                    if dates > 0 && dates >= numbers {
                        "date".to_string()
                    } else if numbers + formulas > 0 && dates == 0 && others == 0 {
                        // The workbook's number formats: a column shown as percentages or as an
                        // amount in a currency is typed so, and the cells keep their raw numbers.
                        let codes: Vec<Option<&String>> = (head + 1..t.rows)
                            .filter(|&r| !texts[si][r][c].trim().is_empty())
                            .map(|r| {
                                crate::import_formats::code_at(
                                    &codes,
                                    &t.sheet.name,
                                    r as u32,
                                    c as u32,
                                )
                            })
                            .collect();
                        if let Some(kind) = crate::import_formats::column_type(&codes) {
                            kind
                        } else if formulas > 0 || fractions > 0 {
                            "num".to_string()
                        } else {
                            "int".to_string()
                        }
                    } else {
                        "text".to_string()
                    }
                })
                .collect();
            let grid = Grid {
                header: texts[si][0].clone(),
                rows: texts[si][1..].to_vec(),
            };
            let types = types.join(",");
            let head_attr = (head + 1).to_string();
            let mut attrs = vec![("name", t.sheet.name.as_str()), ("types", types.as_str())];
            if head > 0 {
                attrs.push(("head", head_attr.as_str()));
            }
            TypedBlock::new(BlockType::Sheet, &attrs, &grid.render("\n")).render("\n")
        })
        .collect();

    let title = opts
        .title
        .clone()
        .filter(|t| !t.trim().is_empty())
        .or_else(|| file.file_stem().map(|s| s.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "Imported workbook".into());
    let names: Vec<String> = tabs.iter().map(|t| t.sheet.name.clone()).collect();
    let charts = hq_convert::ingest::read_charts(&bytes, &Limits::default());
    let planned = crate::import_charts::plan(&charts, &names, &texts);
    report.charts_found = planned.found;
    report.charts_kept = planned.kept;
    let render = |stem: &str| {
        let mut parts = blocks.clone();
        parts.extend(planned.plots.iter().map(|p| p.render(stem, &names[p.tab])));
        format!("# {title}\n\n{}\n", parts.join("\n\n"))
    };
    let predicted = crate::author::stem_of(&title);
    let body = render(&predicted);
    report.bytes = body.len();
    let folder = opts.folder.as_deref().unwrap_or(DEFAULT_FOLDER);
    report.path = write_note(vault, "sheet", &title, Some(folder), &body)?;
    // A name already taken gets a number, and a plot that names the note must follow it.
    let stem = report
        .path
        .rsplit('/')
        .next()
        .unwrap_or("")
        .trim_end_matches(".md")
        .to_string();
    if stem != predicted && planned.plots.iter().any(|p| p.tab != 0) {
        let again = render(&stem);
        let note = format!(
            "---\ntitle: {}\nsuite_kind: sheet\nsuite_fidelity: native\n---\n\n{again}",
            crate::author::yaml_quoted(&title),
        );
        let target = hq_suite_store::SuitePaths::new(vault).resolve(&report.path)?;
        hq_suite_store::fsx::atomic_write(&target, note.as_bytes())?;
        report.bytes = again.len();
    }
    Ok(report)
}

/// How far down the column names can be for the rows above them to count as a title.
const MAX_TITLE_ROWS: usize = 5;

/// The row that names the columns: 0, unless the tab opens with a title (a first row with at
/// most one filled cell). Then it is the last row of text, with two or more cells, above the
/// first row that holds a number, a date or a formula, within the first few rows.
fn header_row(tab: &Tab, grid: &[Vec<String>]) -> usize {
    let filled = |row: &[String]| row.iter().filter(|c| !c.trim().is_empty()).count();
    if grid.first().is_none_or(|row| filled(row) > 1) {
        return 0;
    }
    let is_data = |r: usize| {
        (0..tab.cols).any(|c| {
            tab.at.get(&(r as u32, c as u32)).is_some_and(|&i| {
                let cell = &tab.sheet.cells[i];
                cell.formula.is_some() || matches!(cell.kind, ValueKind::Number | ValueKind::Date)
            })
        })
    };
    let mut names = 0;
    for (r, row) in grid.iter().enumerate().take(MAX_TITLE_ROWS + 1).skip(1) {
        if filled(row) < 2 {
            continue;
        }
        if is_data(r) {
            return names;
        }
        names = r;
    }
    // No data row in reach: nothing says where a title ends.
    0
}

/// Local date and time as days since 1970-01-01.
fn unix_days_now() -> f64 {
    let now = chrono::Local::now().naive_local();
    let epoch = chrono::NaiveDate::from_ymd_opt(1970, 1, 1)
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .unwrap_or_default();
    (now - epoch).num_seconds() as f64 / 86_400.0
}

/// The report in plain words: counts, tab names and cell addresses, never a value.
pub fn report_text(r: &ImportReport) -> String {
    let mut out = String::new();
    let kept: usize = r.sheets.iter().map(|s| s.kept).sum();
    let frozen: usize = r.sheets.iter().map(|s| s.frozen).sum();
    let _ = writeln!(
        out,
        "Imported {} tab{} as {} ({} KB).",
        r.sheets.len(),
        if r.sheets.len() == 1 { "" } else { "s" },
        r.path,
        r.bytes.div_ceil(1024)
    );
    if kept + frozen > 0 {
        let _ = writeln!(
            out,
            "{kept} formula{} kept and calculated here, {frozen} saved as the value the file held.",
            if kept == 1 { "" } else { "s" }
        );
    }
    if !r.frozen_by.is_empty() {
        let mut by: Vec<_> = r.frozen_by.iter().collect();
        by.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        let list: Vec<String> = by.iter().map(|(k, n)| format!("{k} ({n})")).collect();
        let _ = writeln!(out, "Saved as values because of: {}.", list.join(", "));
    }
    if r.volatile > 0 {
        let _ = writeln!(
            out,
            "{} formula{} use TODAY or NOW and were not compared with the file.",
            r.volatile,
            if r.volatile == 1 { "" } else { "s" }
        );
    }
    if r.unsaved > 0 {
        let _ = writeln!(
            out,
            "{} formula{} had no saved answer in the file (it was written by a program that does not calculate), so the answers are this note's own.",
            r.unsaved,
            if r.unsaved == 1 { "" } else { "s" }
        );
    }
    for s in &r.sheets {
        let mut line = format!(
            "  {}: {} rows x {} columns, {} kept, {} saved",
            s.name, s.rows, s.cols, s.kept, s.frozen
        );
        if s.differs_total > 0 {
            let _ = write!(
                line,
                "; {} differ from the file ({}{})",
                s.differs_total,
                s.differs.join(", "),
                if s.differs_total > s.differs.len() {
                    ", ..."
                } else {
                    ""
                }
            );
        }
        if s.text_as_number > 0 {
            let _ = write!(line, "; {} text cells read as numbers", s.text_as_number);
        }
        if s.renamed_headers > 0 {
            let _ = write!(line, "; {} header cells renamed", s.renamed_headers);
        }
        let _ = writeln!(out, "{line}");
    }
    if r.charts_found > 0 {
        let _ = writeln!(
            out,
            "{} of {} chart{} came across as charts over the cells{}.",
            r.charts_kept,
            r.charts_found,
            if r.charts_found == 1 { "" } else { "s" },
            if r.charts_kept < r.charts_found {
                "; the rest are left out"
            } else {
                ""
            }
        );
    }
    if !r.hidden_skipped.is_empty() {
        let _ = writeln!(
            out,
            "Hidden tabs left out: {}.",
            r.hidden_skipped.join(", ")
        );
    }
    out
}
