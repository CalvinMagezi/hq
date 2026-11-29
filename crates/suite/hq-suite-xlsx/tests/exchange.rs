//! The exchange writer: hidden id column, owners, protection, hidden marker sheet.

use std::io::Read;

use hq_suite_md::ColType;
use hq_suite_xlsx::{ExchangeSheet, write_exchange};

fn sheet() -> ExchangeSheet {
    ExchangeSheet {
        name: "Ledger".into(),
        header: vec!["status".into(), "customer".into(), "amount".into()],
        types: vec![ColType::Text, ColType::Text, ColType::Money("ugx".into())],
        person_cols: vec![false, true, true],
        ids: vec!["r1".into(), "r2".into()],
        rows: vec![
            vec!["draft".into(), "=1+1".into(), "1,500".into()],
            vec!["draft".into(), "@SUM(A1)".into(), "20".into()],
        ],
        marker_sheet: "_hq".into(),
        marker_lines: vec!["magic".into(), "fileid".into(), "layout".into()],
    }
}

fn part(bytes: &[u8], name: &str) -> String {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut s = String::new();
    zip.by_name(name).unwrap().read_to_string(&mut s).unwrap();
    s
}

#[test]
fn publish_writes_hidden_id_column() {
    let (bytes, _) = write_exchange(&sheet()).unwrap();
    let xml = part(&bytes, "xl/worksheets/sheet1.xml");
    assert!(xml.contains(r#"<col min="1" max="1" width="0" hidden="1""#));
    assert!(xml.contains(">_id<") && xml.contains(">r1<") && xml.contains(">r2<"));
    assert!(!xml.contains(r#"<col min="2" max="2" width="0""#));
}

#[test]
fn publish_marks_hq_columns_protected_and_person_columns_unlocked() {
    let (bytes, _) = write_exchange(&sheet()).unwrap();
    let sheet_xml = part(&bytes, "xl/worksheets/sheet1.xml");
    assert!(sheet_xml.contains("<sheetProtection sheet=\"1\""));
    assert!(!sheet_xml.contains("password"));
    let styles = part(&bytes, "xl/styles.xml");
    assert!(styles.contains(r#"<protection locked="0"/>"#));
    // Column B is HQ's (locked, default style); C and D carry the unlocked default style.
    assert!(!sheet_xml.contains(r#"<col min="2" max="2" width="8" style"#));
    assert!(sheet_xml.contains(r#"<col min="3" max="3""#));
    let col3 = sheet_xml.split(r#"<col min="3""#).nth(1).unwrap();
    assert!(col3.split("/>").next().unwrap().contains("style="));
}

#[test]
fn publish_writes_marker_sheet_hidden() {
    let (bytes, _) = write_exchange(&sheet()).unwrap();
    let wb = part(&bytes, "xl/workbook.xml");
    assert!(wb.contains(r#"<sheet name="_hq" sheetId="2" state="hidden""#));
    assert!(!wb.contains(r#"name="Ledger" sheetId="1" state"#));
    let marker = part(&bytes, "xl/worksheets/sheet2.xml");
    for t in ["magic", "fileid", "layout"] {
        assert!(marker.contains(&format!(">{t}<")));
    }
}

#[test]
fn ledger_text_never_becomes_a_formula() {
    let (bytes, report) = write_exchange(&sheet()).unwrap();
    let xml = part(&bytes, "xl/worksheets/sheet1.xml");
    assert!(!xml.contains("<f>"));
    assert_eq!(report.formulas, 0);
    assert!(xml.contains(">=1+1<") && xml.contains(">@SUM(A1)<"));
    for lead in ["=", "+", "-", "@", "\t", "\r"] {
        let mut s = sheet();
        s.rows[0][1] = format!("{lead}cmd");
        let (b, _) = write_exchange(&s).unwrap();
        assert!(!part(&b, "xl/worksheets/sheet1.xml").contains("<f>"));
    }
}

#[test]
fn a_sheet_that_does_not_line_up_is_refused() {
    let mut s = sheet();
    s.ids.pop();
    assert!(write_exchange(&s).is_err());
}

#[test]
fn debug_prints_counts_never_text() {
    let s = sheet();
    let shown = format!("{s:?}");
    for secret in ["=1+1", "@SUM(A1)", "r1", "fileid", "customer", "Ledger"] {
        assert!(!shown.contains(secret), "{secret} leaked: {shown}");
    }
    assert!(shown.contains("rows: 2"));
}
