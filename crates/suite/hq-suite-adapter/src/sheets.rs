//! What an app draws for a `sheet` block: a bounded window of calculated cells, already formatted.
//!
//! The engine, the formats and the window live here once; the phone and the web only draw what this
//! says (plan section 12.3), so neither holds formula or format logic of its own.

use std::path::Path;

use crate::crossnote::{Source, source};
use crate::filter::{Condition, parse_where};
use anyhow::{Context, Result, bail};
use hq_suite_calc::{Value, Workbook, column_name};
use hq_suite_md::sheet::{ColType, escape_cell, split_row};
use hq_suite_md::{BlockType, Document, Op, Patch, RangeRef, TypedBlock, apply};
use hq_suite_store::{SuitePaths, fsx};
use serde::Serialize;

/// Rows and columns one view may hold, so a large sheet is read a window at a time.
pub const MAX_ROWS: u32 = 30;
pub const MAX_COLS: u32 = 10;
/// Most cells of a table the view reads.
const MAX_TABLE_ROWS: usize = 100_000;

#[derive(Debug, Clone, Serialize)]
pub struct Column {
    pub letter: String,
    /// The column's declared type (`text`, `int`, `ugx`, ...), or empty.
    pub kind: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct CellView {
    pub text: String,
    /// What is typed in the cell: the formula, or the value as written. What an editor shows.
    pub raw: String,
    /// The cell holds a formula.
    pub formula: bool,
    /// The cell is a number, so the app aligns it to the right.
    pub number: bool,
    /// The cell shows an error such as `#DIV/0!`.
    pub error: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SheetView {
    pub name: String,
    pub columns: Vec<Column>,
    pub rows: Vec<Vec<CellView>>,
    /// The window: first row and column shown (zero-based) and the sheet's whole size.
    pub row0: u32,
    pub col0: u32,
    pub row_count: u32,
    pub col_count: u32,
    /// A plain summary for readers that cannot draw a grid.
    pub text: String,
}

/// The rows of a markdown table body. The separator row (`|---|---|`) is dropped.
fn table_rows(body: &str) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    for line in body.lines() {
        let t = line.trim();
        if !t.starts_with('|') {
            continue;
        }
        let cells = split_row(t);
        let separator = cells
            .iter()
            .all(|c| !c.is_empty() && c.chars().all(|ch| matches!(ch, '-' | ':' | ' ')));
        if separator {
            continue;
        }
        out.push(cells);
        if out.len() >= MAX_TABLE_ROWS {
            break;
        }
    }
    out
}

/// `1234567` as `1,234,567`.
fn grouped(n: f64) -> String {
    // Half a shilling rounds up, as it does in Excel; `{:.0}` alone would round 4500.5 down.
    let digits = format!("{:.0}", n.abs().round());
    // What rounds to nothing has no sign: "0", never "-0".
    let neg = n < 0.0 && digits != "0";
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if neg { format!("-{out}") } else { out }
}

/// A spreadsheet serial (days since 1899-12-30) as `YYYY-MM-DD`, with the time when it has one.
/// `None` for a number that is not a plausible date (before 1900-03-01 or after the year 9999).
fn serial_date(n: f64) -> Option<String> {
    if !n.is_finite() || !(61.0..2_958_466.0).contains(&n) {
        return None;
    }
    let epoch = chrono::NaiveDate::from_ymd_opt(1899, 12, 30)?.and_hms_opt(0, 0, 0)?;
    let when = epoch + chrono::Duration::seconds((n * 86_400.0).round() as i64);
    Some(if n.fract() == 0.0 {
        when.format("%Y-%m-%d").to_string()
    } else {
        when.format("%Y-%m-%d %H:%M").to_string()
    })
}

/// A figure with at most one decimal, none when it is whole: 19.1, 40.
fn trim_zero(n: f64) -> String {
    let t = format!("{n:.1}");
    t.strip_suffix(".0").map_or(t.clone(), str::to_string)
}

/// `usd`, `eur`, `kes`: three letters that are not a column type of their own.
fn is_currency_code(kind: &str) -> bool {
    kind.len() == 3
        && kind.chars().all(|c| c.is_ascii_lowercase())
        && !matches!(kind, "int" | "num" | "pct" | "ugx")
}

/// Whether a typed cell is a code and not an amount, so it must be shown exactly as written: a
/// phone number (`0772...`, `+256...`), an account number longer than a spreadsheet counts, or
/// letters that happen to read as a number (`12E4`).
pub(crate) fn is_code(raw: &str) -> bool {
    let t = raw.trim();
    let digits = t.chars().filter(char::is_ascii_digit).count();
    let leading_zero = t.len() > 1 && t.starts_with('0') && !t.starts_with("0.");
    digits > 0
        && t.parse::<f64>().is_ok()
        && (leading_zero
            || t.starts_with('+')
            || digits > 15
            || t.contains(|c: char| c.is_ascii_alphabetic()))
}

/// Whether the cell is shown as it was typed: words by the column's own type, or a code in a
/// column nobody typed.
fn shown_as_typed(raw: &str, kind: &str) -> bool {
    !raw.trim_start().starts_with('=') && (kind == "text" || (kind.is_empty() && is_code(raw)))
}

fn show(value: &Value, kind: &str, print: bool) -> String {
    match (value, kind) {
        (Value::Num(n), "ugx") => format!("UGX {}", grouped(*n)),
        (Value::Num(n), "int") => grouped(*n),
        // A date a workbook import kept as its spreadsheet serial reads as a date again.
        (Value::Num(n), "date") => serial_date(*n).unwrap_or_else(|| value.to_string()),
        // The rest is for print only: on screen a cell shows its value, and the books ledger
        // reads that value back exactly.
        // A share is stored as a fraction (0.25) and read as a percentage.
        (Value::Num(n), "pct") if print => format!("{}%", trim_zero(*n * 100.0)),
        // Any other three-letter currency code: "USD 1,250.50".
        (Value::Num(n), k) if print && is_currency_code(k) => {
            let fraction = n.fract().abs() > 0.004;
            if fraction {
                let whole = grouped(n.trunc());
                let cents = (n.fract().abs() * 100.0).round() as u32;
                let sign = if *n < 0.0 && n.trunc() == 0.0 {
                    "-"
                } else {
                    ""
                };
                format!("{} {sign}{whole}.{cents:02}", k.to_uppercase())
            } else {
                format!("{} {}", k.to_uppercase(), grouped(*n))
            }
        }
        (v, _) => v.to_string(),
    }
}

/// Local date and time as days since 1970-01-01, the fraction being the time of day.
pub(crate) fn unix_days_now() -> f64 {
    let now = chrono::Local::now().naive_local();
    let epoch = chrono::NaiveDate::from_ymd_opt(1970, 1, 1)
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .unwrap_or_default();
    (now - epoch).num_seconds() as f64 / 86_400.0
}

/// Puts a cell in the engine. An amount typed the way people write it (`150,000`, `UGX 98,000`,
/// `15%`) counts as its number in a column of numbers, as it does in the Excel file, so a formula
/// that reads it works out.
pub(crate) fn set_typed(
    book: &mut Workbook,
    sheet: usize,
    (col, row): (u32, u32),
    text: &str,
    ty: Option<&ColType>,
) {
    match ty.and_then(|ty| amount_as_written(text, ty)) {
        Some(n) => book.set_value(sheet, col, row, Value::Num(n)),
        None => book.set(sheet, col, row, text),
    };
}

/// The number in a cell that is not already a plain one or a formula.
fn amount_as_written(text: &str, ty: &ColType) -> Option<f64> {
    let t = text.trim();
    if t.starts_with('=') || t.parse::<f64>().is_ok() {
        return None;
    }
    hq_suite_xlsx::typed_number(t, ty)
}

/// Every `sheet` block of a note as one workbook, so a formula can read another block by its name
/// (`=Prices!B2`). A block without a `name` is `Sheet1`, `Sheet2` and so on, in order.
pub(crate) struct NoteBook {
    pub(crate) book: Workbook,
    /// The table of each sheet block, in note order; its number here is its sheet number.
    /// What each sheet is called, no two the same.
    pub(crate) names: Vec<String>,
    pub(crate) tables: Vec<Vec<Vec<String>>>,
}

/// What a sheet is called, the `index`th of its note. One without a name is `Sheet1`, `Sheet2` and so
/// on, on screen, in formulas and in the exported file.
pub(crate) fn sheet_name(block: &TypedBlock, index: usize) -> String {
    let name = block.info.get("name");
    name.map_or_else(|| format!("Sheet{}", index + 1), str::to_string)
}

/// The names of a note's sheets, in order.
pub(crate) fn sheet_names(blocks: &[TypedBlock]) -> Vec<String> {
    let sheets = blocks.iter().filter(|b| b.ty == BlockType::Sheet);
    sheets.enumerate().map(|(i, b)| sheet_name(b, i)).collect()
}

impl NoteBook {
    pub(crate) fn new(blocks: &[TypedBlock]) -> NoteBook {
        let sheets: Vec<&TypedBlock> = blocks.iter().filter(|b| b.ty == BlockType::Sheet).collect();
        let mut names = sheet_names(blocks);
        let mut book = Workbook::new();
        // The engine reads no clock of its own; a note on screen gets today's date here so a
        // `TODAY()` in a calendar or a "days away" column works.
        book.set_clock(unix_days_now());
        for id in 0..names.len() {
            // Two blocks may carry one name. The second still needs a sheet of its own, or it and
            // every block after it would show another block's values. A formula reads the first.
            // The exported workbook numbers them the same way.
            let mut name = names[id].clone();
            // `None` is a full book, whose further sheets stay empty.
            for n in 2..=names.len() + 1 {
                if book.add_sheet(&name).is_none_or(|at| at == id) {
                    break;
                }
                name = format!("{} {n}", names[id]);
            }
            names[id] = name;
        }
        let tables: Vec<_> = sheets.iter().map(|b| table_rows(&b.body)).collect();
        for (id, table) in tables.iter().enumerate() {
            let types = sheets[id]
                .info
                .get("types")
                .and_then(|t| hq_suite_md::sheet::parse_types(t).ok())
                .unwrap_or_default();
            for (r, row) in table.iter().enumerate() {
                for (c, text) in row.iter().enumerate().filter(|(_, t)| !t.trim().is_empty()) {
                    // The header is words whatever its column holds.
                    let ty = types.get(c).filter(|_| r > 0);
                    set_typed(&mut book, id, (c as u32, r as u32), text, ty);
                }
            }
        }
        NoteBook {
            book,
            names,
            tables,
        }
    }
}

/// The `index`th `sheet` block of the note at `note`, calculated, from (`row0`, `col0`).
pub fn view(vault: &Path, note: &str, index: usize, row0: u32, col0: u32) -> Result<SheetView> {
    view_in(vault, note, index, row0, col0, false)
}

/// [`view`] with the cells written as a printed page reads them (percentages, other currencies).
pub(crate) fn view_for_print(
    vault: &Path,
    note: &str,
    index: usize,
    row0: u32,
    col0: u32,
) -> Result<SheetView> {
    view_in(vault, note, index, row0, col0, true)
}

fn view_in(
    vault: &Path,
    note: &str,
    index: usize,
    row0: u32,
    col0: u32,
    print: bool,
) -> Result<SheetView> {
    let paths = SuitePaths::new(vault);
    let text = std::fs::read_to_string(paths.resolve(note)?)
        .with_context(|| format!("{note} cannot be read"))?;
    let doc = Document::parse(&text);
    let blocks: Vec<TypedBlock> = doc.typed_blocks().filter_map(|(_, b)| b.ok()).collect();
    let note_book = NoteBook::new(&blocks);
    let Some(rows) = note_book.tables.get(index) else {
        bail!("that note has no sheet number {}", index + 1);
    };
    if rows.is_empty() {
        bail!("that sheet has no table");
    }
    let block = blocks
        .iter()
        .filter(|b| b.ty == BlockType::Sheet)
        .nth(index)
        .context("that sheet is not in the note")?;
    let (cols, count) = (
        rows.iter().map(Vec::len).max().unwrap_or(0) as u32,
        rows.len() as u32,
    );
    let kinds: Vec<String> = block
        .info
        .get("types")
        .unwrap_or_default()
        .split(',')
        .map(|s| s.trim().to_ascii_lowercase())
        .collect();
    let kind_of = |c: u32| kinds.get(c as usize).cloned().unwrap_or_default();
    let (r_end, c_end) = ((row0 + MAX_ROWS).min(count), (col0 + MAX_COLS).min(cols));
    let columns = (col0..c_end)
        .map(|c| Column {
            letter: column_name(c),
            kind: kind_of(c),
        })
        .collect();
    let window = (row0..r_end)
        .map(|r| {
            (col0..c_end)
                .map(|c| {
                    let raw = rows.get(r as usize).and_then(|row| row.get(c as usize));
                    let value = note_book.book.get(index, c, r);
                    let kind = kind_of(c);
                    let typed = raw.filter(|t| shown_as_typed(t, &kind));
                    // On screen an amount reads the way it was written.
                    let written = raw.filter(|t| {
                        !print
                            && r > 0
                            && ColType::parse(&kind)
                                .is_some_and(|ty| amount_as_written(t, &ty).is_some())
                    });
                    CellView {
                        text: typed
                            .or(written)
                            .map_or_else(|| show(&value, &kind, print), |t| t.trim().to_string()),
                        raw: raw.cloned().unwrap_or_default(),
                        formula: raw.is_some_and(|t| t.trim_start().starts_with('=')),
                        number: typed.is_none() && matches!(value, Value::Num(_)),
                        error: matches!(value, Value::Err(_)),
                    }
                })
                .collect()
        })
        .collect();
    let name = sheet_name(block, index);
    Ok(SheetView {
        text: format!("{name}: {count} rows, {cols} columns"),
        name,
        columns,
        rows: window,
        row0,
        col0,
        row_count: count,
        col_count: cols,
    })
}

/// Excel's last column is XFD, the 16,384th.
pub(crate) const MAX_EDIT_COLUMN: u32 = 16_384;
/// Longest text one cell may hold when edited from the phone.
pub(crate) const MAX_CELL_CHARS: usize = 2000;

/// The table lines of a sheet block's text: the lines that start with `|`, other than the rule
/// under the header, as indexes into `lines`.
fn table_line_indexes(lines: &[&str]) -> Vec<usize> {
    let is_rule = |l: &str| {
        let cells: Vec<&str> = l.trim().trim_matches('|').split('|').collect();
        cells
            .iter()
            .all(|c| !c.trim().is_empty() && c.trim().chars().all(|ch| matches!(ch, '-' | ':')))
    };
    lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.trim_start().starts_with('|') && !is_rule(l))
        .map(|(i, _)| i)
        .collect()
}

/// Sets one cell of the `index`th `sheet` block of the note to `text`. Only that cell's line of
/// the table changes; the rest of the note is written back as it was. Refused if the cell no
/// longer holds `expected` (someone else changed it), if `text` could break the table, or if the
/// cell is outside it.
pub fn edit_cell(
    vault: &Path,
    note: &str,
    index: usize,
    row: u32,
    col: u32,
    expected: &str,
    text: &str,
) -> Result<()> {
    let paths = SuitePaths::new(vault);
    let file = paths.resolve(note)?;
    let source =
        std::fs::read_to_string(&file).with_context(|| format!("{note} cannot be read"))?;
    let doc = Document::parse(&source);
    let patched = cell_patched(&doc, index, row, col, expected, text)?;
    fsx::atomic_write(&file, patched.render().as_bytes())?;
    Ok(())
}

/// The note with one cell of its `index`th `sheet` block set to `text`, nothing written. The checks
/// of [`edit_cell`] apply.
pub fn cell_patched(
    doc: &Document,
    index: usize,
    row: u32,
    col: u32,
    expected: &str,
    text: &str,
) -> Result<Document> {
    if text.chars().count() > MAX_CELL_CHARS {
        bail!("a cell holds at most {MAX_CELL_CHARS} characters");
    }
    if text.contains('|') || text.contains('\n') || text.contains('\r') {
        bail!("a cell cannot hold a | or a line break");
    }
    let (node, _) = doc
        .typed_blocks()
        .filter_map(|(i, b)| b.ok().map(|b| (i, b)))
        .filter(|(_, b)| b.ty == BlockType::Sheet)
        .nth(index)
        .with_context(|| format!("that note has no sheet number {}", index + 1))?;
    let block_src = doc
        .node(node)
        .context("that sheet is not in the note")?
        .src();
    let lines: Vec<&str> = block_src.split('\n').collect();
    let table = table_line_indexes(&lines);
    let line_no = *table
        .get(row as usize)
        .context("that row is not in the sheet")?;
    let line = lines[line_no];
    let mut cells = split_row(line);
    if col >= MAX_EDIT_COLUMN {
        bail!("that column is not in the sheet");
    }
    if cells.len() <= col as usize {
        cells.resize(col as usize + 1, String::new());
    }
    if cells[col as usize] != expected.trim() {
        bail!("that cell changed since it was shown; reload the sheet and try again");
    }
    cells[col as usize] = text.trim().to_string();
    let written: Vec<String> = cells.iter().map(|c| escape_cell(c)).collect();
    let rebuilt = format!("| {} |", written.join(" | "));
    let mut out: Vec<String> = lines.iter().map(|l| (*l).to_string()).collect();
    out[line_no] = rebuilt;
    let patch = Patch {
        base_revision: Some(doc.revision()),
        ops: vec![Op::Replace {
            at: doc.addr(node).context("that sheet is not in the note")?,
            markdown: out.join("\n"),
        }],
    };
    apply(doc, &patch).map_err(|e| anyhow::anyhow!("the note could not be changed: {e}"))
}

/// The column (one-based, in the sheet) each condition names, found in the range's first row.
fn resolve_columns(
    book: &hq_suite_calc::Workbook,
    sheet_id: usize,
    from: &RangeRef,
    header: u32,
    conditions: &[Condition],
) -> Result<Vec<u32>> {
    conditions
        .iter()
        .map(|cond| {
            (from.start.col..=from.end.col)
                .find(|c| {
                    book.get(sheet_id, c - 1, header)
                        .to_string()
                        .trim()
                        .to_lowercase()
                        == cond.column
                })
                .with_context(|| {
                    format!(
                        "no column called `{}` in the range's first row",
                        cond.column
                    )
                })
        })
        .collect()
}

/// What a request adds to a `tile` or `plot` block without writing the note: a dashboard's dropdown
/// choices, an extra `where`, another `group`. The browser used to work these out on its own; asking
/// the server instead keeps one engine, so the screen, the chat and the exported file agree.
#[derive(Debug, Clone, Default)]
pub struct Narrow {
    /// More conditions, joined with the block's own `where` by `and` (four in all).
    pub where_: Option<String>,
    /// Replaces the block's `group` (a plot only; a tile shows one number).
    pub group: Option<String>,
    /// Dropdown choices: (column, value) pairs, each keeping the rows whose column shows the value.
    /// The column is looked up in the sheet's own first row, and a name the sheet lacks is skipped.
    pub filters: Vec<(String, String)>,
}

/// Most header cells looked through to find a dropdown's column.
const MAX_FILTER_SCAN: u32 = 64;

/// The block's `where` and the request's, parsed together.
fn all_conditions(block: Option<&str>, extra: Option<&str>) -> Result<Vec<Condition>> {
    let mut out = Vec::new();
    for text in [block, extra].into_iter().flatten() {
        out.extend(parse_where(text)?);
    }
    if out.len() > 4 {
        bail!("a where holds at most 4 conditions");
    }
    Ok(out)
}

/// The columns (zero-based) the dropdown choices name, found in the sheet's first row, each with the
/// condition it sets. A column the sheet does not have is left out.
fn view_filters(
    book: &hq_suite_calc::Workbook,
    sheet_id: usize,
    filters: &[(String, String)],
) -> Vec<(u32, Condition)> {
    filters
        .iter()
        .filter_map(|(name, value)| {
            let want = name.trim().to_lowercase();
            (0..MAX_FILTER_SCAN)
                .find(|c| book.get(sheet_id, *c, 0).to_string().trim().to_lowercase() == want)
                .map(|c| (c, Condition::shows(name, value)))
        })
        .collect()
}

fn passes_filters(
    book: &hq_suite_calc::Workbook,
    sheet_id: usize,
    row: u32,
    filters: &[(u32, Condition)],
) -> bool {
    filters
        .iter()
        .all(|(c, cond)| cond.passes(&book.get(sheet_id, *c, row)))
}

/// Most labels a line or bar chart takes, and most slices a pie takes (the phone's own limits).
const MAX_PLOT_LABELS: usize = 50;
const MAX_SLICES: usize = 12;
const MAX_SERIES: usize = 6;
/// The `type=` values of a `plot` block, and of the chart JSON built from it. The first four are
/// what the phone and the web draw today (`docs/CHART_BLOCKS.md`).
pub const CHART_TYPES: [&str; 7] = ["bar", "line", "pie", "donut", "area", "stacked", "scatter"];

/// The `index`th `plot` block of the note as a chart in the format the phone and the web already
/// draw (`docs/CHART_BLOCKS.md`): the range's first row names the columns, `x` gives the labels
/// and `y` the values below it. Anything that would not draw is said plainly instead.
pub fn plot(vault: &Path, note: &str, index: usize) -> Result<String> {
    plot_narrowed(vault, note, index, &Narrow::default())
}

/// [`plot`] cut further by the request (see [`Narrow`]).
pub fn plot_narrowed(vault: &Path, note: &str, index: usize, narrow: &Narrow) -> Result<String> {
    let paths = SuitePaths::new(vault);
    let text = std::fs::read_to_string(paths.resolve(note)?)
        .with_context(|| format!("{note} cannot be read"))?;
    plot_with(Some(vault), &Document::parse(&text), note, index, narrow)
}

/// [`plot`] over a note already read, so a block can be tried before it is written. Without the
/// vault a range in another note is refused; [`plot_in`] takes it.
pub fn plot_of(doc: &Document, note: &str, index: usize) -> Result<String> {
    plot_in(None, doc, note, index)
}

/// [`plot_of`] that can read a range in another note of the vault.
pub fn plot_in(vault: Option<&Path>, doc: &Document, note: &str, index: usize) -> Result<String> {
    plot_with(vault, doc, note, index, &Narrow::default())
}

fn plot_with(
    vault: Option<&Path>,
    doc: &Document,
    note: &str,
    index: usize,
    narrow: &Narrow,
) -> Result<String> {
    let blocks: Vec<_> = doc.typed_blocks().filter_map(|(_, b)| b.ok()).collect();
    let Some(plot) = blocks.iter().filter(|b| b.ty == BlockType::Plot).nth(index) else {
        bail!("that note has no plot number {}", index + 1);
    };
    let kind = plot.info.get("type").unwrap_or_default();
    if !CHART_TYPES.contains(&kind) {
        bail!("`{kind}` is not a chart type: {}", CHART_TYPES.join(", "));
    }
    let from = RangeRef::parse(plot.info.get("from").unwrap_or_default())
        .map_err(|e| anyhow::anyhow!("from=: {e}"))?;
    let Source {
        book,
        sheet: sheet_id,
    } = source(vault, &blocks, note, &from, "a plot")?;
    let (x_name, y_name) = (
        plot.info.get("x").unwrap_or_default().trim().to_lowercase(),
        plot.info.get("y").unwrap_or_default().trim().to_lowercase(),
    );
    let header = from.start.row - 1;
    let column_of = |name: &str| {
        (from.start.col..=from.end.col).find(|c| {
            book.get(sheet_id, c - 1, header)
                .to_string()
                .trim()
                .to_lowercase()
                == name
        })
    };
    let x_col = column_of(&x_name)
        .with_context(|| format!("no column called `{x_name}` in the range's first row"))?;
    let y_col = column_of(&y_name)
        .with_context(|| format!("no column called `{y_name}` in the range's first row"))?;
    let conditions = all_conditions(plot.info.get("where"), narrow.where_.as_deref())?;
    let cond_cols = resolve_columns(&book, sheet_id, &from, header, &conditions)?;
    let chosen = view_filters(&book, sheet_id, &narrow.filters);
    let group_name = narrow
        .group
        .as_deref()
        .or(plot.info.get("group"))
        .map(|g| g.trim().to_lowercase());
    let group_col = match &group_name {
        Some(name) => Some(
            column_of(name)
                .with_context(|| format!("no column called `{name}` in the range's first row"))?,
        ),
        None => None,
    };
    if group_col.is_some() && matches!(kind, "pie" | "donut") {
        bail!("a {kind} chart takes no group; use a bar or line chart to compare groups");
    }
    let scatter = kind == "scatter";
    if scatter && group_col.is_some() {
        bail!("a scatter chart takes no group; it draws one series of points");
    }
    let mut rows: Vec<(String, String, f64)> = Vec::new();
    let mut x_values: Vec<f64> = Vec::new();
    for row in (from.start.row + 1)..=from.end.row {
        let passes = conditions
            .iter()
            .zip(&cond_cols)
            .all(|(cond, c)| cond.passes(&book.get(sheet_id, c - 1, row - 1)))
            && passes_filters(&book, sheet_id, row - 1, &chosen);
        if !passes {
            continue;
        }
        let Value::Num(v) = book.get(sheet_id, y_col - 1, row - 1) else {
            bail!("row {row} of `{y_name}` is not a number, so it cannot be drawn");
        };
        let group = group_col
            .map(|g| book.get(sheet_id, g - 1, row - 1).to_string())
            .unwrap_or_default();
        if scatter {
            let Value::Num(x) = book.get(sheet_id, x_col - 1, row - 1) else {
                bail!(
                    "row {row} of `{x_name}` is not a number, so a scatter chart cannot place it"
                );
            };
            x_values.push(x);
        }
        rows.push((book.get(sheet_id, x_col - 1, row - 1).to_string(), group, v));
    }
    // One series per group, over the labels in the order they first appear; a label a group lacks is 0.
    let mut labels: Vec<String> = Vec::new();
    let mut groups: Vec<String> = Vec::new();
    for (label, group, _) in &rows {
        if !labels.contains(label) {
            labels.push(label.clone());
        }
        if !groups.contains(group) {
            groups.push(group.clone());
        }
    }
    if group_col.is_some() && groups.len() > MAX_SERIES {
        bail!(
            "a chart draws at most {MAX_SERIES} groups; this range has {}",
            groups.len()
        );
    }
    let (labels, series_values): (Vec<String>, Vec<Vec<f64>>) = if group_col.is_some() {
        let values = groups
            .iter()
            .map(|g| {
                labels
                    .iter()
                    .map(|l| {
                        rows.iter()
                            .filter(|(rl, rg, _)| rl == l && rg == g)
                            .map(|(_, _, v)| v)
                            .sum()
                    })
                    .collect()
            })
            .collect();
        (labels, values)
    } else {
        (
            rows.iter().map(|(l, _, _)| l.clone()).collect(),
            vec![rows.iter().map(|(_, _, v)| *v).collect()],
        )
    };
    let limit = if matches!(kind, "pie" | "donut") {
        MAX_SLICES
    } else {
        MAX_PLOT_LABELS
    };
    if labels.is_empty() {
        if conditions.is_empty() && chosen.is_empty() {
            bail!("the range has no rows below its first row");
        }
        bail!("no rows pass the where and the filters");
    }
    if labels.len() > limit {
        bail!(
            "a {kind} chart draws at most {limit} rows; this range has {}",
            labels.len()
        );
    }
    let series: Vec<serde_json::Value> = if group_col.is_some() {
        groups
            .iter()
            .zip(&series_values)
            .map(|(g, v)| serde_json::json!({ "name": g, "values": v }))
            .collect()
    } else {
        vec![
            serde_json::json!({ "name": plot.info.get("y").unwrap_or_default(), "values": series_values[0] }),
        ]
    };
    let mut chart = serde_json::json!({
        "type": kind,
        "labels": labels,
        "series": series,
    });
    if let Some(title) = plot.info.get("title") {
        chart["title"] = title.into();
    }
    if scatter {
        // The points keep their own x; `labels` repeats them as text for a reader that only knows categories.
        chart["xValues"] = serde_json::json!(x_values);
    }
    if !matches!(kind, "pie" | "donut") {
        chart["xLabel"] = plot.info.get("x").unwrap_or_default().into();
        chart["yLabel"] = plot.info.get("y").unwrap_or_default().into();
    }
    Ok(chart.to_string())
}

#[derive(Debug, Clone, Serialize)]
pub struct TileView {
    pub label: String,
    /// The number, already formatted (`UGX 213,000`).
    pub text: String,
    /// How many numeric cells the function read.
    pub cells: u32,
}

/// The `index`th `tile` block of the note, computed over a range of a sheet in the same note.
/// The number (among the note's `sheet` blocks) of the sheet a range reads: the block it names, or
/// the first. Only a range in the note itself; `crossnote::source` reaches another note.
pub(crate) fn sheet_of_range(
    blocks: &[TypedBlock],
    note: &str,
    from: &RangeRef,
    what: &str,
) -> Result<usize> {
    let stem = note
        .rsplit('/')
        .next()
        .unwrap_or(note)
        .trim_end_matches(".md");
    if from.note.as_deref().is_some_and(|n| n != stem && n != note) {
        bail!("{what} reads a sheet in its own note for now");
    }
    let wanted = from.block.as_deref();
    blocks
        .iter()
        .filter(|b| b.ty == BlockType::Sheet)
        .position(|b| {
            wanted.is_none_or(|w| b.info.get("name") == Some(w) || b.info.get("id") == Some(w))
        })
        .with_context(|| format!("{what}'s sheet is not in this note"))
}

pub fn tile(vault: &Path, note: &str, index: usize) -> Result<TileView> {
    tile_narrowed(vault, note, index, &Narrow::default())
}

/// [`tile`] cut further by the request (see [`Narrow`]).
pub fn tile_narrowed(vault: &Path, note: &str, index: usize, narrow: &Narrow) -> Result<TileView> {
    let paths = SuitePaths::new(vault);
    let text = std::fs::read_to_string(paths.resolve(note)?)
        .with_context(|| format!("{note} cannot be read"))?;
    tile_with(Some(vault), &Document::parse(&text), note, index, narrow)
}

/// [`tile`] over a note already read, so a block can be tried before it is written. A range in
/// another note is read from `vault`; with `None` it is refused.
pub fn tile_in(vault: Option<&Path>, doc: &Document, note: &str, index: usize) -> Result<TileView> {
    tile_with(vault, doc, note, index, &Narrow::default())
}

fn tile_with(
    vault: Option<&Path>,
    doc: &Document,
    note: &str,
    index: usize,
    narrow: &Narrow,
) -> Result<TileView> {
    let blocks: Vec<_> = doc.typed_blocks().filter_map(|(_, b)| b.ok()).collect();
    let Some(tile) = blocks.iter().filter(|b| b.ty == BlockType::Tile).nth(index) else {
        bail!("that note has no tile number {}", index + 1);
    };
    let from = RangeRef::parse(tile.info.get("from").unwrap_or_default())
        .map_err(|e| anyhow::anyhow!("from=: {e}"))?;
    let Source {
        book,
        sheet: sheet_id,
    } = source(vault, &blocks, note, &from, "a tile")?;
    if tile.info.get("group").is_some() || narrow.group.is_some() {
        bail!("a tile shows one number; put group= on a plot to compare groups");
    }
    let conditions = all_conditions(tile.info.get("where"), narrow.where_.as_deref())?;
    let chosen = view_filters(&book, sheet_id, &narrow.filters);
    let mut numbers = Vec::new();
    if conditions.is_empty() {
        // Without a where the whole range is read, the sheet's header row never counted as data
        // once a dropdown has cut the rows.
        let first = if chosen.is_empty() {
            from.start.row
        } else {
            from.start.row.max(2)
        };
        for r in first..=from.end.row {
            if !passes_filters(&book, sheet_id, r - 1, &chosen) {
                continue;
            }
            for c in from.start.col..=from.end.col {
                if let Value::Num(n) = book.get(sheet_id, c - 1, r - 1) {
                    numbers.push(n);
                }
            }
        }
    } else {
        // With a where, the range's first row names the columns and the number comes from its last.
        let header = from.start.row - 1;
        let cols = resolve_columns(&book, sheet_id, &from, header, &conditions)?;
        for r in (from.start.row + 1)..=from.end.row {
            let passes = conditions
                .iter()
                .zip(&cols)
                .all(|(cond, c)| cond.passes(&book.get(sheet_id, c - 1, r - 1)))
                && passes_filters(&book, sheet_id, r - 1, &chosen);
            if passes && let Value::Num(n) = book.get(sheet_id, from.end.col - 1, r - 1) {
                numbers.push(n);
            }
        }
    }
    let function = tile.info.get("fn").unwrap_or("sum");
    let result = match function {
        "count" => numbers.len() as f64,
        _ if numbers.is_empty() => bail!("the range has no numbers"),
        "sum" => numbers.iter().sum(),
        "avg" => numbers.iter().sum::<f64>() / numbers.len() as f64,
        "min" => numbers.iter().copied().fold(f64::INFINITY, f64::min),
        "max" => numbers.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        "median" => {
            numbers.sort_by(f64::total_cmp);
            let mid = numbers.len() / 2;
            if numbers.len() % 2 == 1 {
                numbers[mid]
            } else {
                (numbers[mid - 1] + numbers[mid]) / 2.0
            }
        }
        other => bail!("`{other}` is not a tile function"),
    };
    let kind = tile.info.get("format").unwrap_or_default();
    Ok(TileView {
        label: tile.info.get("label").unwrap_or(function).to_string(),
        text: show(&Value::Num(result), kind, false),
        cells: numbers.len() as u32,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_is_told_from_an_amount() {
        for code in [
            "0772000001",
            "+256772000001",
            "12345678901234567",
            "12E4",
            " 007 ",
        ] {
            assert!(is_code(code), "{code}");
        }
        for amount in [
            "0",
            "0.5",
            "12",
            "-3",
            "1.10",
            "",
            "n/a",
            "2026-12-01",
            "Kitende",
        ] {
            assert!(!is_code(amount), "{amount}");
        }
        assert_eq!(grouped(-0.3), "0");
        assert_eq!(grouped(-1200.0), "-1,200");
    }

    #[test]
    fn a_share_reads_as_a_percentage_and_another_currency_keeps_its_cents() {
        assert_eq!(show(&Value::Num(0.4), "pct", true), "40%");
        assert_eq!(show(&Value::Num(0.19082), "pct", true), "19.1%");
        assert_eq!(show(&Value::Num(1250.5), "usd", true), "USD 1,250.50");
        assert_eq!(show(&Value::Num(1200.0), "eur", true), "EUR 1,200");
        assert_eq!(show(&Value::Num(-0.5), "usd", true), "USD -0.50");
        assert_eq!(show(&Value::Num(12.0), "num", true), "12");
    }

    const NOTE: &str = "# Stock\n\n```sheet name=\"Stock\" types=\"text,int,ugx,ugx\"\n| item  | qty | price | total  |\n|-------|-----|-------|--------|\n| Sugar | 40  | 4200  | =B2*C2 |\n| Salt  | 25  | 1800  | =B3*C3 |\n| Total |     |       | =SUM(D2:D3) |\n```\n\nSome text.\n";

    #[test]
    fn an_escaped_pipe_or_backslash_stays_inside_its_cell_when_read_and_edited() {
        let note = "```sheet\n| name | qty |\n|---|---|\n| a \\| b \\\\ c | 1 |\n```\n";
        let doc = Document::parse(note);
        let patched = cell_patched(&doc, 0, 1, 1, "1", "2").unwrap().render();
        assert!(patched.contains("| a \\| b \\\\ c | 2 |"), "{patched}");
        let block = doc.typed_blocks().find_map(|(_, b)| b.ok()).unwrap();
        assert_eq!(table_rows(&block.body)[1], ["a | b \\ c", "1"]);
    }

    fn vault_with(note: &str) -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("Notebooks")).unwrap();
        std::fs::write(d.path().join("Notebooks/stock.md"), note).unwrap();
        d
    }

    #[test]
    fn the_plan_example_is_calculated_and_formatted_by_column_type() {
        let d = vault_with(NOTE);
        let v = view(d.path(), "Notebooks/stock.md", 0, 0, 0).unwrap();
        assert_eq!(v.name, "Stock");
        assert_eq!((v.row_count, v.col_count), (4, 4));
        let cell = |r: usize, c: usize| &v.rows[r][c];
        assert_eq!(cell(0, 0).text, "item");
        assert_eq!(cell(1, 3).text, "UGX 168,000");
        assert!(cell(1, 3).formula && cell(1, 3).number);
        assert_eq!(cell(2, 3).text, "UGX 45,000");
        assert_eq!(cell(3, 3).text, "UGX 213,000");
        assert_eq!(cell(1, 1).text, "40");
        assert!(!cell(1, 0).number);
        assert_eq!(v.columns[3].letter, "D");
        assert_eq!(v.columns[3].kind, "ugx");
    }

    #[test]
    fn a_large_sheet_is_read_a_window_at_a_time() {
        let mut t = String::from("```sheet name=big\n| a | b |\n|---|---|\n");
        for i in 0..200 {
            t.push_str(&format!("| {i} | =A{}*2 |\n", i + 2));
        }
        t.push_str("```\n");
        let d = vault_with(&t);
        let first = view(d.path(), "Notebooks/stock.md", 0, 0, 0).unwrap();
        assert_eq!(first.rows.len(), MAX_ROWS as usize);
        assert_eq!(first.row_count, 201);
        let later = view(d.path(), "Notebooks/stock.md", 0, 100, 0).unwrap();
        assert_eq!(later.rows[0][0].text, "99");
        assert_eq!(later.rows[0][1].text, "198");
        let end = view(d.path(), "Notebooks/stock.md", 0, 190, 0).unwrap();
        assert_eq!(end.rows.len(), 11);
    }

    #[test]
    fn a_tile_computes_one_number_from_a_range_and_formats_it() {
        let note = format!(
            "{NOTE}\n```tile from=\"[[stock]]!D2:D3\" fn=sum label=\"Stock value\" format=ugx\n```\n\n```tile from=\"D2:D3\" fn=avg\n```\n\n```tile from=\"B2:B3\" fn=max label=Largest\n```\n"
        );
        let d = vault_with(&note);
        let t0 = tile(d.path(), "Notebooks/stock.md", 0).unwrap();
        assert_eq!(
            (t0.label.as_str(), t0.text.as_str(), t0.cells),
            ("Stock value", "UGX 213,000", 2)
        );
        assert_eq!(
            tile(d.path(), "Notebooks/stock.md", 1).unwrap().text,
            "106500"
        );
        assert_eq!(tile(d.path(), "Notebooks/stock.md", 2).unwrap().text, "40");
        assert!(tile(d.path(), "Notebooks/stock.md", 3).is_err());
    }

    #[test]
    fn sheet_blocks_of_one_note_read_each_other_by_name() {
        let note = "```sheet name=Prices\n| item | price |\n|---|---|\n| Sugar | 4200 |\n| Salt | 1800 |\n```\n\n```sheet name=\"Stock take\" types=\"text,int,ugx\"\n| item | qty | value |\n|---|---|---|\n| Sugar | 40 | =B2*Prices!B2 |\n| Salt | 25 | =B3*prices!B3 |\n```\n\n```sheet\n| x |\n|---|\n| =SUM('Stock take'!C2:C3) |\n```\n\n```tile from=\"[[stock]]!C2:C3\" fn=sum label=Value\n```\n";
        let d = vault_with(note);
        let second = view(d.path(), "Notebooks/stock.md", 1, 0, 0).unwrap();
        assert_eq!(second.rows[1][2].text, "UGX 168,000");
        assert_eq!(second.rows[2][2].text, "UGX 45,000");
        let third = view(d.path(), "Notebooks/stock.md", 2, 0, 0).unwrap();
        assert_eq!(
            third.rows[1][0].text, "213000",
            "an unnamed block is Sheet3 and can read the others"
        );
        assert!(
            tile(d.path(), "Notebooks/stock.md", 0).is_err(),
            "a tile over a range with no numbers in the first sheet says so"
        );
    }

    #[test]
    fn an_amount_written_with_commas_a_currency_or_a_percent_sign_works_in_a_formula() {
        let note = "```sheet name=S types=\"text,int,ugx,pct,ugx\"\n| item | qty | 2,000 | off | value |\n|---|---|---|---|---|\n| Sugar | 1,200 | UGX 4,200 | 10% | =B2*C2*(1-D2) |\n| Salt | 2 | 1,000 | | =B3*C3 |\n| Note | about 5 | | | =SUM(E2:E3) |\n```\n";
        let d = vault_with(note);
        let v = view(d.path(), "Notebooks/stock.md", 0, 0, 0).unwrap();
        assert_eq!(v.rows[1][4].text, "UGX 4,536,000");
        assert_eq!(v.rows[2][4].text, "UGX 2,000");
        assert_eq!(v.rows[3][4].text, "UGX 4,538,000");
        // On screen the cells themselves read as they were written.
        let written: Vec<&str> = (1..4).map(|c| v.rows[1][c].text.as_str()).collect();
        assert_eq!(written, ["1,200", "UGX 4,200", "10%"]);
        assert!(v.rows[1][1].number, "it sits on the right like a number");
        assert_eq!(v.rows[0][2].text, "2,000", "a header is words");
        assert!(!v.rows[3][1].number, "words are not an amount");
    }

    #[test]
    fn two_sheets_with_one_name_each_keep_their_own_values() {
        let block = |n: u32| {
            format!(
                "```sheet name=Stock types=\"int,int\"\n| a | b |\n|---|---|\n| {n} | =A2*2 |\n```\n\n"
            )
        };
        let d = vault_with(&(block(1) + &block(20) + &block(300)));
        for (i, wanted) in ["2", "40", "600"].into_iter().enumerate() {
            let v = view(d.path(), "Notebooks/stock.md", i, 0, 0).unwrap();
            assert_eq!(v.rows[1][1].text, wanted);
        }
    }

    #[test]
    fn editing_a_cell_changes_only_that_cell_and_is_refused_when_it_went_stale() {
        let d = vault_with(NOTE);
        let file = d.path().join("Notebooks/stock.md");
        let before = std::fs::read_to_string(&file).unwrap();
        edit_cell(d.path(), "Notebooks/stock.md", 0, 1, 1, "40", "50").unwrap();
        let after = std::fs::read_to_string(&file).unwrap();
        assert_eq!(
            after,
            before.replace(
                "| Sugar | 40  | 4200  | =B2*C2 |",
                "| Sugar | 50 | 4200 | =B2*C2 |"
            ),
            "one line changed, the rest of the note is byte for byte"
        );
        let v = view(d.path(), "Notebooks/stock.md", 0, 0, 0).unwrap();
        assert_eq!(
            v.rows[1][3].text, "UGX 210,000",
            "the total follows the new quantity"
        );
        assert_eq!(v.rows[1][1].raw, "50");
        assert_eq!(v.rows[1][3].raw, "=B2*C2");
        assert!(
            edit_cell(d.path(), "Notebooks/stock.md", 0, 1, 1, "40", "60").is_err(),
            "stale"
        );
        edit_cell(
            d.path(),
            "Notebooks/stock.md",
            0,
            2,
            3,
            "=B3*C3",
            "=B3*C3*2",
        )
        .unwrap();
        let v2 = view(d.path(), "Notebooks/stock.md", 0, 0, 0).unwrap();
        assert_eq!(v2.rows[2][3].text, "UGX 90,000");
    }

    #[test]
    fn an_edit_that_could_break_the_table_or_leave_it_is_refused() {
        let d = vault_with(NOTE);
        let file = d.path().join("Notebooks/stock.md");
        let before = std::fs::read_to_string(&file).unwrap();
        for bad in ["a | b", "two\nlines", &"x".repeat(MAX_CELL_CHARS + 1)] {
            assert!(edit_cell(d.path(), "Notebooks/stock.md", 0, 1, 0, "Sugar", bad).is_err());
        }
        assert!(edit_cell(d.path(), "Notebooks/stock.md", 0, 99, 0, "", "x").is_err());
        assert!(edit_cell(d.path(), "Notebooks/stock.md", 5, 1, 0, "Sugar", "x").is_err());
        assert!(edit_cell(d.path(), "../etc/passwd", 0, 1, 0, "", "x").is_err());
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            before,
            "nothing was written"
        );
    }

    #[test]
    fn a_plot_becomes_the_chart_spec_the_apps_already_draw() {
        let note = format!(
            "{NOTE}\n```plot type=bar from=\"[[stock]]!A1:D3\" x=item y=total title=\"Stock value\"\n```\n\n```plot type=pie from=\"A1:D3\" x=item y=qty\n```\n\n```plot type=line from=\"A1:D3\" x=item y=missing\n```\n\n```plot type=bar from=\"A1:D4\" x=item y=item\n```\n"
        );
        let d = vault_with(&note);
        let bar: serde_json::Value =
            serde_json::from_str(&plot(d.path(), "Notebooks/stock.md", 0).unwrap()).unwrap();
        assert_eq!(bar["type"], "bar");
        assert_eq!(bar["title"], "Stock value");
        assert_eq!(bar["labels"], serde_json::json!(["Sugar", "Salt"]));
        assert_eq!(
            bar["series"][0]["values"],
            serde_json::json!([168000.0, 45000.0]),
            "values are the calculated totals"
        );
        assert_eq!(bar["xLabel"], "item");
        let pie: serde_json::Value =
            serde_json::from_str(&plot(d.path(), "Notebooks/stock.md", 1).unwrap()).unwrap();
        assert_eq!(pie["series"][0]["values"], serde_json::json!([40.0, 25.0]));
        assert!(pie.get("xLabel").is_none(), "a pie has no axes");
        assert!(
            plot(d.path(), "Notebooks/stock.md", 2)
                .unwrap_err()
                .to_string()
                .contains("no column called `missing`")
        );
        assert!(
            plot(d.path(), "Notebooks/stock.md", 3)
                .unwrap_err()
                .to_string()
                .contains("not a number")
        );
        assert!(plot(d.path(), "Notebooks/stock.md", 4).is_err());
    }

    const SALES: &str = "```sheet name=Sales\n| region | month | amount |\n|---|---|---|\n| North | Jan | 100 |\n| South | Jan | 50 |\n| North | Feb | 120 |\n| South | Feb | 70 |\n| East | Feb | 30 |\n```\n\n";

    fn spec(note: &str, plot_index: usize) -> serde_json::Value {
        let d = vault_with(&format!("{SALES}{note}"));
        serde_json::from_str(&plot(d.path(), "Notebooks/stock.md", plot_index).unwrap()).unwrap()
    }

    #[test]
    fn a_tile_with_a_where_adds_only_the_rows_that_match() {
        let note = format!(
            "{SALES}```tile from=\"A1:C6\" fn=sum where=\"region=north\"\n```\n\n```tile from=\"A1:C6\" fn=avg where=\"amount>=70 and month=Feb\"\n```\n\n```tile from=\"A1:C6\" fn=count where=\"region=nowhere\"\n```\n\n```tile from=\"A1:C6\" fn=sum where=\"nope=1\"\n```\n\n```tile from=\"A1:C6\" fn=sum group=region\n```\n"
        );
        let d = vault_with(&note);
        let t = |i| tile(d.path(), "Notebooks/stock.md", i);
        assert_eq!(t(0).unwrap().text, "220");
        assert_eq!(
            t(1).unwrap().text,
            "95",
            "120 and 70 are the Feb rows of 70 or more"
        );
        assert_eq!(t(2).unwrap().text, "0");
        assert!(
            t(3).unwrap_err()
                .to_string()
                .contains("no column called `nope`")
        );
        assert!(t(4).unwrap_err().to_string().contains("one number"));
    }

    #[test]
    fn a_plot_with_a_group_has_one_series_per_group_and_a_where_filters_rows() {
        let grouped = spec(
            "```plot type=bar from=\"A1:C6\" x=month y=amount group=region\n```\n",
            0,
        );
        assert_eq!(grouped["labels"], serde_json::json!(["Jan", "Feb"]));
        let series = grouped["series"].as_array().unwrap();
        assert_eq!(series.len(), 3);
        assert_eq!(series[0]["name"], "North");
        assert_eq!(series[0]["values"], serde_json::json!([100.0, 120.0]));
        assert_eq!(series[1]["values"], serde_json::json!([50.0, 70.0]));
        assert_eq!(
            series[2]["values"],
            serde_json::json!([0.0, 30.0]),
            "a month a group lacks is 0"
        );
        let filtered = spec(
            "```plot type=line from=\"A1:C6\" x=month y=amount where=\"region!=south\" group=region\n```\n",
            0,
        );
        assert_eq!(filtered["series"].as_array().unwrap().len(), 2);
        let plain = spec(
            "```plot type=pie from=\"A1:C6\" x=region y=amount where=\"month=Feb\"\n```\n",
            0,
        );
        assert_eq!(
            plain["labels"],
            serde_json::json!(["North", "South", "East"])
        );
    }

    #[test]
    fn a_plot_that_cannot_group_or_filter_says_why() {
        let d = vault_with(&format!(
            "{SALES}```plot type=pie from=\"A1:C6\" x=region y=amount group=month\n```\n\n```plot type=bar from=\"A1:C6\" x=month y=amount where=\"amount>\"\n```\n\n```plot type=bar from=\"A1:C6\" x=month y=amount group=ghost\n```\n\n```plot type=bar from=\"A1:C6\" x=month y=amount where=\"region=none\"\n```\n"
        ));
        let say = |i| {
            plot(d.path(), "Notebooks/stock.md", i)
                .unwrap_err()
                .to_string()
        };
        assert!(say(0).contains("takes no group"));
        assert!(say(1).contains("needs a column on the left"));
        assert!(say(2).contains("no column called `ghost`"));
        assert!(say(3).contains("no rows"), "{}", say(3));
    }

    #[test]
    fn errors_and_missing_blocks_are_said_plainly() {
        let d = vault_with("```sheet\n| a |\n|---|\n| =1/0 |\n```\n");
        let v = view(d.path(), "Notebooks/stock.md", 0, 0, 0).unwrap();
        assert!(v.rows[1][0].error);
        assert_eq!(v.rows[1][0].text, "#DIV/0!");
        assert!(view(d.path(), "Notebooks/stock.md", 1, 0, 0).is_err());
        assert!(view(d.path(), "Notebooks/none.md", 0, 0, 0).is_err());
        assert!(view(d.path(), "../etc/passwd", 0, 0, 0).is_err());
        assert_eq!(grouped(-1234567.4), "-1,234,567");
        assert_eq!(grouped(999.0), "999");
    }

    const REGIONS: &str = "# Sales\n\n```sheet name=\"Sales\" types=\"text,text,int,ugx\"\n| region | item  | qty | gross |\n|--------|-------|-----|-------|\n| North  | Sugar | 10  | =ROUND(C2*1050.4,0) |\n| North  | Salt  | 5   | =IF(C3>3,C3*100,0) |\n| South  | Sugar | 20  | =ROUND(C4*1050.4,0) |\n| South  | Salt  | 1   | =IF(C5>3,C5*100,0) |\n```\n\n```tile from=\"D2:D5\" fn=sum label=Gross format=ugx\n```\n\n```tile from=\"A1:D5\" fn=sum where=\"region=North\"\n```\n\n```plot type=bar from=\"A1:D5\" x=item y=gross\n```\n";

    fn narrow(filters: &[(&str, &str)]) -> Narrow {
        Narrow {
            filters: filters
                .iter()
                .map(|(c, v)| ((*c).to_string(), (*v).to_string()))
                .collect(),
            ..Narrow::default()
        }
    }

    #[test]
    fn a_dropdown_choice_narrows_a_tile_with_the_engines_own_numbers() {
        let d = vault_with(REGIONS);
        let note = "Notebooks/stock.md";
        // The formulas use ROUND and IF, which the browser's small calculator cannot work out.
        let all = tile_narrowed(d.path(), note, 0, &narrow(&[])).unwrap();
        assert_eq!(all.text, "UGX 32,012");
        let north = tile_narrowed(d.path(), note, 0, &narrow(&[("Region", "north")])).unwrap();
        assert_eq!(north.text, "UGX 11,004");
        assert_eq!(north.cells, 2);
        // The same cut written into the block gives the same number, so the page and the export agree.
        let written = tile(d.path(), note, 1).unwrap();
        assert_eq!(written.text, "11004");
        // A column the sheet lacks is skipped, as the browser always did.
        let skipped = tile_narrowed(d.path(), note, 0, &narrow(&[("colour", "red")])).unwrap();
        assert_eq!(skipped.text, all.text);
        // A dropdown stacks on the block's own where.
        let both = tile_narrowed(d.path(), note, 1, &narrow(&[("item", "Salt")])).unwrap();
        assert_eq!(both.text, "500");
        assert!(tile_narrowed(d.path(), note, 0, &narrow(&[("item", "Rice")])).is_err());
    }

    #[test]
    fn a_request_can_add_a_where_and_a_group() {
        let d = vault_with(REGIONS);
        let note = "Notebooks/stock.md";
        let extra = Narrow {
            where_: Some("qty>5".into()),
            ..Narrow::default()
        };
        // The block's own where (region=North) and the request's (qty>5) both hold: one row (Sugar).
        assert_eq!(
            tile_narrowed(d.path(), note, 1, &extra).unwrap().text,
            "10504"
        );
        // A where names columns in the range's first row, which D2:D5 does not hold.
        assert!(tile_narrowed(d.path(), note, 0, &extra).is_err());
        let over_four = Narrow {
            where_: Some("qty>1 and qty>2 and qty>3 and qty>4".into()),
            ..Narrow::default()
        };
        assert!(
            tile_narrowed(d.path(), note, 1, &over_four).is_err(),
            "the block's condition and four more are five"
        );
        let grouped = Narrow {
            group: Some("region".into()),
            ..Narrow::default()
        };
        let chart: serde_json::Value =
            serde_json::from_str(&plot_narrowed(d.path(), note, 0, &grouped).unwrap()).unwrap();
        let series = chart["series"].as_array().unwrap();
        assert_eq!(series.len(), 2);
        assert_eq!(series[0]["name"], "North");
        assert_eq!(series[0]["values"], serde_json::json!([10504.0, 500.0]));
        assert_eq!(series[1]["values"], serde_json::json!([21008.0, 0.0]));
        assert!(tile_narrowed(d.path(), note, 0, &grouped).is_err());
    }

    #[test]
    fn a_dropdown_choice_narrows_a_plot() {
        let d = vault_with(REGIONS);
        let chart: serde_json::Value = serde_json::from_str(
            &plot_narrowed(
                d.path(),
                "Notebooks/stock.md",
                0,
                &narrow(&[("region", "South")]),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(chart["labels"], serde_json::json!(["Sugar", "Salt"]));
        assert_eq!(
            chart["series"][0]["values"],
            serde_json::json!([21008.0, 0.0])
        );
        let none = plot_narrowed(
            d.path(),
            "Notebooks/stock.md",
            0,
            &narrow(&[("item", "Rice")]),
        );
        assert!(none.unwrap_err().to_string().contains("no rows pass"));
    }
}
