use std::io::Read;

use hq_convert::ingest::{ConvertOptions, LossKind, OcrMode, convert_bytes};
use hq_suite_md::ColType;

use super::*;

fn stock_sheet() -> SheetSpec {
    SheetSpec {
        heading_rows: 0,
        name: "Stock".into(),
        header: vec![
            "item".into(),
            "qty".into(),
            "price".into(),
            "total".into(),
            "share".into(),
            "on".into(),
        ],
        types: vec![
            ColType::Text,
            ColType::Int,
            ColType::Money("ugx".into()),
            ColType::Money("ugx".into()),
            ColType::Pct,
            ColType::Date,
        ],
        rows: vec![
            vec![
                "Sugar".into(),
                "40".into(),
                "4,200".into(),
                "=B2*C2".into(),
                "9.5%".into(),
                "2026-11-18".into(),
            ],
            vec![
                "Salt".into(),
                "10".into(),
                "1500".into(),
                "=B3*C3".into(),
                "0.25".into(),
                "2026-11-19".into(),
            ],
            vec![
                "Total".into(),
                "=SUM(B2:B3)".into(),
                "".into(),
                "=SUM(D2:D3)".into(),
                "".into(),
                "".into(),
            ],
        ],
    }
}

fn part(bytes: &[u8], name: &str) -> String {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut s = String::new();
    z.by_name(name).unwrap().read_to_string(&mut s).unwrap();
    s
}

const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";

fn opts() -> ConvertOptions {
    ConvertOptions {
        ocr: OcrMode::Off,
        external_office: false,
        ..ConvertOptions::default()
    }
}

#[test]
fn every_part_is_well_formed_xml() {
    let (bytes, _) = write_xlsx(&[stock_sheet()]).unwrap();
    for name in [
        "[Content_Types].xml",
        "_rels/.rels",
        "xl/workbook.xml",
        "xl/_rels/workbook.xml.rels",
        "xl/styles.xml",
        "xl/worksheets/sheet1.xml",
    ] {
        roxmltree::Document::parse(&part(&bytes, name)).unwrap_or_else(|e| panic!("{name}: {e}"));
    }
}

#[test]
fn formulas_are_real_and_carry_their_calculated_values() {
    let (bytes, report) = write_xlsx(&[stock_sheet()]).unwrap();
    assert_eq!((report.formulas, report.formulas_as_text), (4, 0));
    let sheet = part(&bytes, "xl/worksheets/sheet1.xml");
    assert!(
        sheet.contains(r#"<c r="D2" s="#) && sheet.contains("<f>B2*C2</f><v>168000</v>"),
        "{sheet}"
    );
    assert!(sheet.contains("<f>SUM(D2:D3)</f><v>183000</v>"), "{sheet}");
    assert!(part(&bytes, "xl/workbook.xml").contains(r#"fullCalcOnLoad="1""#));
}

#[test]
fn types_become_number_formats_and_date_serials() {
    let (bytes, _) = write_xlsx(&[stock_sheet()]).unwrap();
    let styles = part(&bytes, "xl/styles.xml");
    for code in ["&quot;UGX&quot; #,##0", "0.0%", "yyyy-mm-dd", "#,##0"] {
        assert!(styles.contains(code), "{code}: {styles}");
    }
    let sheet = part(&bytes, "xl/worksheets/sheet1.xml");
    // 2026-11-18 is serial 46344; 9.5% is stored as 0.095; 4,200 as 4200.
    assert!(sheet.contains("<v>46344</v>"), "{sheet}");
    assert!(
        sheet.contains("<v>0.095</v>") && sheet.contains("<v>4200</v>"),
        "{sheet}"
    );
    assert!(sheet.contains(r#"state="frozen""#));
}

#[test]
fn a_long_table_prints_its_header_on_every_page_and_words_keep_clear_of_figures() {
    let long = "A note that runs on well past the widest a column is allowed to grow to.";
    let spec = SheetSpec {
        heading_rows: 0,
        name: "Sam's ledger".into(),
        header: vec!["on".into(), "amount".into(), "note".into(), "n".into()],
        types: vec![
            ColType::Date,
            ColType::Money("ugx".into()),
            ColType::Text,
            ColType::Num,
        ],
        rows: vec![
            vec![
                "2026-11-04".into(),
                "-500".into(),
                "Salt".into(),
                "2.5".into(),
            ],
            vec!["2026-11-05".into(), "900".into(), long.into(), "3".into()],
        ],
    };
    let (bytes, _) = write_xlsx(&[spec]).unwrap();
    let book = part(&bytes, "xl/workbook.xml");
    assert!(
        book.contains(r#"localSheetId="0">'Sam''s ledger'!$1:$1</definedName>"#),
        "{book}"
    );
    let styles = part(&bytes, "xl/styles.xml");
    assert!(
        styles.contains("&quot;UGX&quot; #,##0;&quot;UGX&quot; -#,##0"),
        "{styles}"
    );
    let doc = roxmltree::Document::parse(&styles).unwrap();
    let xfs: Vec<_> = doc
        .descendants()
        .find(|n| n.has_tag_name((MAIN, "cellXfs")))
        .unwrap()
        .children()
        .collect();
    let sheet = part(&bytes, "xl/worksheets/sheet1.xml");
    let sheet = roxmltree::Document::parse(&sheet).unwrap();
    let align = |at: &str| {
        let cell = sheet
            .descendants()
            .find(|n| n.attribute("r") == Some(at) && n.has_tag_name((MAIN, "c")))
            .unwrap();
        let i: usize = cell.attribute("s").unwrap().parse().unwrap();
        let a = xfs[i].first_element_child().unwrap();
        (
            a.attribute("horizontal").unwrap_or("").to_string(),
            a.attribute("indent").is_some(),
            a.attribute("wrapText").is_some(),
        )
    };
    assert_eq!(align("A2"), ("left".into(), true, false));
    assert_eq!(align("B2"), (String::new(), false, false));
    assert_eq!(align("C2"), ("left".into(), true, false));
    assert_eq!(align("C3"), ("left".into(), true, true));
    assert_eq!(align("A1").0, "left");
    assert_eq!(align("B1").0, "right");
}

#[test]
fn a_date_held_as_a_serial_is_still_a_date_and_a_total_label_is_not_a_fault() {
    // An imported workbook holds its dates as spreadsheet serials, and a total row labels itself
    // in the first column, which may be the date column.
    let sheet = SheetSpec {
        heading_rows: 0,
        name: "Ledger".into(),
        header: vec!["on".into(), "amount".into()],
        types: vec![ColType::Date, ColType::Int],
        rows: vec![
            vec!["46329".into(), "100".into()],
            vec!["2026-11-04".into(), "200".into()],
            vec!["Total".into(), "=SUM(B2:B3)".into()],
        ],
    };
    let (bytes, report) = write_xlsx(&[sheet]).unwrap();
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    let xml = part(&bytes, "xl/worksheets/sheet1.xml");
    assert!(
        xml.contains("<v>46329</v>") && xml.contains("<v>46330</v>"),
        "{xml}"
    );
    assert!(
        !xml.contains(">46329</t>"),
        "the serial is a number, not text: {xml}"
    );
}

#[test]
fn hostile_and_unknown_formulas_are_written_as_text() {
    let mut s = stock_sheet();
    s.rows.push(vec![
        r#"=HYPERLINK("http://example.com","x")"#.into(),
        "=cmd|' /C calc'!A0".into(),
        "=WEBSERVICE(\"http://example.com\")".into(),
        "=[1]Sheet1!A1".into(),
        "=SUM(".into(),
        "=1+1".into(),
    ]);
    let (bytes, report) = write_xlsx(&[s]).unwrap();
    assert_eq!(report.formulas_as_text, 5, "{report:?}");
    let sheet = part(&bytes, "xl/worksheets/sheet1.xml");
    for bad in ["HYPERLINK", "cmd|", "WEBSERVICE", "[1]"] {
        let at = sheet.find(bad).unwrap_or_else(|| panic!("{bad} missing"));
        let before = &sheet[..at];
        assert!(
            before
                .rfind("<f>")
                .is_none_or(|f| f < before.rfind("<c ").unwrap()),
            "{bad} is inside a formula"
        );
    }
    assert!(sheet.contains("<f>1+1</f>"));
    assert!(report.fidelity_line().contains("saved as text"));
}

#[test]
fn the_safety_check_reads_function_names_not_text_in_quotes() {
    assert!(formula_is_safe("SUM(A1:A3)"));
    assert!(formula_is_safe(r#"IF(A1>0,"HYPERLINK(","x")"#));
    assert!(formula_is_safe("A1*2"));
    assert!(!formula_is_safe("HYPERLINK(A1)"));
    assert!(!formula_is_safe("MyMacro(1)"));
    assert!(!formula_is_safe("'[x.xlsx]Sheet'!A1"));
}

#[test]
fn sheet_names_are_made_legal_and_unique() {
    let a = SheetSpec {
        heading_rows: 0,
        name: "A/B:C?".into(),
        header: vec!["x".into()],
        types: vec![],
        rows: vec![],
    };
    let b = SheetSpec {
        heading_rows: 0,
        name: "a-b-c-".into(),
        ..a.clone()
    };
    let long = SheetSpec {
        heading_rows: 0,
        name: "x".repeat(40),
        ..a.clone()
    };
    let (bytes, _) = write_xlsx(&[a, b, long]).unwrap();
    let wb = part(&bytes, "xl/workbook.xml");
    assert!(
        wb.contains(r#"name="A-B-C-""#) && wb.contains(r#"name="a-b-c- 2""#),
        "{wb}"
    );
    assert!(!wb.contains(&"x".repeat(32)));
    assert!(write_xlsx(&[]).is_err());
}

#[tokio::test]
async fn the_importer_reads_the_file_back_with_its_values_and_formulas() {
    let (bytes, _) = write_xlsx(&[stock_sheet()]).unwrap();
    let done = convert_bytes(bytes, "xlsx", None, &opts()).await.unwrap();
    for want in [
        "| Sugar | 40 | UGX 4,200 | UGX 168,000 | 9.5% | 2026-11-18 |",
        "| Total | 50 |",
    ] {
        assert!(done.markdown.contains(want), "{want}:\n{}", done.markdown);
    }
    let formulas = done
        .report
        .warnings
        .iter()
        .find(|w| w.kind == LossKind::FormulasShownAsValues);
    assert!(
        formulas.is_some_and(|w| w.detail.starts_with("4 formulas")),
        "{:?}",
        done.report.warnings
    );
}

fn stock_chart(kind: ChartKind, series: usize) -> ChartSpec {
    ChartSpec {
        sheet: 0,
        kind,
        title: Some("Stock <by> item".into()),
        x_col: 0,
        labels: vec!["Sugar".into(), "Salt".into()],
        series: (0..series)
            .map(|i| ChartSeries {
                name: if i == 0 { "qty".into() } else { "price".into() },
                col: 1 + i as u32,
                values: vec![40.0, 10.0],
            })
            .collect(),
        first_row: 2,
        x_title: Some("item".into()),
        y_title: Some("qty".into()),
    }
}

#[test]
fn a_chart_becomes_native_parts_that_are_wired_together() {
    let charts = [
        stock_chart(ChartKind::Bar, 2),
        stock_chart(ChartKind::Pie, 1),
    ];
    let (bytes, report) = write_xlsx_with_charts(&[stock_sheet()], &charts).unwrap();
    assert_eq!(report.charts, 2);
    assert!(
        report
            .fidelity_line()
            .contains("2 charts kept as native charts")
    );
    for name in [
        "[Content_Types].xml",
        "xl/worksheets/sheet1.xml",
        "xl/worksheets/_rels/sheet1.xml.rels",
        "xl/drawings/drawing1.xml",
        "xl/drawings/_rels/drawing1.xml.rels",
        "xl/charts/chart1.xml",
        "xl/charts/chart2.xml",
    ] {
        roxmltree::Document::parse(&part(&bytes, name)).unwrap_or_else(|e| panic!("{name}: {e}"));
    }
    let types = part(&bytes, "[Content_Types].xml");
    assert!(types.contains("/xl/drawings/drawing1.xml") && types.contains("/xl/charts/chart2.xml"));
    assert!(part(&bytes, "xl/worksheets/sheet1.xml").contains(r#"<drawing r:id="rId1"/>"#));
    let bar = part(&bytes, "xl/charts/chart1.xml");
    // The series read the sheet's own cells, with the title escaped.
    assert!(
        bar.contains("'Stock'!$B$2:$B$3") && bar.contains("'Stock'!$A$2:$A$3"),
        "{bar}"
    );
    assert!(
        bar.contains("'Stock'!$B$1:$B$1") && bar.contains("Stock &lt;by&gt; item"),
        "{bar}"
    );
    assert!(part(&bytes, "xl/charts/chart2.xml").contains("c:pieChart"));
}

#[test]
fn a_chart_that_cannot_be_drawn_is_left_out_not_half_written() {
    let mut short = stock_chart(ChartKind::Line, 1);
    short.series[0].values.pop();
    let two_pie = stock_chart(ChartKind::Pie, 2);
    let mut elsewhere = stock_chart(ChartKind::Bar, 1);
    elsewhere.sheet = 5;
    let (bytes, report) =
        write_xlsx_with_charts(&[stock_sheet()], &[short, two_pie, elsewhere]).unwrap();
    assert_eq!(report.charts, 0);
    assert!(
        report
            .fidelity_line()
            .contains("Charts and pictures are not included")
    );
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
    assert!(z.by_name("xl/charts/chart1.xml").is_err());
}

#[test]
fn a_sheet_name_with_a_quote_is_quoted_in_the_chart_reference() {
    let mut s = stock_sheet();
    s.name = "Bob's stock".into();
    let (bytes, _) = write_xlsx_with_charts(&[s], &[stock_chart(ChartKind::Line, 1)]).unwrap();
    assert!(part(&bytes, "xl/charts/chart1.xml").contains("'Bob''s stock'!$B$2:$B$3"));
}

#[tokio::test]
async fn the_importer_still_reads_a_workbook_that_has_charts() {
    let (bytes, _) =
        write_xlsx_with_charts(&[stock_sheet()], &[stock_chart(ChartKind::Bar, 1)]).unwrap();
    let done = convert_bytes(bytes, "xlsx", None, &opts()).await.unwrap();
    assert!(
        done.markdown.contains("| Sugar | 40 |"),
        "{}",
        done.markdown
    );
}

#[test]
fn area_stacked_and_scatter_charts_are_well_formed_parts_of_the_right_kind() {
    let mut scatter = stock_chart(ChartKind::Scatter, 1);
    scatter.labels = vec!["1.5".into(), "20".into()];
    let charts = [
        stock_chart(ChartKind::Area, 2),
        stock_chart(ChartKind::StackedBar, 2),
        scatter,
    ];
    let (bytes, report) = write_xlsx_with_charts(&[stock_sheet()], &charts).unwrap();
    assert_eq!(report.charts, 3);
    for n in 1..=3 {
        let name = format!("xl/charts/chart{n}.xml");
        roxmltree::Document::parse(&part(&bytes, &name)).unwrap_or_else(|e| panic!("{name}: {e}"));
    }
    let area = part(&bytes, "xl/charts/chart1.xml");
    assert!(
        area.contains("<c:areaChart>") && area.contains("<c:catAx>"),
        "{area}"
    );
    let stacked = part(&bytes, "xl/charts/chart2.xml");
    assert!(
        stacked.contains(r#"<c:grouping val="stacked"/>"#)
            && stacked.contains(r#"<c:overlap val="100"/>"#),
        "{stacked}"
    );
    let xy = part(&bytes, "xl/charts/chart3.xml");
    assert!(
        xy.contains("<c:scatterChart>")
            && xy.contains("<c:xVal>")
            && xy.contains("<c:yVal>")
            && xy.contains("<c:v>1.5</c:v>")
            && !xy.contains("<c:catAx>"),
        "{xy}"
    );
}

#[test]
fn a_scatter_chart_whose_x_is_not_a_number_is_left_out() {
    let words = stock_chart(ChartKind::Scatter, 1);
    let (_, report) = write_xlsx_with_charts(&[stock_sheet()], &[words]).unwrap();
    assert_eq!(report.charts, 0);
}

#[test]
fn today_is_written_as_a_formula_with_no_saved_value() {
    let sheet = SheetSpec {
        heading_rows: 0,
        name: "Cal".into(),
        header: vec!["due".into(), "days".into()],
        types: vec![ColType::Text, ColType::Int],
        rows: vec![vec!["2099-01-01".into(), "=A2-TODAY()".into()]],
    };
    // Told the date by the caller: nothing here reads a clock.
    let (_, report) =
        write_xlsx_dated(&[sheet], &[], &XlsxStyle::default(), Some(20_800.0)).unwrap();
    assert_eq!(report.formulas_as_text, 0, "TODAY is an Excel function");
    assert_eq!(report.formulas_without_value, 1);
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
}

#[test]
fn a_column_is_as_wide_as_the_value_it_shows_not_the_formula_that_made_it() {
    let sheet = SheetSpec {
        heading_rows: 0,
        name: "Sales".into(),
        header: vec![
            "Month".into(),
            "Tonnes".into(),
            "Price".into(),
            "Revenue".into(),
        ],
        types: vec![
            ColType::Text,
            ColType::Num,
            ColType::Money("ugx".into()),
            ColType::Money("ugx".into()),
        ],
        rows: vec![vec![
            "Sep".into(),
            "11".into(),
            "1100".into(),
            "=B2*1000*C2".into(),
        ]],
    };
    let (bytes, _) = write_xlsx(&[sheet]).unwrap();
    let xml = part(&bytes, "xl/worksheets/sheet1.xml");
    // `UGX 12,100,000` is 14 characters, and a formula's own text is 11.
    let col4 = xml.split("<col min=\"4\"").nth(1).unwrap();
    let width: usize = col4
        .split("width=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    assert!(width >= 16, "revenue column is {width} wide");
    // A plain money cell is sized the same way (`UGX 1,100` is 9, not the 4 typed).
    let col3 = xml.split("<col min=\"3\"").nth(1).unwrap();
    assert!(!col3.starts_with(" max=\"3\" width=\"6\""));
}

#[test]
fn a_header_is_filled_a_total_row_is_marked_and_the_data_can_be_filtered() {
    let (bytes, _) = write_xlsx(&[stock_sheet()]).unwrap();
    let styles = part(&bytes, "xl/styles.xml");
    assert!(styles.contains(r#"fgColor rgb="FF1F4E79""#), "header fill");
    assert!(
        styles.contains(r#"horizontal="right""#),
        "numeric header aligned right"
    );
    assert!(styles.contains(r#"style="double""#), "total row rule");
    let sheet = part(&bytes, "xl/worksheets/sheet1.xml");
    // The filter covers the header and the data rows, not the closing total row.
    assert!(sheet.contains(r#"<autoFilter ref="A1:F3"/>"#), "{sheet}");
    // A blank cell in the total row is still written, so the fill runs across the row.
    assert!(sheet.contains(r#"<c r="C4" s=""#), "{sheet}");
    // Printing fits the width on a landscape page.
    assert!(sheet.contains(r#"fitToPage="1""#));
    assert!(sheet.contains(r#"orientation="landscape""#));
}

#[test]
fn a_row_that_only_starts_like_a_total_is_not_one() {
    let mut sheet = stock_sheet();
    sheet.rows[2][0] = "Totally new".into();
    let (bytes, _) = write_xlsx(&[sheet]).unwrap();
    let xml = part(&bytes, "xl/worksheets/sheet1.xml");
    assert!(xml.contains(r#"<autoFilter ref="A1:F4"/>"#), "{xml}");
}

#[test]
fn a_formula_that_errors_and_text_in_a_number_column_are_reported() {
    let sheet = SheetSpec {
        heading_rows: 0,
        name: "Sales".into(),
        header: vec![
            "Month".into(),
            "Revenue".into(),
            "Costs".into(),
            "Margin".into(),
        ],
        types: vec![
            ColType::Text,
            ColType::Money("ugx".into()),
            ColType::Money("ugx".into()),
            ColType::Pct,
        ],
        rows: vec![
            vec!["Sep".into(), "0".into(), "100".into(), "=(B2-C2)/B2".into()],
            vec!["Oct".into(), "n/a".into(), "100".into(), "".into()],
        ],
    };
    let (_, report) = write_xlsx(&[sheet]).unwrap();
    assert_eq!(report.warnings.len(), 2, "{:?}", report.warnings);
    assert!(report.warnings[0].contains("D2") && report.warnings[0].contains("#DIV/0!"));
    assert!(report.warnings[1].contains("B3") && report.warnings[1].contains("n/a"));
}

#[test]
fn a_clean_sheet_has_no_warnings_and_a_flood_is_capped() {
    let (_, clean) = write_xlsx(&[stock_sheet()]).unwrap();
    assert!(clean.warnings.is_empty(), "{:?}", clean.warnings);
    let rows = (0..20)
        .map(|i| vec![format!("n{i}"), "oops".into()])
        .collect();
    let sheet = SheetSpec {
        heading_rows: 0,
        name: "Bad".into(),
        header: vec!["name".into(), "qty".into()],
        types: vec![ColType::Text, ColType::Int],
        rows,
    };
    let (_, report) = write_xlsx(&[sheet]).unwrap();
    assert_eq!(
        report.warnings.len(),
        MAX_WARNINGS + 1,
        "{:?}",
        report.warnings
    );
    assert!(report.warnings.last().unwrap().contains("14 more"));
}

#[test]
fn charts_start_under_the_header_and_only_a_long_table_beside_them_repeats_it() {
    let chart = [stock_chart(ChartKind::Bar, 1)];
    let (bytes, _) = write_xlsx_with_charts(&[stock_sheet()], &chart).unwrap();
    let drawing = part(&bytes, "xl/drawings/drawing1.xml");
    assert!(
        drawing.contains("<xdr:row>1</xdr:row>") && !drawing.contains("<xdr:row>0</xdr:row>"),
        "{drawing}"
    );
    assert!(!part(&bytes, "xl/workbook.xml").contains("Print_Titles"));

    let mut long = stock_sheet();
    long.rows = (0..40).map(|_| long.rows[0].clone()).collect();
    let (bytes, _) = write_xlsx_with_charts(&[long], &chart).unwrap();
    assert!(part(&bytes, "xl/workbook.xml").contains("Print_Titles"));
}
