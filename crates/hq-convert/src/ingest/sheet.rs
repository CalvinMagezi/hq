//! Spreadsheets (`.xlsx`, `.xls`, `.ods`) to Markdown tables, one per visible sheet.
//!
//! Values come from `calamine` for Excel files and from the shown text for
//! OpenDocument files. Dates come out as dates, not serial numbers, and number
//! formats are applied: a stored 0.097 under a `0.0%` format reads "9.7%".
//! Excel's old binary `.xls` has no readable format table here, so its numbers
//! are shown as stored unless LibreOffice re-saves the file first.

use std::collections::{BTreeMap, HashSet};
use std::io::Cursor;

use calamine::{
    Data, DataRef, ExcelDateTime, Reader, SheetVisible, Sheets, Xls, XlsOptions, XlsxError,
    open_workbook_auto_from_rs,
};
use chrono::Timelike;

use super::ir::{Block, Inline, Parsed, Table};
use super::numfmt;
use super::package::{Limits, Package};
use super::report::{LossKind, Losses};
use super::sniff::Kind;
use super::xlsx_formats::{self, CellFormat, CellFormats};
use crate::types::ConvertError;

const MAX_COLUMNS: usize = 100;

/// One visible sheet as rows of cell text.
pub struct Sheet {
    pub name: String,
    pub rows: Vec<Vec<String>>,
    /// Rows with something in them after these.
    pub more: usize,
}

/// A workbook's visible sheets and how many hidden ones were left out.
#[derive(Default)]
pub struct Book {
    pub sheets: Vec<Sheet>,
    pub hidden: usize,
}

pub fn read(
    bytes: &[u8],
    kind: Kind,
    max_rows: usize,
    limits: &Limits,
) -> Result<Parsed, ConvertError> {
    let mut losses = Losses::default();
    // A title above the table and its header come on top of the data rows.
    let keep = max_rows.saturating_add(2);
    let book = match kind {
        Kind::Ods => {
            let mut pkg = Package::open(bytes, limits)?;
            pkg.check_sizes()?;
            super::ods::read(&mut pkg)?
        }
        Kind::Xlsx => {
            let mut pkg = Package::open(bytes, limits)?;
            pkg.check_sizes()?;
            super::xlsx_features::scan(&mut pkg, &mut losses);
            let formats = xlsx_formats::read(&mut pkg);
            read_xlsx(bytes, &formats, keep)?
        }
        _ => {
            losses.note(
                LossKind::NumberFormatsNotApplied,
                "old .xls file: percentages, currency and thousands separators show as plain numbers (LibreOffice, when installed, re-saves the file so they are kept)",
            );
            if !super::xls_guard::is_whole(bytes) {
                return Err(ConvertError::InboundFailed(
                    "this .xls file is damaged: a list inside it is cut short".into(),
                ));
            }
            read_xls(bytes, keep)?
        }
    };
    assemble(book, max_rows, losses)
}

/// Most cells an old `.xls` may spread over, counting the empty ones between: a little more than one
/// full sheet. The reader lays every sheet out in full when it opens the file.
const MAX_XLS_CELLS: usize = 20_000_000;

fn read_xls(bytes: &[u8], keep: usize) -> Result<Book, ConvertError> {
    let mut options = XlsOptions::default();
    options.max_cells = MAX_XLS_CELLS;
    let mut wb = Xls::new_with_options(Cursor::new(bytes), options).map_err(cannot_open)?;
    let sheets = wb.sheets_metadata().to_vec();
    book_of(&sheets, |name| {
        let range = wb.worksheet_range(name).map_err(cannot_read(name))?;
        let (top, left) = range.start().unwrap_or((0, 0));
        let mut rows = Rows::new(keep);
        for (r, c, d) in range.used_cells() {
            rows.add(top + r as u32, left + c as u32, || cell_text(d, None));
        }
        Ok(rows)
    })
}

fn read_xlsx(bytes: &[u8], formats: &CellFormats, keep: usize) -> Result<Book, ConvertError> {
    // Cells are read one by one: a stray value far from the rest would make a full grid huge.
    macro_rules! rows_of {
        ($cells:expr, $name:expr) => {{
            let mut cells = $cells;
            let mut rows = Rows::new(keep);
            while let Some(cell) = cells.next_cell().map_err(cannot_read($name))? {
                if matches!(cell.get_value(), DataRef::Empty) {
                    continue;
                }
                let (r, c) = cell.get_position();
                rows.add(r, c, || {
                    cell_text(&cell.get_value().clone().into(), formats.get($name, r, c))
                });
            }
            Ok(rows)
        }};
    }
    match open_workbook_auto_from_rs(Cursor::new(bytes)).map_err(cannot_open)? {
        Sheets::Xlsx(mut wb) => {
            let sheets = wb.sheets_metadata().to_vec();
            book_of(&sheets, |name| match wb.worksheet_cells_reader(name) {
                Ok(cells) => rows_of!(cells, name),
                // A sheet that is only a chart.
                Err(XlsxError::NotAWorksheet(_)) => Ok(Rows::new(keep)),
                Err(e) => Err(cannot_read(name)(e)),
            })
        }
        Sheets::Xlsb(mut wb) => {
            let sheets = wb.sheets_metadata().to_vec();
            book_of(&sheets, |name| {
                rows_of!(
                    wb.worksheet_cells_reader(name).map_err(cannot_read(name))?,
                    name
                )
            })
        }
        _ => Err(cannot_open("it is not an Excel workbook")),
    }
}

fn cannot_open(why: impl std::fmt::Display) -> ConvertError {
    ConvertError::InboundFailed(format!("cannot open spreadsheet: {why}"))
}

fn cannot_read<E: std::fmt::Display>(sheet: &str) -> impl Fn(E) -> ConvertError {
    move |e| ConvertError::InboundFailed(format!("cannot read sheet {sheet}: {e}"))
}

fn book_of(
    sheets: &[calamine::Sheet],
    mut read: impl FnMut(&str) -> Result<Rows, ConvertError>,
) -> Result<Book, ConvertError> {
    let mut book = Book::default();
    for sheet in sheets {
        if sheet.visible == SheetVisible::Visible {
            book.sheets.push(read(&sheet.name)?.into_sheet(&sheet.name));
        } else {
            book.hidden += 1;
        }
    }
    Ok(book)
}

/// Collects a sheet's cells, in any order, into the first rows that hold something.
struct Rows {
    /// Most rows kept; the ones after them are only counted.
    keep: usize,
    rows: BTreeMap<u32, BTreeMap<u32, String>>,
    /// Every row that holds something.
    seen: HashSet<u32>,
    /// The first column that holds a value, blank text included.
    left: u32,
}

impl Rows {
    fn new(keep: usize) -> Self {
        Self {
            keep,
            rows: BTreeMap::new(),
            seen: HashSet::new(),
            left: u32::MAX,
        }
    }

    fn add(&mut self, row: u32, col: u32, text: impl FnOnce() -> String) {
        self.left = self.left.min(col);
        let past = self.rows.len() >= self.keep
            && self
                .rows
                .last_key_value()
                .is_none_or(|(last, _)| row > *last);
        if past && self.seen.contains(&row) {
            return;
        }
        let text = text();
        if text.is_empty() {
            return;
        }
        self.seen.insert(row);
        if past {
            return;
        }
        self.rows.entry(row).or_default().insert(col, text);
        if self.rows.len() > self.keep {
            self.rows.pop_last();
        }
    }

    fn into_sheet(self, name: &str) -> Sheet {
        let more = self.seen.len() - self.rows.len();
        let rows = self
            .rows
            .into_values()
            .map(|cells| {
                let mut row = Vec::new();
                for (col, text) in cells {
                    let at = (col - self.left) as usize;
                    // One past the most shown, so that the cut is reported.
                    if at > MAX_COLUMNS {
                        row.resize(MAX_COLUMNS + 1, String::new());
                        row[MAX_COLUMNS] = text;
                        break;
                    }
                    row.resize(at, String::new());
                    row.push(text);
                }
                row
            })
            .collect();
        Sheet {
            name: name.to_string(),
            rows,
            more,
        }
    }
}

/// The sheets as Markdown blocks: a heading per sheet when there is more than one,
/// a lone title cell above a table as bold text, and long sheets cut and counted.
fn assemble(book: Book, max_rows: usize, mut losses: Losses) -> Result<Parsed, ConvertError> {
    losses.hit_n(LossKind::HiddenContentSkipped, book.hidden);
    let visible = book.sheets.len();
    let mut blocks: Vec<Block> = Vec::new();
    for Sheet {
        name,
        mut rows,
        more,
    } in book.sheets
    {
        trim_empty(&mut rows);
        if rows.is_empty() {
            continue;
        }
        if visible > 1 || !generic_name(&name) {
            blocks.push(Block::Heading(2, vec![Inline::text(name.clone())]));
        }
        // A lone cell above the table is a title, not a header.
        if rows.len() > 2 && non_empty(&rows[0]) == 1 && non_empty(&rows[1]) >= 2 {
            let title = rows
                .remove(0)
                .into_iter()
                .find(|c| !c.is_empty())
                .unwrap_or_default();
            blocks.push(Block::Para(vec![Inline::Run(super::ir::Run {
                text: title,
                bold: true,
                ..Default::default()
            })]));
        }
        let total = rows.len() + more;
        if total > max_rows + 1 {
            rows.truncate(max_rows + 1);
            losses.note(
                LossKind::Truncated,
                format!(
                    "sheet {name}: showing the first {max_rows} of {} data rows",
                    total - 1
                ),
            );
        }
        if rows.iter().map(Vec::len).max().unwrap_or(0) > MAX_COLUMNS {
            for r in &mut rows {
                r.truncate(MAX_COLUMNS);
            }
            losses.note(
                LossKind::Truncated,
                format!("sheet {name}: showing the first {MAX_COLUMNS} columns"),
            );
        }
        blocks.push(Block::Table(Table {
            rows: rows
                .into_iter()
                .map(|r| r.into_iter().map(|c| text_cell(&c)).collect())
                .collect(),
        }));
    }
    if blocks.is_empty() {
        return Err(ConvertError::InboundFailed(
            "no data found in any sheet".into(),
        ));
    }
    Ok(Parsed {
        blocks,
        title: None,
        losses,
    })
}

fn non_empty(row: &[String]) -> usize {
    row.iter().filter(|c| !c.is_empty()).count()
}

fn generic_name(name: &str) -> bool {
    let n = name.trim().to_lowercase();
    [
        "sheet", "blad", "feuil", "hoja", "tabelle", "munka", "foglio", "planilha",
    ]
    .iter()
    .any(|p| {
        n.strip_prefix(p)
            .is_some_and(|rest| rest.trim().chars().all(|c| c.is_ascii_digit()))
    })
}

/// Drops empty rows at the end and at the start, and empty columns at the end.
fn trim_empty(rows: &mut Vec<Vec<String>>) {
    while rows.last().is_some_and(|r| r.iter().all(String::is_empty)) {
        rows.pop();
    }
    let lead = rows
        .iter()
        .take_while(|r| r.iter().all(String::is_empty))
        .count();
    rows.drain(..lead);
    // Blank rows in the middle only separate blocks of the sheet; keep the rows.
    rows.retain(|r| r.iter().any(|c| !c.is_empty()));
    let width = rows
        .iter()
        .map(|r| r.iter().rposition(|c| !c.is_empty()).map_or(0, |i| i + 1))
        .max()
        .unwrap_or(0);
    for r in rows.iter_mut() {
        r.truncate(width);
        r.resize(width, String::new());
    }
}

/// Cell text; embedded newlines become line breaks in the table cell.
fn text_cell(s: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    for (i, line) in s.split('\n').enumerate() {
        if i > 0 {
            out.push(Inline::Break);
        }
        if !line.is_empty() {
            out.push(Inline::text(line.trim_end_matches('\r')));
        }
    }
    out
}

/// Whether a cell in a date or time format holds something that can be one. The conversion panics
/// on a number of days far outside any calendar.
pub(super) fn is_a_time(d: &ExcelDateTime) -> bool {
    const MOST_DAYS: f64 = 1e8;
    d.as_f64().abs() < MOST_DAYS
}

fn cell_text(d: &Data, format: Option<&CellFormat>) -> String {
    let formatted = |f: f64| match format {
        Some(CellFormat::Number(code)) => numfmt::render(code, f),
        _ => None,
    };
    match d {
        Data::Empty => String::new(),
        Data::String(s) => s.trim().to_string(),
        Data::Int(i) => formatted(*i as f64).unwrap_or_else(|| i.to_string()),
        Data::Float(f) => formatted(*f).unwrap_or_else(|| number(*f)),
        Data::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_string(),
        Data::DateTime(dt) if !is_a_time(dt) => number(dt.as_f64()),
        Data::DateTime(dt) if dt.is_duration() => match dt.as_duration() {
            Some(d) => {
                let secs = d.num_seconds().unsigned_abs();
                let sign = if d.num_seconds() < 0 { "-" } else { "" };
                format!(
                    "{sign}{}:{:02}:{:02}",
                    secs / 3600,
                    (secs / 60) % 60,
                    secs % 60
                )
            }
            None => number(dt.as_f64()),
        },
        Data::DateTime(dt) => match dt.as_datetime() {
            Some(t) => date_text(t, dt.as_f64(), format),
            None => number(dt.as_f64()),
        },
        Data::DateTimeIso(s) | Data::DurationIso(s) => s.clone(),
        Data::Error(e) => format!("#{e:?}"),
    }
}

/// A date and time the way the cell's format shows them: only the date, only the time, or both.
/// Without a format, a value under one day is a time of day, midnight is a plain date.
fn date_text(t: chrono::NaiveDateTime, serial: f64, format: Option<&CellFormat>) -> String {
    let (date, time, seconds) = match format {
        Some(CellFormat::Date(k)) => (k.date, k.time, k.seconds),
        _ if serial.abs() < 1.0 => (false, true, t.time().second() != 0),
        _ => (
            true,
            t.time() != chrono::NaiveTime::MIN,
            t.time().second() != 0,
        ),
    };
    let clock = if seconds { "%H:%M:%S" } else { "%H:%M" };
    match (date, time) {
        (true, true) => t.format(&format!("%Y-%m-%d {clock}")).to_string(),
        (false, true) => t.format(clock).to_string(),
        _ => t.format("%Y-%m-%d").to_string(),
    }
}

/// A number without float noise: 0.30000000000000004 prints as 0.3, 42.0 as 42.
pub(super) fn number(f: f64) -> String {
    if !f.is_finite() {
        return f.to_string();
    }
    if f.fract() == 0.0 && f.abs() < 1e15 {
        return format!("{}", f as i64);
    }
    let s = format!("{f:.10}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use calamine::ExcelDateTimeType;

    #[test]
    fn numbers_print_without_noise() {
        assert_eq!(number(42.0), "42");
        assert_eq!(number(0.1 + 0.2), "0.3");
        assert_eq!(number(1234567.5), "1234567.5");
        assert_eq!(number(-3.0), "-3");
    }

    #[test]
    fn empty_edges_are_trimmed_and_rows_padded() {
        let mut rows = vec![
            vec!["".to_string(), "".to_string(), "".to_string()],
            vec!["a".to_string(), "b".to_string(), "".to_string()],
            vec!["c".to_string(), "".to_string(), "".to_string()],
            vec!["".to_string(), "".to_string(), "".to_string()],
        ];
        trim_empty(&mut rows);
        assert_eq!(rows, vec![vec!["a", "b"], vec!["c", ""]]);
        let mut gap = vec![
            vec!["a".to_string()],
            vec![String::new()],
            vec!["b".to_string()],
        ];
        trim_empty(&mut gap);
        assert_eq!(gap, vec![vec!["a"], vec!["b"]]);
    }

    #[test]
    fn default_sheet_names_are_not_worth_a_heading() {
        assert!(generic_name("Sheet1"));
        assert!(generic_name("Sheet 3"));
        assert!(generic_name("Munka1"));
        assert!(!generic_name("Q3 Sales"));
    }

    #[test]
    fn something_that_is_not_a_workbook_is_an_error() {
        for kind in [Kind::Xlsx, Kind::Xls, Kind::Ods] {
            assert!(read(b"not a spreadsheet", kind, 10, &Limits::default()).is_err());
        }
    }

    const CT: &str = r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/></Types>"#;

    /// A one-sheet workbook whose data starts at C3, with five number formats.
    fn workbook() -> Vec<u8> {
        let main = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
        let rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
        let parts: Vec<(&str, Vec<u8>)> = vec![
            ("[Content_Types].xml", CT.as_bytes().to_vec()),
            (
                "_rels/.rels",
                format!(r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{rel}/officeDocument" Target="xl/workbook.xml"/></Relationships>"#).into_bytes(),
            ),
            (
                "xl/workbook.xml",
                format!(r#"<workbook xmlns="{main}" xmlns:r="{rel}"><sheets><sheet name="Budget" sheetId="1" r:id="rId1"/></sheets></workbook>"#).into_bytes(),
            ),
            (
                "xl/_rels/workbook.xml.rels",
                format!(r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{rel}/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#).into_bytes(),
            ),
            (
                "xl/styles.xml",
                format!(r##"<styleSheet xmlns="{main}"><numFmts count="2"><numFmt numFmtId="164" formatCode="&quot;UGX&quot; #,##0"/><numFmt numFmtId="165" formatCode="#,##0;(#,##0)"/></numFmts><cellXfs count="5"><xf numFmtId="0"/><xf numFmtId="9"/><xf numFmtId="164"/><xf numFmtId="165"/><xf numFmtId="2"/></cellXfs></styleSheet>"##).into_bytes(),
            ),
            (
                "xl/worksheets/sheet1.xml",
                format!(
                    r#"<worksheet xmlns="{main}"><sheetData>
                    <row r="3"><c r="C3" t="inlineStr"><is><t>Item</t></is></c><c r="D3" t="inlineStr"><is><t>Value</t></is></c></row>
                    <row r="4"><c r="C4" t="inlineStr"><is><t>Margin</t></is></c><c r="D4" s="1"><v>0.256</v></c></row>
                    <row r="5"><c r="C5" t="inlineStr"><is><t>Rent</t></is></c><c r="D5" s="2"><v>1500000</v></c></row>
                    <row r="6"><c r="C6" t="inlineStr"><is><t>Loss</t></is></c><c r="D6" s="3"><v>-2500</v></c></row>
                    <row r="7"><c r="C7" t="inlineStr"><is><t>Rate</t></is></c><c r="D7" s="4"><v>3.14159</v></c></row>
                    <row r="8"><c r="C8" t="inlineStr"><is><t>Plain</t></is></c><c r="D8" s="0"><v>12.5</v></c></row>
                    </sheetData></worksheet>"#
                )
                .into_bytes(),
            ),
        ];
        crate::ingest::testutil::zip_of(&parts)
    }

    #[test]
    fn formats_are_found_by_position_even_when_the_data_starts_below_and_right_of_a1() {
        let parsed = read(&workbook(), Kind::Xlsx, 100, &Limits::default()).unwrap();
        let md = crate::ingest::ir::render(parsed.blocks);
        for want in [
            "| Margin | 26% |",
            "| Rent | UGX 1,500,000 |",
            "| Loss | (2,500) |",
            "| Rate | 3.14 |",
            "| Plain | 12.5 |",
        ] {
            assert!(md.contains(want), "{want}:\n{md}");
        }
    }

    #[test]
    fn formulas_charts_merges_and_rules_are_reported_as_losses() {
        let main = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
        let rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
        let sheet = format!(
            r#"<worksheet xmlns="{main}"><sheetData>
            <row r="1"><c r="A1" t="inlineStr"><is><t>Item</t></is></c><c r="B1" t="inlineStr"><is><t>Cost</t></is></c></row>
            <row r="2"><c r="A2" t="inlineStr"><is><t>Seed</t></is></c><c r="B2"><v>5</v></c></row>
            <row r="3"><c r="A3" t="inlineStr"><is><t>Total</t></is></c><c r="B3"><f>SUM(B2:B2)</f><v>5</v></c></row>
            </sheetData><mergeCells count="1"><mergeCell ref="A4:B4"/></mergeCells>
            <conditionalFormatting sqref="B2"><cfRule type="cellIs" priority="1"/></conditionalFormatting>
            <dataValidations count="1"><dataValidation sqref="B2"/></dataValidations></worksheet>"#
        );
        let parts: Vec<(&str, Vec<u8>)> = vec![
            ("[Content_Types].xml", CT.as_bytes().to_vec()),
            (
                "_rels/.rels",
                format!(r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{rel}/officeDocument" Target="xl/workbook.xml"/></Relationships>"#).into_bytes(),
            ),
            (
                "xl/workbook.xml",
                format!(r#"<workbook xmlns="{main}" xmlns:r="{rel}"><sheets><sheet name="Budget" sheetId="1" r:id="rId1"/></sheets></workbook>"#).into_bytes(),
            ),
            (
                "xl/_rels/workbook.xml.rels",
                format!(r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{rel}/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#).into_bytes(),
            ),
            ("xl/worksheets/sheet1.xml", sheet.into_bytes()),
            ("xl/charts/chart1.xml", b"<c:chartSpace/>".to_vec()),
            ("xl/media/image1.png", b"png".to_vec()),
        ];
        let bytes = crate::ingest::testutil::zip_of(&parts);
        let parsed = read(&bytes, Kind::Xlsx, 100, &Limits::default()).unwrap();
        let kinds: Vec<LossKind> = parsed
            .losses
            .into_warnings()
            .iter()
            .map(|w| w.kind)
            .collect();
        for want in [
            LossKind::FormulasShownAsValues,
            LossKind::ChartsOmitted,
            LossKind::EmbeddedObjectsOmitted,
            LossKind::MergedRangesUnmerged,
            LossKind::ConditionalFormatsDropped,
            LossKind::ValidationRulesDropped,
        ] {
            assert!(kinds.contains(&want), "{want:?} missing from {kinds:?}");
            assert!(want.is_loss());
        }
    }

    #[test]
    fn a_workbook_that_claims_to_unpack_past_the_limit_is_refused_before_calamine_sees_it() {
        let tiny = Limits {
            max_total_bytes: 200,
            ..Limits::default()
        };
        let err = read(&workbook(), Kind::Xlsx, 100, &tiny).unwrap_err();
        assert!(matches!(err, ConvertError::TooLarge(_)), "{err}");
    }

    #[test]
    fn rows_are_kept_up_to_the_limit_in_any_order_and_the_rest_are_counted() {
        let mut rows = Rows::new(2);
        for (r, c, text) in [
            (9, 3, "late"),
            (1_000_000, 3, "far"),
            (0, 2, ""),
            (4, 5, "b"),
            (4, 3, "a"),
            (1_000_000, 4, "far"),
            (2, 3, "first"),
        ] {
            rows.add(r, c, || text.to_string());
        }
        let sheet = rows.into_sheet("S");
        // Counted from the leftmost cell, even one that shows nothing.
        assert_eq!(sheet.rows, [vec!["", "first"], vec!["", "a", "", "b"]]);
        assert_eq!(sheet.more, 2);

        // A stray cell at the far edge takes no room, and is still reported as cut.
        let mut rows = Rows::new(9);
        rows.add(0, 0, || "x".into());
        rows.add(1_048_575, 16_383, || "y".into());
        let sheet = rows.into_sheet("S");
        assert_eq!(sheet.rows.len(), 2);
        assert_eq!(sheet.rows[1].len(), MAX_COLUMNS + 1);
    }

    #[test]
    fn a_date_cell_with_an_impossible_number_shows_the_number() {
        let cell = |days, kind| Data::DateTime(ExcelDateTime::new(days, kind, false));
        for kind in [ExcelDateTimeType::DateTime, ExcelDateTimeType::TimeDelta] {
            for days in [-1e300, 1e300, f64::NEG_INFINITY, f64::NAN] {
                assert_eq!(cell_text(&cell(days, kind), None), number(days));
            }
        }
        let spent = |days| cell_text(&cell(days, ExcelDateTimeType::TimeDelta), None);
        assert_eq!(spent(1.5), "36:00:00");
        assert_eq!(spent(-0.0625), "-1:30:00");
    }

    #[test]
    fn a_time_of_day_is_not_shown_as_1899_and_a_format_decides_what_is_shown() {
        use crate::ingest::numfmt::DateKind;
        let at = |y, mo, d, h, mi| {
            chrono::NaiveDate::from_ymd_opt(y, mo, d)
                .unwrap()
                .and_hms_opt(h, mi, 0)
                .unwrap()
        };
        // 0.65 of a day, no format: a time, not 1899-12-30 15:36.
        assert_eq!(date_text(at(1899, 12, 30, 15, 36), 0.65, None), "15:36");
        // Midnight with no format is a plain date; a clock time on a date shows both.
        assert_eq!(date_text(at(2026, 7, 1, 0, 0), 46204.0, None), "2026-07-01");
        assert_eq!(
            date_text(at(2026, 7, 1, 9, 30), 46204.4, None),
            "2026-07-01 09:30"
        );
        // A date format shows the date even when the stored value has a time.
        let date_only = CellFormat::Date(DateKind {
            date: true,
            time: false,
            seconds: false,
        });
        assert_eq!(
            date_text(at(2026, 7, 1, 9, 30), 46204.4, Some(&date_only)),
            "2026-07-01"
        );
        let time_only = CellFormat::Date(DateKind {
            date: false,
            time: true,
            seconds: false,
        });
        assert_eq!(
            date_text(at(2026, 7, 1, 9, 30), 46204.4, Some(&time_only)),
            "09:30"
        );
    }
}
