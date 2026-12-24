//! The zip package: content types, relationships, styles, the workbook and one part per sheet.

use std::io::{Cursor, Write};

use crate::XlsxError;
use crate::cells::{Built, BuiltSheet, CachedValue, Cell, Layout, Style, body_style, cell_ref};
use crate::chart::{ChartSpec, chart_xml, drawing_rels, drawing_xml};

const MAIN_NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const REL_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PKG_REL_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
/// Custom number format ids start here; lower ids are built in.
const FIRST_CUSTOM_FORMAT: u32 = 164;
const WHOLE_CURRENCIES: &[&str] = &["ugx", "kes", "rwf", "tzs", "jpy"];
/// The accent of a header row, the same blue a Word file's headings use (`hq-export`'s default).
pub(crate) const DEFAULT_ACCENT: &str = "1F4E79";
/// The fill of a total row.
pub(crate) const DEFAULT_TOTAL_FILL: &str = "E8EEF5";

/// Whether the currency is written without cents.
pub(crate) fn is_whole_currency(code: &str) -> bool {
    WHOLE_CURRENCIES.contains(&code.to_lowercase().as_str())
}

pub(crate) fn pack(built: &Built, charts: &[ChartSpec]) -> Result<Vec<u8>, XlsxError> {
    let styles = StyleTable::from(&built.sheets);
    let mut parts: Vec<(String, String)> = vec![
        (
            "[Content_Types].xml".into(),
            content_types(built.sheets.len(), charts, built.sheets.len()),
        ),
        ("_rels/.rels".into(), root_rels()),
        ("xl/workbook.xml".into(), workbook(&built.sheets, charts)),
        (
            "xl/_rels/workbook.xml.rels".into(),
            workbook_rels(built.sheets.len()),
        ),
        ("xl/styles.xml".into(), styles.xml(&built.style)),
    ];
    // Charts are numbered across the workbook; a sheet with charts gets one drawing.
    let mut next_chart = 1;
    let mut drawing_no = 0;
    for (i, sheet) in built.sheets.iter().enumerate() {
        let mine: Vec<&ChartSpec> = charts.iter().filter(|c| c.sheet == i).collect();
        let drawing = if mine.is_empty() {
            None
        } else {
            drawing_no += 1;
            Some(drawing_no)
        };
        parts.push((
            format!("xl/worksheets/sheet{}.xml", i + 1),
            sheet_xml(sheet, &styles, drawing.is_some()),
        ));
        if let Some(n) = drawing {
            parts.push((
                format!("xl/worksheets/_rels/sheet{}.xml.rels", i + 1),
                format!(
                    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="{PKG_REL_NS}"><Relationship Id="rId1" Type="{REL_NS}/drawing" Target="../drawings/drawing{n}.xml"/></Relationships>"#
                ),
            ));
            parts.push((
                format!("xl/drawings/drawing{n}.xml"),
                drawing_xml(sheet.widths.len(), sheet.heading_rows + 1, mine.len()),
            ));
            parts.push((
                format!("xl/drawings/_rels/drawing{n}.xml.rels"),
                drawing_rels(next_chart, mine.len()),
            ));
            for spec in mine {
                parts.push((
                    format!("xl/charts/chart{next_chart}.xml"),
                    chart_xml(spec, &sheet.name),
                ));
                next_chart += 1;
            }
        }
    }
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (name, xml) in parts {
        let pack = |e: &dyn std::fmt::Display| XlsxError::Pack(e.to_string());
        zip.start_file(name, options).map_err(|e| pack(&e))?;
        zip.write_all(xml.as_bytes()).map_err(|e| pack(&e))?;
    }
    let out = zip.finish().map_err(|e| XlsxError::Pack(e.to_string()))?;
    Ok(out.into_inner())
}

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            // XML 1.0 cannot hold most control characters.
            c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
    out
}

fn content_types(sheets: usize, charts: &[ChartSpec], sheet_count: usize) -> String {
    let mut s = String::from(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>"#,
    );
    for i in 1..=sheets {
        s.push_str(&format!(r#"<Override PartName="/xl/worksheets/sheet{i}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#));
    }
    let mut drawn = 0;
    for i in 0..sheet_count {
        if charts.iter().any(|c| c.sheet == i) {
            drawn += 1;
            s.push_str(&format!(r#"<Override PartName="/xl/drawings/drawing{drawn}.xml" ContentType="application/vnd.openxmlformats-officedocument.drawing+xml"/>"#));
        }
    }
    for n in 1..=charts.len() {
        s.push_str(&format!(r#"<Override PartName="/xl/charts/chart{n}.xml" ContentType="application/vnd.openxmlformats-officedocument.drawingml.chart+xml"/>"#));
    }
    s.push_str("</Types>");
    s
}

fn root_rels() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="{PKG_REL_NS}"><Relationship Id="rId1" Type="{REL_NS}/officeDocument" Target="xl/workbook.xml"/></Relationships>"#
    )
}

/// Rows that fit on one printed page, whatever the scale.
const ONE_PAGE_ROWS: usize = 25;

fn workbook(sheets: &[BuiltSheet], charts: &[ChartSpec]) -> String {
    let mut s = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><workbook xmlns="{MAIN_NS}" xmlns:r="{REL_NS}"><sheets>"#
    );
    for (i, sh) in sheets.iter().enumerate() {
        let state = if sh.hidden { r#" state="hidden""# } else { "" };
        s.push_str(&format!(
            r#"<sheet name="{}" sheetId="{n}"{state} r:id="rId{n}"/>"#,
            esc(&sh.name),
            n = i + 1
        ));
    }
    s.push_str("</sheets>");
    // A long table prints its header row at the top of every page. Not a short one beside charts:
    // the charts run on to pages the table never reaches, and its header would stand there alone.
    let titled: String = sheets
        .iter()
        .enumerate()
        .filter(|(_, sh)| sh.layout.is_none() && sh.rows.len() > sh.heading_rows + 1)
        .filter(|(i, sh)| {
            sh.rows.len() > ONE_PAGE_ROWS || !charts.iter().any(|c| c.sheet == *i)
        })
        .map(|(i, sh)| {
            format!(
                r#"<definedName name="_xlnm.Print_Titles" localSheetId="{i}">'{}'!$1:${}</definedName>"#,
                esc(&sh.name.replace('\'', "''")),
                sh.heading_rows + 1
            )
        })
        .collect();
    if !titled.is_empty() {
        s.push_str(&format!("<definedNames>{titled}</definedNames>"));
    }
    // Ask the program to recalculate on open, so a formula stored without a value is filled in.
    s.push_str(r#"<calcPr fullCalcOnLoad="1"/></workbook>"#);
    s
}

fn workbook_rels(sheets: usize) -> String {
    let mut s = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="{PKG_REL_NS}">"#
    );
    for i in 1..=sheets {
        s.push_str(&format!(r#"<Relationship Id="rId{i}" Type="{REL_NS}/worksheet" Target="worksheets/sheet{i}.xml"/>"#));
    }
    s.push_str(&format!(
        r#"<Relationship Id="rId{}" Type="{REL_NS}/styles" Target="styles.xml"/></Relationships>"#,
        sheets + 1
    ));
    s
}

/// The distinct cell styles, in the order their `s=` numbers are given out.
/// Each entry is a style, whether the cell is unlocked (only exchange sheets unlock cells) and
/// whether it sits in a total row.
struct StyleTable(Vec<(Style, bool, bool)>);

impl StyleTable {
    fn from(sheets: &[BuiltSheet]) -> Self {
        let mut all = vec![
            (Style::Plain, false, false),
            (Style::Header, false, false),
            (Style::HeaderRight, false, false),
        ];
        for sh in sheets {
            if let Some(layout) = &sh.layout
                && !layout.unlocked_cols.is_empty()
                && !all.contains(&(Style::Plain, true, false))
            {
                all.push((Style::Plain, true, false));
            }
            if !sh.total_rows.is_empty() && !all.contains(&(Style::Plain, false, true)) {
                all.push((Style::Plain, false, true));
            }
            for (r, row) in sh.rows.iter().enumerate().skip(sh.heading_rows + 1) {
                for (c, cell) in row {
                    let entry = (
                        body_style(cell, sh.layout.is_some()),
                        r > 0 && sh.is_unlocked(*c),
                        sh.total_rows.contains(&r),
                    );
                    if !all.contains(&entry) {
                        all.push(entry);
                    }
                }
            }
        }
        StyleTable(all)
    }

    fn index(&self, style: &Style, unlocked: bool, total: bool) -> usize {
        self.0
            .iter()
            .position(|s| s.0 == *style && s.1 == unlocked && s.2 == total)
            .unwrap_or(0)
    }

    fn format_code(style: &Style) -> Option<String> {
        match style {
            Style::Int => Some("#,##0".into()),
            Style::Pct => Some("0.0%".into()),
            Style::Date => Some("yyyy-mm-dd".into()),
            Style::Money(code) => {
                let decimals = if is_whole_currency(code) { "" } else { ".00" };
                // The minus sits by the figure, as the note, the phone and the PDF write it.
                let code = code.to_uppercase();
                Some(format!(
                    "\"{code}\" #,##0{decimals};\"{code}\" -#,##0{decimals}"
                ))
            }
            Style::Plain
            | Style::Text { .. }
            | Style::Number
            | Style::Header
            | Style::HeaderRight => None,
        }
    }

    fn xml(&self, style: &crate::XlsxStyle) -> String {
        let (accent, total_fill) = (style.accent.as_str(), style.tint.as_str());
        let codes: Vec<Option<String>> = self.0.iter().map(|e| Self::format_code(&e.0)).collect();
        let mut custom: Vec<&String> = Vec::new();
        for c in codes.iter().flatten() {
            if !custom.contains(&c) {
                custom.push(c);
            }
        }
        let mut s = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><styleSheet xmlns="{MAIN_NS}">"#
        );
        if !custom.is_empty() {
            s.push_str(&format!(r#"<numFmts count="{}">"#, custom.len()));
            for (i, c) in custom.iter().enumerate() {
                s.push_str(&format!(
                    r#"<numFmt numFmtId="{}" formatCode="{}"/>"#,
                    FIRST_CUSTOM_FORMAT as usize + i,
                    esc(c)
                ));
            }
            s.push_str("</numFmts>");
        }
        s.push_str(&format!(r#"<fonts count="3"><font><sz val="11"/><name val="Calibri"/></font><font><b/><sz val="11"/><name val="Calibri"/></font><font><b/><sz val="11"/><color rgb="FFFFFFFF"/><name val="Calibri"/></font></fonts><fills count="4"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill><fill><patternFill patternType="solid"><fgColor rgb="FF{accent}"/><bgColor indexed="64"/></patternFill></fill><fill><patternFill patternType="solid"><fgColor rgb="FF{total_fill}"/><bgColor indexed="64"/></patternFill></fill></fills><borders count="2"><border><left/><right/><top/><bottom/><diagonal/></border><border><left/><right/><top style="thin"><color rgb="FF{accent}"/></top><bottom style="double"><color rgb="FF{accent}"/></bottom><diagonal/></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>"#));
        s.push_str(&format!(r#"<cellXfs count="{}">"#, self.0.len()));
        for ((style, unlocked, total), code) in self.0.iter().zip(&codes) {
            let fmt = code
                .as_ref()
                .and_then(|c| custom.iter().position(|x| *x == c))
                .map_or(0, |i| FIRST_CUSTOM_FORMAT as usize + i);
            let header = matches!(style, Style::Header | Style::HeaderRight);
            // Header: white bold on the accent. Total row: bold on a tint with a rule above and a
            // double rule below, as a ledger closes. Everything else keeps the default look.
            let (font, fill, border) = match (header, total) {
                (true, _) => (2, 2, 0),
                (false, true) => (1, 3, 1),
                (false, false) => (0, 0, 0),
            };
            let align = match style {
                Style::Header => {
                    r#"<alignment horizontal="left" vertical="center" wrapText="1" indent="1"/>"#
                }
                Style::HeaderRight => {
                    r#"<alignment horizontal="right" vertical="center" wrapText="1"/>"#
                }
                // Dates line up with their header and with words, not against the next column.
                Style::Text { wrap: false } | Style::Date => {
                    r#"<alignment horizontal="left" vertical="top" indent="1"/>"#
                }
                Style::Text { wrap: true } => {
                    r#"<alignment horizontal="left" vertical="top" wrapText="1" indent="1"/>"#
                }
                Style::Plain => "",
                _ => r#"<alignment vertical="top"/>"#,
            };
            let protection = if *unlocked {
                r#"<protection locked="0"/>"#
            } else {
                ""
            };
            let apply = format!(
                r#" applyNumberFormat="1" applyFont="1"{}{}{}{}"#,
                if fill > 0 { r#" applyFill="1""# } else { "" },
                if border > 0 {
                    r#" applyBorder="1""#
                } else {
                    ""
                },
                if align.is_empty() {
                    ""
                } else {
                    r#" applyAlignment="1""#
                },
                if *unlocked {
                    r#" applyProtection="1""#
                } else {
                    ""
                },
            );
            let inner = format!("{align}{protection}");
            let xf = format!(
                r#"<xf numFmtId="{fmt}" fontId="{font}" fillId="{fill}" borderId="{border}" xfId="0"{apply}"#
            );
            if inner.is_empty() {
                s.push_str(&format!("{xf}/>"));
            } else {
                s.push_str(&format!("{xf}>{inner}</xf>"));
            }
        }
        s.push_str(r#"</cellXfs><cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>"#);
        s
    }
}

fn sheet_xml(sheet: &BuiltSheet, styles: &StyleTable, drawing: bool) -> String {
    // A sheet that is printed or turned into a PDF fits its width on the page.
    let fit = if sheet.layout.is_none() {
        r#"<sheetPr><pageSetUpPr fitToPage="1"/></sheetPr>"#
    } else {
        ""
    };
    let head = sheet.heading_rows;
    let mut s = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><worksheet xmlns="{MAIN_NS}" xmlns:r="{REL_NS}">{fit}<sheetViews><sheetView workbookViewId="0"><pane ySplit="{split}" topLeftCell="A{below}" activePane="bottomLeft" state="frozen"/></sheetView></sheetViews><sheetFormatPr defaultRowHeight="15"/>"#,
        split = head + 1,
        below = head + 2,
    );
    if !sheet.widths.is_empty() {
        s.push_str("<cols>");
        for (i, w) in sheet.widths.iter().enumerate() {
            let col = i as u32;
            let hidden = sheet
                .layout
                .as_ref()
                .is_some_and(|l| l.hidden_cols.contains(&col));
            let (w, hidden) = if hidden {
                (0, r#" hidden="1""#)
            } else {
                (*w, "")
            };
            let style = if sheet.is_unlocked(col) {
                format!(r#" style="{}""#, styles.index(&Style::Plain, true, false))
            } else {
                String::new()
            };
            s.push_str(&format!(
                r#"<col min="{n}" max="{n}" width="{w}"{hidden}{style} customWidth="1"/>"#,
                n = i + 1
            ));
        }
        s.push_str("</cols>");
    }
    s.push_str("<sheetData>");
    for (r, row) in sheet.rows.iter().enumerate() {
        if row.is_empty() {
            continue;
        }
        let total = sheet.total_rows.contains(&r);
        let header = r <= head;
        let height = if header && sheet.layout.is_none() {
            r#" ht="22" customHeight="1""#
        } else {
            ""
        };
        s.push_str(&format!(r#"<row r="{}"{height}>"#, r + 1));
        // A header or total row is filled right across, so a blank cell in it is written styled.
        let filled = (header || total) && sheet.layout.is_none();
        let mut next = 0u32;
        for (c, cell) in row {
            if filled {
                for blank in next..*c {
                    s.push_str(&blank_xml(&cell_ref(blank, r), header, total, styles));
                }
                next = c + 1;
            }
            let unlocked = r > 0 && sheet.is_unlocked(*c);
            let kind = RowKind {
                header,
                total,
                numeric: sheet.numeric_cols.contains(c),
                exchange: sheet.layout.is_some(),
            };
            s.push_str(&cell_xml(&cell_ref(*c, r), cell, kind, unlocked, styles));
        }
        if filled {
            for blank in next..sheet.widths.len() as u32 {
                s.push_str(&blank_xml(&cell_ref(blank, r), header, total, styles));
            }
        }
        s.push_str("</row>");
    }
    s.push_str("</sheetData>");
    if sheet.layout.is_some() {
        // Advisory only: it stops an accidental edit of HQ's columns, with no password.
        s.push_str(r#"<sheetProtection sheet="1" formatColumns="0" formatRows="0" insertRows="0" deleteRows="0" sort="0" autoFilter="0"/>"#);
    }
    if sheet.layout.is_none() && sheet.rows.len() > 2 && !sheet.widths.is_empty() {
        // A filter over the data rows; a closing total row stays out of it so a sort cannot move it.
        let last_row = sheet.rows.len() - 1;
        let last = if sheet.total_rows.contains(&last_row) {
            last_row - 1
        } else {
            last_row
        };
        if last > head {
            s.push_str(&format!(
                r#"<autoFilter ref="A{}:{}"/>"#,
                head + 1,
                cell_ref(sheet.widths.len() as u32 - 1, last)
            ));
        }
    }
    if sheet.layout.is_none() {
        s.push_str(r#"<pageMargins left="0.5" right="0.5" top="0.6" bottom="0.6" header="0.3" footer="0.3"/><pageSetup orientation="landscape" fitToWidth="1" fitToHeight="0"/>"#);
    }
    if drawing {
        s.push_str(r#"<drawing r:id="rId1"/>"#);
    }
    s.push_str("</worksheet>");
    s
}

/// Where a cell sits: the header row, a total row, and whether its column holds numbers.
struct RowKind {
    header: bool,
    total: bool,
    numeric: bool,
    /// An exchange sheet keeps the default look under its header.
    exchange: bool,
}

fn blank_xml(at: &str, header: bool, total: bool, styles: &StyleTable) -> String {
    let style = if header { Style::Header } else { Style::Plain };
    match styles.index(&style, false, total) {
        0 => String::new(),
        n => format!(r#"<c r="{at}" s="{n}"/>"#),
    }
}

fn cell_xml(at: &str, cell: &Cell, kind: RowKind, unlocked: bool, styles: &StyleTable) -> String {
    let style_attr = |style: &Style| match styles.index(style, unlocked, kind.total) {
        0 => String::new(),
        n => format!(r#" s="{n}""#),
    };
    let body = style_attr(&body_style(cell, kind.exchange));
    match cell {
        Cell::Text(t) => {
            let style = if !kind.header {
                body
            } else if kind.numeric {
                style_attr(&Style::HeaderRight)
            } else {
                style_attr(&Style::Header)
            };
            format!(
                r#"<c r="{at}"{style} t="inlineStr"><is><t xml:space="preserve">{}</t></is></c>"#,
                esc(t)
            )
        }
        Cell::Number(n, _) => format!(r#"<c r="{at}"{body}><v>{}</v></c>"#, num(*n)),
        Cell::Bool(b) => format!(r#"<c r="{at}"{body} t="b"><v>{}</v></c>"#, u8::from(*b)),
        Cell::Formula { text, value, .. } => {
            let (kind, v) = match value {
                Some(CachedValue::Number(n)) => (String::new(), format!("<v>{}</v>", num(*n))),
                Some(CachedValue::Text(t)) => (r#" t="str""#.into(), format!("<v>{}</v>", esc(t))),
                Some(CachedValue::Bool(b)) => {
                    (r#" t="b""#.into(), format!("<v>{}</v>", u8::from(*b)))
                }
                Some(CachedValue::Error(e)) => (r#" t="e""#.into(), format!("<v>{}</v>", esc(e))),
                None => (String::new(), String::new()),
            };
            format!(r#"<c r="{at}"{body}{kind}><f>{}</f>{v}</c>"#, esc(text))
        }
    }
}

/// A number as the file stores it: shortest text that reads back as the same value.
fn num(n: f64) -> String {
    format!("{n}")
}

impl BuiltSheet {
    fn is_unlocked(&self, col: u32) -> bool {
        self.layout
            .as_ref()
            .is_some_and(|l: &Layout| l.unlocked_cols.contains(&col))
    }
}
