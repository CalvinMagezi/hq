//! A workbook with a title above its column names (a very common hand-made shape) must keep its
//! numbers as numbers through an import and a new export (synthetic cells only).

use hq_convert::ingest::{FormulaCaps, Limits, ValueKind, read_formulas};
use hq_suite_adapter::author::export_note;
use hq_suite_adapter::import::{ImportOptions, import_workbook};
use hq_suite_md::ColType;
use hq_suite_xlsx::{SheetSpec, write_xlsx};

#[test]
fn a_title_above_the_column_names_does_not_turn_the_numbers_into_text() {
    let dir = tempfile::tempdir().unwrap();
    let vault = dir.path().join("vault");
    std::fs::create_dir_all(&vault).unwrap();
    let row = |a: &str, b: &str, c: &str| vec![a.to_string(), b.to_string(), c.to_string()];
    let (bytes, _) = write_xlsx(&[SheetSpec {
        name: "Costs".into(),
        header: row("Farm costs, March", "", ""),
        types: vec![ColType::Text, ColType::Int, ColType::Int],
        rows: vec![
            row("Item", "Qty", "Cost"),
            row("Feed", "3", "150000"),
            row("Vet", "1", "40000"),
            row("Total", "", "=SUM(C3:C4)"),
        ],
        heading_rows: 1,
    }])
    .unwrap();
    let file = dir.path().join("costs.xlsx");
    std::fs::write(&file, bytes).unwrap();

    let report = import_workbook(&vault, &file, &ImportOptions::default()).unwrap();
    let note = std::fs::read_to_string(vault.join(&report.path)).unwrap();
    assert!(note.contains(r#"types="text,int,num" head=2"#), "{note}");

    let out = dir.path().join("again.xlsx");
    let exported = export_note(&vault, &report.path, "xlsx", &out).unwrap();
    assert!(
        !exported.warnings.iter().any(|w| w.contains("not a number")),
        "{:?}",
        exported.warnings
    );
    let book = read_formulas(
        &std::fs::read(&out).unwrap(),
        &Limits::default(),
        &FormulaCaps::default(),
    )
    .unwrap();
    let kind = |row, col| {
        book[0]
            .cells
            .iter()
            .find(|c| c.row == row && c.col == col)
            .map(|c| c.kind)
    };
    assert_eq!(kind(1, 1), Some(ValueKind::Text), "the column name");
    assert_eq!(kind(2, 1), Some(ValueKind::Number));
    assert_eq!(kind(2, 2), Some(ValueKind::Number));
    assert_eq!(kind(3, 2), Some(ValueKind::Number));
}
