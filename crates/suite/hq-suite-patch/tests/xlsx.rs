//! Changing cells of a workbook from elsewhere (synthetic cells only): the changed parts hold the
//! new values, and everything else comes out byte for byte.

use std::io::{Cursor, Read, Write};

use hq_convert::ingest::{FormulaCaps, FormulaSheet, Limits, ValueKind, read_formulas};
use hq_suite_patch::{CellChange, NewValue, PatchError, patch_workbook};
use zip::write::SimpleFileOptions;

const WORKBOOK: &str = r#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Costs" sheetId="1" r:id="rId1"/></sheets></workbook>"#;
const RELS: &str = r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId9" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/calcChain" Target="calcChain.xml"/></Relationships>"#;
const TYPES: &str = r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/calcChain.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.calcChain+xml"/></Types>"#;
const SHEET: &str = r#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><dimension ref="A1:C5"/><sheetData><row r="1"><c r="A1" s="1" t="inlineStr"><is><t>Farm costs</t></is></c></row><row r="2"><c r="A2" t="inlineStr"><is><t>Item</t></is></c><c r="B2" t="inlineStr"><is><t>Status</t></is></c><c r="C2" t="inlineStr"><is><t>Cost</t></is></c></row><row r="3"><c r="A3" t="inlineStr"><is><t>Feed</t></is></c><c r="B3" t="inlineStr"><is><t>Done</t></is></c><c r="C3" s="2"><v>150000</v></c></row><row r="5" s="3" customFormat="1"><c r="A5"><f t="shared" ref="A5:B5" si="0">C3*2</f><v>300000</v></c><c r="B5"><f t="shared" si="0"/><v>0</v></c><c r="C5"><f>SUM(C3:C4)</f><v>150000</v></c></row></sheetData><mergeCells count="1"><mergeCell ref="A1:C1"/></mergeCells><dataValidations count="1"><dataValidation type="list" sqref="B3:B4"><formula1>"Done,Pending"</formula1></dataValidation></dataValidations></worksheet>"#;
const ROOT_RELS: &str = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#;
const STYLES: &str = r#"<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><!-- kept as it is --><cellXfs count="4"><xf numFmtId="0"/><xf numFmtId="0"/><xf numFmtId="3"/><xf numFmtId="0"/></cellXfs></styleSheet>"#;

fn book() -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, text) in [
        ("[Content_Types].xml", TYPES),
        ("_rels/.rels", ROOT_RELS),
        ("xl/workbook.xml", WORKBOOK),
        ("xl/_rels/workbook.xml.rels", RELS),
        ("xl/worksheets/sheet1.xml", SHEET),
        ("xl/styles.xml", STYLES),
        ("xl/calcChain.xml", "<calcChain/>"),
    ] {
        zip.start_file(name, SimpleFileOptions::default()).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn part(bytes: &[u8], name: &str) -> Option<String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut out = String::new();
    zip.by_name(name).ok()?.read_to_string(&mut out).unwrap();
    Some(out)
}

fn change(cell: &str, value: NewValue) -> CellChange {
    CellChange {
        sheet: "costs".into(),
        cell: cell.into(),
        value,
    }
}

fn read(bytes: &[u8]) -> Vec<FormulaSheet> {
    read_formulas(bytes, &Limits::default(), &FormulaCaps::default()).unwrap()
}

fn at(s: &[FormulaSheet], row: u32, col: u32) -> Option<&hq_convert::ingest::FormulaCell> {
    s[0].cells.iter().find(|c| c.row == row && c.col == col)
}

#[test]
fn a_changed_cell_keeps_its_style_and_the_rest_of_the_file_is_untouched() {
    let done = patch_workbook(&book(), &[change("C3", NewValue::Number(175000.0))]).unwrap();
    let sheet = part(&done.bytes, "xl/worksheets/sheet1.xml").unwrap();
    // The cell, and the saved results of the two formulas that read it.
    assert_eq!(
        sheet,
        SHEET
            .replace(
                r#"<c r="C3" s="2"><v>150000</v></c>"#,
                r#"<c r="C3" s="2"><v>175000</v></c>"#
            )
            .replace("C3*2</f><v>300000</v>", "C3*2</f><v>350000</v>")
            .replace("SUM(C3:C4)</f><v>150000</v>", "SUM(C3:C4)</f><v>175000</v>"),
        "only the cell and what reads it differ"
    );
    assert_eq!(part(&done.bytes, "xl/styles.xml").unwrap(), STYLES);
    let workbook = part(&done.bytes, "xl/workbook.xml").unwrap();
    assert!(
        workbook.contains(r#"</sheets><calcPr fullCalcOnLoad="1"/>"#),
        "{workbook}"
    );
    // No formula moved, so the chain stays.
    assert!(part(&done.bytes, "xl/calcChain.xml").is_some());
}

#[test]
fn new_cells_and_rows_go_in_their_places_and_formulas_drop_the_chain() {
    let done = patch_workbook(
        &book(),
        &[
            change("A4", NewValue::Text("Vet <& co>".into())),
            change("C4", NewValue::Number(40000.0)),
            change("B4", NewValue::Text("Pending".into())),
            change("D7", NewValue::Formula("C3+C4".into())),
            change("E3", NewValue::Bool(true)),
        ],
    )
    .unwrap();
    assert!(done.notes.is_empty(), "{:?}", done.notes);
    let cells = read(&done.bytes);
    assert_eq!(at(&cells, 3, 0).unwrap().value, "Vet <& co>");
    assert_eq!(at(&cells, 3, 2).unwrap().kind, ValueKind::Number);
    assert_eq!(at(&cells, 6, 3).unwrap().formula.as_deref(), Some("C3+C4"));
    let sheet = part(&done.bytes, "xl/worksheets/sheet1.xml").unwrap();
    assert!(sheet.contains(r#"<dimension ref="A1:E7"/>"#), "{sheet}");
    let order: Vec<usize> = [
        r#"<row r="3""#,
        r#"<row r="4""#,
        r#"<row r="5""#,
        r#"<row r="7""#,
    ]
    .iter()
    .map(|r| sheet.find(r).unwrap())
    .collect();
    assert!(order.is_sorted(), "{sheet}");
    assert!(sheet.find(r#"r="A4""#) < sheet.find(r#"r="B4""#));
    assert!(sheet.find(r#"r="B4""#) < sheet.find(r#"r="C4""#));
    assert!(part(&done.bytes, "xl/calcChain.xml").is_none());
    assert!(
        !part(&done.bytes, "xl/_rels/workbook.xml.rels")
            .unwrap()
            .contains("calcChain")
    );
    assert!(
        !part(&done.bytes, "[Content_Types].xml")
            .unwrap()
            .contains("calcChain")
    );
}

#[test]
fn what_could_damage_or_hide_is_refused_and_nothing_is_written() {
    for (cell, says) in [("B1", "merged"), ("A5", "copies"), ("ZZZ1", "not a cell")] {
        let error = patch_workbook(&book(), &[change(cell, NewValue::Number(1.0))]).unwrap_err();
        assert!(error.to_string().contains(says), "{cell}: {error}");
    }
    let mut other = change("A2", NewValue::Clear);
    other.sheet = "Nope".into();
    assert_eq!(
        patch_workbook(&book(), &[other]).unwrap_err(),
        PatchError::NoSheet("Nope".into())
    );
    assert!(patch_workbook(b"not a zip", &[change("A2", NewValue::Clear)]).is_err());
}

#[test]
fn a_value_outside_a_dropdown_is_made_but_named() {
    let done = patch_workbook(&book(), &[change("B3", NewValue::Text("Lost".into()))]).unwrap();
    assert!(done.notes[0].contains("Done, Pending"), "{:?}", done.notes);
    let done = patch_workbook(&book(), &[change("B3", NewValue::Text("pending".into()))]).unwrap();
    assert!(done.notes.is_empty(), "{:?}", done.notes);
}
