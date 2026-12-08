//! Bringing a workbook in as a native note. The workbook is built here from raw parts (synthetic
//! cells only), so the test reads what a spreadsheet program really writes: typed cells, a date
//! style, formulas with saved values, a hidden tab.

use std::io::Write;

use hq_suite_adapter::import::{ImportOptions, import_workbook, report_text};
use hq_suite_adapter::sheets;

const CONTENT_TYPES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/worksheets/sheet2.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/worksheets/sheet3.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/></Types>"#;

const ROOT_RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#;

const WORKBOOK: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Ledger" sheetId="1" r:id="rId1"/><sheet name="Plan &amp; Notes" sheetId="2" r:id="rId2"/><sheet name="Scratch" sheetId="3" state="hidden" r:id="rId3"/></sheets></workbook>"#;

const WORKBOOK_RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/><Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet3.xml"/><Relationship Id="rId4" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#;

// Style 0 is general; style 1 is the built-in date format (14).
const STYLES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="2"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/><xf numFmtId="14" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/></cellXfs></styleSheet>"#;

fn text(at: &str, t: &str) -> String {
    format!(r#"<c r="{at}" t="inlineStr"><is><t>{t}</t></is></c>"#)
}

fn sheet(rows: &[&str]) -> String {
    let body: String = rows
        .iter()
        .enumerate()
        .map(|(i, cells)| format!(r#"<row r="{}">{cells}</row>"#, i + 1))
        .collect();
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{body}</sheetData></worksheet>"#
    )
}

fn workbook_bytes() -> Vec<u8> {
    let ledger = sheet(&[
        &(text("A1", "date") + &text("B1", "amount") + &text("C1", "kind") + &text("D1", "ref")),
        &(r#"<c r="A2" s="1"><v>46147</v></c><c r="B2"><v>1000</v></c>"#.to_string()
            + &text("C2", "in")
            + &text("D2", "0770000001")),
        &(r#"<c r="A3" s="1"><v>46154</v></c><c r="B3"><v>500</v></c>"#.to_string()
            + &text("C3", "out")
            + &text("D3", "abc")),
        &(text("A4", "total") + r#"<c r="B4"><f>SUMIFS(B2:B3,C2:C3,"in")</f><v>1000</v></c>"#),
    ]);
    let plan = sheet(&[
        &(text("A1", "check") + &text("B1", "value")),
        // Reads another tab with a whole-column range: calculated here.
        r#"<c r="B2"><f>SUMIFS(Ledger!B:B,Ledger!C:C,"in")</f><v>1000</v></c>"#,
        // An array formula in Sheets: the engine cannot, so the saved value stays.
        r#"<c r="B3" t="str"><f>SORT(UNIQUE(Ledger!C2:C3))</f><v>in</v></c>"#,
        // Saved value 3000 is wrong on purpose: it must be listed as different.
        r#"<c r="B4"><f>Ledger!B2*2</f><v>3000</v></c>"#,
        // Clock: not compared.
        r#"<c r="B5"><f>TODAY()-Ledger!A2</f><v>1</v></c>"#,
        // A second header cell with the same text as the first.
        &(text("C1", "check")),
    ]);
    let scratch = sheet(&[&text("A1", "hidden")]);
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut z = zip::ZipWriter::new(&mut buf);
        let o = zip::write::SimpleFileOptions::default();
        for (name, data) in [
            ("[Content_Types].xml", CONTENT_TYPES.to_string()),
            ("_rels/.rels", ROOT_RELS.to_string()),
            ("xl/workbook.xml", WORKBOOK.to_string()),
            ("xl/_rels/workbook.xml.rels", WORKBOOK_RELS.to_string()),
            ("xl/styles.xml", STYLES.to_string()),
            ("xl/worksheets/sheet1.xml", ledger),
            ("xl/worksheets/sheet2.xml", plan),
            ("xl/worksheets/sheet3.xml", scratch),
        ] {
            z.start_file(name, o).unwrap();
            z.write_all(data.as_bytes()).unwrap();
        }
        z.finish().unwrap();
    }
    buf.into_inner()
}

fn imported() -> (tempfile::TempDir, hq_suite_adapter::import::ImportReport) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("Household.xlsx");
    std::fs::write(&file, workbook_bytes()).unwrap();
    let vault = dir.path().join("vault");
    std::fs::create_dir_all(&vault).unwrap();
    let report = import_workbook(&vault, &file, &ImportOptions::default()).unwrap();
    (dir, report)
}

#[test]
fn a_workbook_becomes_one_private_note_with_a_sheet_per_visible_tab() {
    let (dir, r) = imported();
    assert_eq!(r.path, "_data/imports/Household.md");
    assert_eq!(r.hidden_skipped, vec!["Scratch".to_string()]);
    let names: Vec<_> = r.sheets.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["Ledger", "Plan & Notes"]);
    let note = std::fs::read_to_string(dir.path().join("vault").join(&r.path)).unwrap();
    assert!(note.contains("suite_kind: sheet"));
    assert!(!note.contains("hidden"), "a hidden tab is left out");
    // The original file is untouched.
    assert!(dir.path().join("Household.xlsx").exists());
}

#[test]
fn dates_come_in_as_dates_and_show_as_dates() {
    let (dir, r) = imported();
    let v = sheets::view(&dir.path().join("vault"), &r.path, 0, 0, 0).unwrap();
    assert_eq!(v.columns[0].kind, "date");
    assert_eq!(v.rows[1][0].text, "2026-05-05");
    assert_eq!(v.rows[2][0].text, "2026-05-12");
    // The serial is what the cell holds, so a date can be compared and added to.
    assert_eq!(v.rows[1][0].raw, "46147");
}

#[test]
fn formulas_the_engine_can_calculate_stay_formulas_and_read_other_tabs() {
    let (dir, r) = imported();
    let vault = dir.path().join("vault");
    let ledger = sheets::view(&vault, &r.path, 0, 0, 0).unwrap();
    let total = &ledger.rows[3][1];
    assert!(total.formula);
    assert_eq!(total.text, "1000");
    let plan = sheets::view(&vault, &r.path, 1, 0, 0).unwrap();
    assert!(plan.rows[1][1].formula);
    assert_eq!(plan.rows[1][1].text, "1000");
}

#[test]
fn a_formula_the_engine_cannot_calculate_keeps_the_saved_value_and_says_why() {
    let (dir, r) = imported();
    let plan = sheets::view(&dir.path().join("vault"), &r.path, 1, 0, 0).unwrap();
    let frozen = &plan.rows[2][1];
    assert!(!frozen.formula, "SORT is not kept as a formula");
    assert_eq!(frozen.text, "in");
    assert_eq!(r.frozen_by.get("SORT"), Some(&1));
    let s = &r.sheets[1];
    assert_eq!((s.kept, s.frozen), (3, 1));
}

#[test]
fn a_kept_formula_that_disagrees_with_the_file_is_listed_and_the_clock_is_not_compared() {
    let (_dir, r) = imported();
    let s = &r.sheets[1];
    assert_eq!(s.differs, vec!["B4".to_string()]);
    assert_eq!(r.volatile, 1);
    let text = report_text(&r);
    assert!(text.contains("B4"), "{text}");
    assert!(text.contains("SORT"), "{text}");
    assert!(text.contains("Hidden tabs left out: Scratch"), "{text}");
}

#[test]
fn text_that_reads_as_a_number_and_repeated_headers_are_counted() {
    let (_dir, r) = imported();
    assert_eq!(r.sheets[0].text_as_number, 1, "the 0770000001 reference");
    assert_eq!(r.sheets[1].renamed_headers, 1);
}

#[test]
fn a_file_that_is_not_a_workbook_is_refused_in_plain_words() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("x.xlsx");
    std::fs::write(&file, b"not a workbook").unwrap();
    let e = import_workbook(dir.path(), &file, &ImportOptions::default()).unwrap_err();
    assert!(e.to_string().contains(".xlsx"), "{e}");
}

#[test]
fn an_import_never_replaces_a_note() {
    let (dir, first) = imported();
    let vault = dir.path().join("vault");
    let again = import_workbook(
        &vault,
        &dir.path().join("Household.xlsx"),
        &ImportOptions::default(),
    )
    .unwrap();
    assert_ne!(first.path, again.path);
    assert!(vault.join(&first.path).exists());
}

#[test]
fn a_column_of_numbers_stays_numbers_so_a_sum_over_it_adds_up() {
    let (dir, r) = imported();
    let note = std::fs::read_to_string(dir.path().join("vault").join(&r.path)).unwrap();
    // `amount` holds numbers and a total formula, so it is `num`; the account reference and the
    // kind column are text, so neither is turned into a number.
    assert!(
        note.contains(r#"types="date,num,text,text""#),
        "the ledger's column types: {note}"
    );
}

#[test]
fn a_formula_with_no_saved_answer_is_not_listed_as_different() {
    // A workbook written by a script saves formulas with no value: nothing to compare with.
    let sheet1 = sheet(&[
        &(text("A1", "n") + &text("B1", "twice")),
        r#"<c r="A2"><v>4</v></c><c r="B2"><f>A2*2</f></c>"#,
    ]);
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut z = zip::ZipWriter::new(&mut buf);
        let o = zip::write::SimpleFileOptions::default();
        let workbook = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Only" sheetId="1" r:id="rId1"/></sheets></workbook>"#;
        let rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#;
        for (name, data) in [
            ("[Content_Types].xml", CONTENT_TYPES),
            ("_rels/.rels", ROOT_RELS),
            ("xl/workbook.xml", workbook),
            ("xl/_rels/workbook.xml.rels", rels),
            ("xl/styles.xml", STYLES),
            ("xl/worksheets/sheet1.xml", sheet1.as_str()),
        ] {
            z.start_file(name, o).unwrap();
            z.write_all(data.as_bytes()).unwrap();
        }
        z.finish().unwrap();
    }
    let dir = tempfile::tempdir().unwrap();
    let vault = dir.path().join("vault");
    std::fs::create_dir_all(&vault).unwrap();
    let file = dir.path().join("script.xlsx");
    std::fs::write(&file, buf.into_inner()).unwrap();
    let r = import_workbook(&vault, &file, &ImportOptions::default()).unwrap();
    assert_eq!(r.unsaved, 1);
    assert_eq!(r.sheets[0].differs_total, 0);
    assert!(
        report_text(&r).contains("no saved answer"),
        "{}",
        report_text(&r)
    );
}

#[test]
fn a_column_shown_as_percentages_or_a_currency_is_typed_so() {
    let styles = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><numFmts count="1"><numFmt numFmtId="164" formatCode="&quot;UGX&quot; #,##0"/></numFmts><fonts count="1"><font><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="3"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/><xf numFmtId="10" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/><xf numFmtId="164" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/></cellXfs></styleSheet>"#;
    let sheet1 = sheet(&[
        &(text("A1", "item") + &text("B1", "rate") + &text("C1", "price") + &text("D1", "qty")),
        &(text("A2", "x")
            + r#"<c r="B2" s="1"><v>0.12</v></c><c r="C2" s="2"><v>1500</v></c><c r="D2"><v>3</v></c>"#),
        &(text("A3", "y")
            + r#"<c r="B3" s="1"><v>0.5</v></c><c r="C3" s="2"><v>2500</v></c><c r="D3"><v>4</v></c>"#),
    ]);
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut z = zip::ZipWriter::new(&mut buf);
        let o = zip::write::SimpleFileOptions::default();
        let workbook = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Prices" sheetId="1" r:id="rId1"/></sheets></workbook>"#;
        let rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#;
        for (name, data) in [
            ("[Content_Types].xml", CONTENT_TYPES),
            ("_rels/.rels", ROOT_RELS),
            ("xl/workbook.xml", workbook),
            ("xl/_rels/workbook.xml.rels", rels),
            ("xl/styles.xml", styles),
            ("xl/worksheets/sheet1.xml", sheet1.as_str()),
        ] {
            z.start_file(name, o).unwrap();
            z.write_all(data.as_bytes()).unwrap();
        }
        z.finish().unwrap();
    }
    let dir = tempfile::tempdir().unwrap();
    let vault = dir.path().join("vault");
    std::fs::create_dir_all(&vault).unwrap();
    let file = dir.path().join("prices.xlsx");
    std::fs::write(&file, buf.into_inner()).unwrap();
    let r = import_workbook(&vault, &file, &ImportOptions::default()).unwrap();
    let note = std::fs::read_to_string(vault.join(&r.path)).unwrap();
    assert!(note.contains(r#"types="text,pct,ugx,int""#), "{note}");
    // The cells keep their raw numbers.
    assert!(note.contains("0.12") && note.contains("1500"), "{note}");
}
