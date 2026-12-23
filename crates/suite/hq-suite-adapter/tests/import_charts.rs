//! Charts of a workbook come back as `plot` blocks over the imported cells. The workbook is made
//! by the suite's own writer, with native charts of several kinds (synthetic cells only), then
//! imported again.

use hq_suite_adapter::import::{ImportOptions, import_workbook, report_text};
use hq_suite_md::ColType;
use hq_suite_xlsx::{ChartKind, ChartSeries, ChartSpec, SheetSpec, write_xlsx_with_charts};

fn stock() -> SheetSpec {
    SheetSpec {
        heading_rows: 0,
        name: "Stock".into(),
        header: vec!["item".into(), "qty".into(), "price".into()],
        types: vec![ColType::Text, ColType::Int, ColType::Int],
        rows: vec![
            vec!["Sugar".into(), "40".into(), "15".into()],
            vec!["Salt".into(), "10".into(), "25".into()],
            vec!["Rice".into(), "30".into(), "5".into()],
        ],
    }
}

fn sales() -> SheetSpec {
    SheetSpec {
        heading_rows: 0,
        name: "Q1 sales".into(),
        header: vec!["month".into(), "amount".into()],
        types: vec![ColType::Text, ColType::Int],
        rows: vec![
            vec!["Jan".into(), "100".into()],
            vec!["Feb".into(), "120".into()],
        ],
    }
}

fn chart(
    sheet: usize,
    kind: ChartKind,
    title: &str,
    cols: &[(&str, u32, &[f64])],
    labels: &[&str],
) -> ChartSpec {
    ChartSpec {
        sheet,
        kind,
        title: Some(title.into()),
        x_col: 0,
        labels: labels.iter().map(|s| s.to_string()).collect(),
        series: cols
            .iter()
            .map(|(n, c, v)| ChartSeries {
                name: n.to_string(),
                col: *c,
                values: v.to_vec(),
            })
            .collect(),
        first_row: 2,
        x_title: None,
        y_title: None,
    }
}

fn import(
    charts: &[ChartSpec],
) -> (
    tempfile::TempDir,
    hq_suite_adapter::import::ImportReport,
    String,
) {
    let dir = tempfile::tempdir().unwrap();
    let vault = dir.path().join("vault");
    std::fs::create_dir_all(&vault).unwrap();
    let (bytes, _) = write_xlsx_with_charts(&[stock(), sales()], charts).unwrap();
    let file = dir.path().join("book.xlsx");
    std::fs::write(&file, bytes).unwrap();
    let report = import_workbook(&vault, &file, &ImportOptions::default()).unwrap();
    let note = std::fs::read_to_string(vault.join(&report.path)).unwrap();
    (dir, report, note)
}

#[test]
fn a_chart_comes_back_as_a_plot_over_the_cells_it_read() {
    let bar = chart(
        0,
        ChartKind::Bar,
        "Stock by item",
        &[("qty", 1, &[40.0, 10.0, 30.0])],
        &["Sugar", "Salt", "Rice"],
    );
    let (_dir, report, note) = import(&[bar]);
    assert_eq!((report.charts_found, report.charts_kept), (1, 1), "{note}");
    assert!(
        note.contains("```plot type=bar from=\"A1:B4\" x=item y=qty title=\"Stock by item\""),
        "{note}"
    );
    assert!(
        report_text(&report).contains("1 of 1 chart"),
        "{}",
        report_text(&report)
    );
}

#[test]
fn a_chart_on_another_tab_names_the_tab_and_a_two_series_chart_gives_one_plot_each() {
    let two = chart(
        0,
        ChartKind::Line,
        "Stock",
        &[
            ("qty", 1, &[40.0, 10.0, 30.0]),
            ("price", 2, &[15.0, 25.0, 5.0]),
        ],
        &["Sugar", "Salt", "Rice"],
    );
    let second = chart(
        1,
        ChartKind::Pie,
        "Share",
        &[("amount", 1, &[100.0, 120.0])],
        &["Jan", "Feb"],
    );
    let (_dir, report, note) = import(&[two, second]);
    assert_eq!((report.charts_found, report.charts_kept), (2, 2), "{note}");
    assert!(note.contains("y=qty title=\"Stock: qty\""), "{note}");
    assert!(note.contains("y=price title=\"Stock: price\""), "{note}");
    assert!(note.contains("from=\"[[book#Q1 sales]]!A1:B3\""), "{note}");
    // The plots read the cells: the note draws them, the one on the second tab included.
    let doc = hq_suite_md::Document::parse(&note);
    let drawn = hq_suite_adapter::sheets::plot_in(None, &doc, &report.path, 2).unwrap();
    assert!(
        drawn.contains("\"Jan\"") && drawn.contains("120"),
        "{drawn}"
    );
}

#[test]
fn a_chart_that_does_not_sit_over_a_header_row_is_left_out_and_counted() {
    let mut off = chart(
        0,
        ChartKind::Bar,
        "Late",
        &[("qty", 1, &[10.0, 30.0])],
        &["Salt", "Rice"],
    );
    off.first_row = 3;
    let (_dir, report, note) = import(&[off]);
    assert_eq!((report.charts_found, report.charts_kept), (1, 0), "{note}");
    assert!(!note.contains("```plot"), "{note}");
}
