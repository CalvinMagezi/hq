//! The formula-aware reader: values and formula text, under limits, refusing what could carry code.
//! Every workbook here is hand built from invented content.

use std::io::Write;
use std::time::Instant;

use hq_convert::ingest::{FormulaCaps, FormulaReadError, Limits, read_formulas};

const CT: &str = r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/></Types>"#;
const WB: &str = r#"<?xml version="1.0"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="One" sheetId="1" r:id="rId1"/><sheet name="Quiet" sheetId="2" state="hidden" r:id="rId2"/></sheets></workbook>"#;
const WB_RELS: &str = r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/></Relationships>"#;
const ROOT_RELS: &str = r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#;

fn sheet(body: &str) -> String {
    format!(
        r#"<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{body}</sheetData></worksheet>"#
    )
}

fn book(sheet1: &str, extra: &[(&str, Vec<u8>)]) -> Vec<u8> {
    book_ct(CT, sheet1, extra)
}

fn book_ct(ct: &str, sheet1: &str, extra: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let o = zip::write::SimpleFileOptions::default();
    let mut put = |name: &str, bytes: &[u8]| {
        zip.start_file(name, o).unwrap();
        zip.write_all(bytes).unwrap();
    };
    put("[Content_Types].xml", ct.as_bytes());
    put("_rels/.rels", ROOT_RELS.as_bytes());
    put("xl/workbook.xml", WB.as_bytes());
    put("xl/_rels/workbook.xml.rels", WB_RELS.as_bytes());
    put("xl/worksheets/sheet1.xml", sheet1.as_bytes());
    put(
        "xl/worksheets/sheet2.xml",
        sheet(r#"<row r="1"><c r="A1" t="inlineStr"><is><t>marker</t></is></c></row>"#).as_bytes(),
    );
    for (n, b) in extra {
        put(n, b);
    }
    zip.finish().unwrap().into_inner()
}

fn read(bytes: &[u8]) -> Result<Vec<hq_convert::ingest::FormulaSheet>, FormulaReadError> {
    read_formulas(bytes, &Limits::default(), &FormulaCaps::default())
}

fn plain() -> Vec<u8> {
    book(
        &sheet(
            r#"<row r="2"><c r="B2"><v>5</v></c><c r="C2"><f>B2*2</f><v>10</v></c><c r="D2" t="inlineStr"><is><t>=not a formula</t></is></c></row>"#,
        ),
        &[],
    )
}

#[test]
fn reads_formula_text_cached_value_and_hidden_sheets() {
    let sheets = read(&plain()).unwrap();
    assert_eq!(sheets.len(), 2);
    assert!(sheets[0].visible && !sheets[1].visible);
    assert_eq!(sheets[1].cells[0].value, "marker");
    let c = &sheets[0].cells;
    // Positions are absolute: row 2 is index 1.
    assert_eq!((c[0].row, c[0].col, c[0].value.as_str()), (1, 1, "5"));
    assert_eq!(c[1].formula.as_deref(), Some("B2*2"));
    assert_eq!(c[1].value, "10");
    assert_eq!(c[2].formula, None);
    assert_eq!(c[2].value, "=not a formula");
}

#[test]
fn a_far_stray_cell_is_refused_without_building_a_grid() {
    let t = Instant::now();
    let xml = sheet(
        r#"<row r="1"><c r="A1"><v>1</v></c></row><row r="1048576"><c r="XFD1048576"><v>1</v></c></row>"#,
    );
    assert_eq!(
        read(&book(&xml, &[])).unwrap_err(),
        FormulaReadError::TooManyRows
    );
    assert!(t.elapsed().as_secs() < 5);
}

#[test]
fn too_many_columns_and_cells_are_refused() {
    let wide = sheet(r#"<row r="1"><c r="ZZ1"><v>1</v></c></row>"#);
    assert_eq!(
        read(&book(&wide, &[])).unwrap_err(),
        FormulaReadError::TooManyColumns
    );
    let caps = FormulaCaps {
        max_cells: 2,
        ..FormulaCaps::default()
    };
    assert_eq!(
        read_formulas(&plain(), &Limits::default(), &caps).unwrap_err(),
        FormulaReadError::TooLarge
    );
}

#[test]
fn macros_external_links_and_objects_are_refused() {
    let ok = sheet(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#);
    let part = |n: &'static str| book(&ok, &[(n, b"x".to_vec())]);
    assert_eq!(
        read(&part("xl/vbaProject.bin")).unwrap_err(),
        FormulaReadError::Macros
    );
    assert_eq!(
        read(&part("xl/externalLinks/externalLink1.xml")).unwrap_err(),
        FormulaReadError::ExternalLinks
    );
    for n in [
        "xl/embeddings/oleObject1.bin",
        "xl/activeX/activeX1.xml",
        "xl/connections.xml",
    ] {
        assert_eq!(
            read(&part(n)).unwrap_err(),
            FormulaReadError::EmbeddedObjects,
            "{n}"
        );
    }
    let macro_type = CT.replace("sheet.main+xml", "sheet.macroEnabled.main+xml");
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let o = zip::write::SimpleFileOptions::default();
    for (n, b) in [
        ("[Content_Types].xml", macro_type.as_str()),
        ("_rels/.rels", ROOT_RELS),
        ("xl/workbook.xml", WB),
        ("xl/_rels/workbook.xml.rels", WB_RELS),
        ("xl/worksheets/sheet1.xml", ok.as_str()),
        ("xl/worksheets/sheet2.xml", ok.as_str()),
    ] {
        zip.start_file(n, o).unwrap();
        zip.write_all(b.as_bytes()).unwrap();
    }
    let bytes = zip.finish().unwrap().into_inner();
    assert_eq!(read(&bytes).unwrap_err(), FormulaReadError::Macros);
    let link = sheet(r#"<row r="1"><c r="A1"><f>[1]Sheet1!$A$1+1</f><v>1</v></c></row>"#);
    assert_eq!(
        read(&book(&link, &[])).unwrap_err(),
        FormulaReadError::ExternalLinks
    );
}

#[test]
fn other_formats_and_garbage_are_refused() {
    for bytes in [&b"not a zip at all"[..], b"", b"\xD0\xCF\x11\xE0 old xls"] {
        assert_eq!(read(bytes).unwrap_err(), FormulaReadError::NotXlsx);
    }
    assert_eq!(
        read(b"PK\x03\x04junk").unwrap_err(),
        FormulaReadError::NotXlsx
    );
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    zip.start_file("mimetype", stored).unwrap();
    zip.write_all(b"application/vnd.oasis.opendocument.spreadsheet")
        .unwrap();
    let ods = zip.finish().unwrap().into_inner();
    assert_eq!(read(&ods).unwrap_err(), FormulaReadError::NotXlsx);
}

#[test]
fn a_part_past_the_limit_and_too_many_entries_are_refused() {
    let big = book(
        &sheet(""),
        &[("xl/pad.bin.txt", vec![0u8; 3 * 1024 * 1024])],
    );
    let small = Limits {
        max_entry_bytes: 1024 * 1024,
        ..Limits::default()
    };
    assert_eq!(
        read_formulas(&big, &small, &FormulaCaps::default()).unwrap_err(),
        FormulaReadError::TooLarge
    );
    let few = Limits {
        max_entries: 3,
        ..Limits::default()
    };
    assert_eq!(
        read_formulas(&plain(), &few, &FormulaCaps::default()).unwrap_err(),
        FormulaReadError::TooLarge
    );
    let tiny = Limits {
        max_input_bytes: 10,
        ..Limits::default()
    };
    assert_eq!(
        read_formulas(&plain(), &tiny, &FormulaCaps::default()).unwrap_err(),
        FormulaReadError::TooLarge
    );
}

#[test]
fn truncated_xml_is_malformed_not_a_panic() {
    let cut = r#"<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1"><v>1"#;
    assert_eq!(
        read(&book(cut, &[])).unwrap_err(),
        FormulaReadError::Malformed
    );
}

#[test]
fn errors_say_nothing_about_the_content() {
    for e in [
        FormulaReadError::NotXlsx,
        FormulaReadError::Macros,
        FormulaReadError::ExternalLinks,
        FormulaReadError::EmbeddedObjects,
        FormulaReadError::TooLarge,
        FormulaReadError::TooManyRows,
        FormulaReadError::TooManyColumns,
        FormulaReadError::Malformed,
    ] {
        assert!(!e.to_string().contains('/'), "{e}");
    }
}

// ---- hostile files: nothing in the file may size an allocation or panic before our caps ----

const NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";

fn sst_book(attrs: &str, items: usize) -> Vec<u8> {
    let si = "<si><t>x</t></si>".repeat(items);
    let xml = format!(r#"<?xml version="1.0"?><sst xmlns="{NS}" {attrs}>{si}</sst>"#);
    book(
        &sheet(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#),
        &[("xl/sharedStrings.xml", xml.into_bytes())],
    )
}

fn cell_book(cell: &str) -> Vec<u8> {
    book(&sheet(&format!(r#"<row r="1">{cell}</row>"#)), &[])
}

#[test]
fn a_shared_string_count_cannot_size_an_allocation() {
    // calamine reserves `uniqueCount` entries before any cap. Values stay small enough that a
    // regression fails the assertion instead of swapping the machine.
    for v in ["500001", "5000000", "99999999999999999999"] {
        for attr in ["uniqueCount", "count"] {
            let b = sst_book(&format!(r#"{attr}="{v}""#), 0);
            assert!(b.len() < 3000);
            assert_eq!(
                read(&b).unwrap_err(),
                FormulaReadError::TooLarge,
                "{attr}={v}"
            );
        }
    }
}

#[test]
fn more_shared_strings_than_the_cell_cap_are_refused() {
    let caps = FormulaCaps {
        max_cells: 4,
        ..FormulaCaps::default()
    };
    let b = sst_book("", 10);
    assert_eq!(
        read_formulas(&b, &Limits::default(), &caps).unwrap_err(),
        FormulaReadError::TooLarge
    );
    assert!(read(&sst_book(r#"uniqueCount="3" count="3""#, 3)).is_ok());
}

#[test]
fn a_shared_formula_index_cannot_size_an_allocation() {
    // calamine resizes to `si`, so a huge value here would swap the machine if the guard broke.
    for si in ["500001", "600000", "999999"] {
        let b = cell_book(&format!(
            r#"<c r="A1"><f t="shared" si="{si}" ref="A1:A2">1</f><v>1</v></c>"#
        ));
        assert_eq!(read(&b).unwrap_err(), FormulaReadError::TooLarge, "si={si}");
    }
}

#[test]
fn shared_formulas_read_without_expansion() {
    let b = book(
        &sheet(
            r#"<row r="1"><c r="A1"><v>1</v></c><c r="B1"><f t="shared" si="0" ref="B1:B2">A1*2</f><v>2</v></c></row><row r="2"><c r="B2"><f t="shared" si="0"/><v>4</v></c></row>"#,
        ),
        &[],
    );
    let c = &read(&b).unwrap()[0].cells;
    assert_eq!(c[1].formula.as_deref(), Some("A1*2"));
    assert_eq!(c[2].value, "4");
    assert!(
        c[2].formula.is_some(),
        "a derived cell still counts as a formula"
    );
}

#[test]
fn hostile_cell_references_are_refused_not_panicked_on() {
    for cell in [
        r#"<c r="ZZZZZZZZZZZZ1"><v>1</v></c>"#,
        r#"<c r="A99999999999"><v>1</v></c>"#,
        r#"<c r="A1&#49;"><v>1</v></c>"#,
        r#"<c r="A1"><f t="shared" si="0" ref="B9:A1">1</f><v>1</v></c>"#,
        r#"<c r="A1"><f t="shared" si="0" ref="A1:ZZZZZZZZZZ9">1</f><v>1</v></c>"#,
    ] {
        assert_eq!(
            read(&cell_book(cell)).unwrap_err(),
            FormulaReadError::Malformed,
            "{cell}"
        );
    }
    let row = sheet(r#"<row r="99999999999"><c r="A1"><v>1</v></c></row>"#);
    assert_eq!(
        read(&book(&row, &[])).unwrap_err(),
        FormulaReadError::Malformed
    );
    let dim = format!(
        r#"<?xml version="1.0"?><worksheet xmlns="{NS}"><dimension ref="A5:A1"/><sheetData/></worksheet>"#
    );
    assert_eq!(
        read(&book(&dim, &[])).unwrap_err(),
        FormulaReadError::Malformed
    );
}

#[test]
fn a_style_table_past_its_cap_is_refused() {
    let xfs = "<xf numFmtId=\"0\"/>".repeat(70_000);
    let styles = format!(
        r#"<?xml version="1.0"?><styleSheet xmlns="{NS}"><cellXfs>{xfs}</cellXfs></styleSheet>"#
    );
    let b = book(
        &sheet(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#),
        &[("xl/styles.xml", styles.into_bytes())],
    );
    assert_eq!(read(&b).unwrap_err(), FormulaReadError::TooLarge);
}

#[test]
fn a_hostile_attribute_is_found_by_content_not_by_part_name() {
    let xml = format!(r#"<?xml version="1.0"?><sst xmlns="{NS}" uniqueCount="5000000"></sst>"#);
    let b = book(&sheet(""), &[("xl/anything/odd.XML", xml.into_bytes())]);
    assert_eq!(read(&b).unwrap_err(), FormulaReadError::TooLarge);
}

#[test]
fn doctypes_and_utf16_parts_are_refused() {
    let dtd = format!(
        r#"<?xml version="1.0"?><!DOCTYPE x [<!ENTITY a "b">]><worksheet xmlns="{NS}"><sheetData/></worksheet>"#
    );
    assert_eq!(
        read(&book(&dtd, &[])).unwrap_err(),
        FormulaReadError::Malformed
    );
    let mut u16 = vec![0xFF, 0xFE];
    for ch in sheet("").encode_utf16() {
        u16.extend(ch.to_le_bytes());
    }
    let b = book("", &[]);
    drop(b);
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let o = zip::write::SimpleFileOptions::default();
    for (n, bytes) in [
        ("[Content_Types].xml", CT.as_bytes().to_vec()),
        ("_rels/.rels", ROOT_RELS.as_bytes().to_vec()),
        ("xl/workbook.xml", WB.as_bytes().to_vec()),
        ("xl/_rels/workbook.xml.rels", WB_RELS.as_bytes().to_vec()),
        ("xl/worksheets/sheet1.xml", u16.clone()),
        ("xl/worksheets/sheet2.xml", u16),
    ] {
        zip.start_file(n, o).unwrap();
        zip.write_all(&bytes).unwrap();
    }
    let bytes = zip.finish().unwrap().into_inner();
    assert_eq!(read(&bytes).unwrap_err(), FormulaReadError::Malformed);
}

fn ct_with(extra: &str) -> String {
    CT.replace("</Types>", &format!("{extra}</Types>"))
}

#[test]
fn content_types_and_relationship_types_decide_what_a_part_is() {
    let ok = sheet(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#);
    // (a) a macro project stored under an innocent name.
    let a = book_ct(
        &ct_with(
            r#"<Override PartName="/xl/media/image9.png" ContentType="application/vnd.ms-office.vbaProject"/>"#,
        ),
        &ok,
        &[("xl/media/image9.png", b"x".to_vec())],
    );
    assert_eq!(read(&a).unwrap_err(), FormulaReadError::Macros);
    // (b) an OLE object under an innocent name.
    let b = book_ct(
        &ct_with(
            r#"<Override PartName="/xl/objects/o1.bin" ContentType="application/vnd.openxmlformats-officedocument.oleObject"/>"#,
        ),
        &ok,
        &[("xl/objects/o1.bin", b"x".to_vec())],
    );
    assert_eq!(read(&b).unwrap_err(), FormulaReadError::EmbeddedObjects);
    // relationship types, with no content type to give them away.
    for (ty, want) in [
        ("vbaProject", FormulaReadError::Macros),
        ("oleObject", FormulaReadError::EmbeddedObjects),
        ("package", FormulaReadError::EmbeddedObjects),
        ("externalLink", FormulaReadError::ExternalLinks),
    ] {
        let rels = format!(
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="r1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/{ty}" Target="../media/x.dat"/></Relationships>"#
        );
        let bytes = book(
            &ok,
            &[("xl/worksheets/_rels/sheet1.xml.rels", rels.into_bytes())],
        );
        assert_eq!(read(&bytes).unwrap_err(), want, "{ty}");
    }
}

#[test]
fn backslash_part_names_are_judged_like_slashes() {
    let ok = sheet(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#);
    for (n, want) in [
        (
            "xl\\externalLinks\\externalLink1.xml",
            FormulaReadError::ExternalLinks,
        ),
        ("xl\\vbaProject.bin", FormulaReadError::Macros),
        ("xl\\embeddings\\o.bin", FormulaReadError::EmbeddedObjects),
    ] {
        assert_eq!(
            read(&book(&ok, &[(n, b"x".to_vec())])).unwrap_err(),
            want,
            "{n}"
        );
    }
}

#[test]
fn an_external_relationship_is_refused_hyperlinks_included() {
    let ok = sheet(r#"<row r="1"><c r="A1"><v>1</v></c></row>"#);
    for ty in ["hyperlink", "oleObject", "image"] {
        let rels = format!(
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="r1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/{ty}" Target="https://example.com/x" TargetMode="External"/></Relationships>"#
        );
        let bytes = book(
            &ok,
            &[("xl/worksheets/_rels/sheet1.xml.rels", rels.into_bytes())],
        );
        assert!(read(&bytes).is_err(), "{ty}");
    }
    let rels = r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="r1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.com/x" TargetMode="External"/></Relationships>"#;
    let bytes = book(
        &ok,
        &[(
            "xl/worksheets/_rels/sheet1.xml.rels",
            rels.as_bytes().to_vec(),
        )],
    );
    assert_eq!(read(&bytes).unwrap_err(), FormulaReadError::ExternalLinks);
}

#[test]
fn a_repeated_attribute_is_refused_because_the_reader_keeps_the_last_one() {
    for cell in [
        r#"<c r="A1" r="ZZZZ99999999999"><v>1</v></c>"#,
        r#"<c r="A1"><f t="shared" si="1" si="600000" ref="A1:A2">1</f><v>1</v></c>"#,
        r#"<c r="A1"><f t="shared" si="1" ref="A1:A2" ref="B9:A1">1</f><v>1</v></c>"#,
    ] {
        assert_eq!(
            read(&cell_book(cell)).unwrap_err(),
            FormulaReadError::Malformed,
            "{cell}"
        );
    }
}

#[test]
fn shared_cells_are_flagged_and_plain_ones_are_not() {
    let b = book(
        &sheet(
            r#"<row r="1"><c r="A1"><f>1+1</f><v>2</v></c><c r="B1"><f t="shared" si="0" ref="B1:B2">A1*2</f><v>2</v></c></row><row r="2"><c r="B2"><f t="shared" si="0"/><v>4</v></c></row>"#,
        ),
        &[],
    );
    let c = &read(&b).unwrap()[0].cells;
    assert!(!c[0].shared);
    assert!(c[1].shared && c[2].shared);
}

#[test]
fn an_orphan_shared_follower_is_a_flagged_formula_not_a_plain_cell() {
    let b = cell_book(r#"<c r="A1"><f t="shared" si="3"/><v>7</v></c>"#);
    let c = &read(&b).unwrap()[0].cells[0];
    assert!(c.shared);
    assert_eq!(c.formula.as_deref(), Some(""));
    assert_eq!(c.value, "7");
}

#[test]
fn a_repeated_si_attribute_is_refused() {
    let b = cell_book(r#"<c r="A1"><f t="shared" si="0" si="999999" ref="A1:A2">1</f></c>"#);
    assert!(read(&b).is_err());
}

// ---- text size: one long shared string used by many cells must not be copied without a bound ----

fn small_text_caps(max_cell_chars: usize, max_text_bytes: usize) -> FormulaCaps {
    FormulaCaps {
        max_cell_chars,
        max_text_bytes,
        ..FormulaCaps::default()
    }
}

/// A shared string of `len` characters, referenced by `cells` cells in column A.
fn shared_text_book(len: usize, cells: usize) -> Vec<u8> {
    let sst = format!(
        r#"<?xml version="1.0"?><sst xmlns="{NS}" count="{cells}" uniqueCount="1"><si><t>{}</t></si></sst>"#,
        "a".repeat(len)
    );
    let rows: String = (1..=cells)
        .map(|r| format!(r#"<row r="{r}"><c r="A{r}" t="s"><v>0</v></c></row>"#))
        .collect();
    book(&sheet(&rows), &[("xl/sharedStrings.xml", sst.into_bytes())])
}

#[test]
fn one_cell_over_the_character_cap_is_refused() {
    let caps = small_text_caps(10, 1000);
    let at = shared_text_book(10, 1);
    assert!(read_formulas(&at, &Limits::default(), &caps).is_ok());
    let over = shared_text_book(11, 1);
    assert_eq!(
        read_formulas(&over, &Limits::default(), &caps).unwrap_err(),
        FormulaReadError::TooLarge
    );
}

#[test]
fn many_cells_sharing_one_string_hit_the_text_budget() {
    // 3 cells of 10 bytes fit a 30 byte budget; a fourth does not (the marker sheet adds 6 more).
    let caps = small_text_caps(10, 36);
    assert!(read_formulas(&shared_text_book(10, 3), &Limits::default(), &caps).is_ok());
    assert_eq!(
        read_formulas(&shared_text_book(10, 4), &Limits::default(), &caps).unwrap_err(),
        FormulaReadError::TooLarge
    );
}

#[test]
fn formula_text_counts_towards_the_budget() {
    let caps = small_text_caps(100, 20);
    let b = cell_book(r#"<c r="A1"><f>AAAAAAAAAAAAAAAAAAAAAAAAAAAAAA</f><v>1</v></c>"#);
    assert_eq!(
        read_formulas(&b, &Limits::default(), &caps).unwrap_err(),
        FormulaReadError::TooLarge
    );
}

#[test]
fn the_default_caps_are_excels_cell_limit_and_a_32_mib_budget() {
    let c = FormulaCaps::default();
    assert_eq!(
        (c.max_cell_chars, c.max_text_bytes),
        (32_767, 32 * 1024 * 1024)
    );
}
