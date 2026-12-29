//! The files the suite writes, opened in a real LibreOffice.
//!
//! One Word file, one Excel workbook with a native chart of every kind, and one PowerPoint deck
//! are written by the suite's own writers and converted to PDF by `soffice --headless`. A file
//! LibreOffice cannot open, or opens to nothing, fails here.
//!
//! This proves LibreOffice reads them. It does not prove Microsoft Word, Excel or PowerPoint
//! will (see `docs/suite/README.md`). Not part of `cargo test`, because it needs `soffice`:
//! `cargo test -p hq-suite-adapter --test office_files_open -- --ignored`
//! (the `Suite files open` workflow does this). `HQ_SUITE_RENDER_OUT=<dir>` keeps the files and
//! PDFs there for looking at.

use std::path::{Path, PathBuf};
use std::process::Command;

use hq_suite_md::ColType;
use hq_suite_xlsx::{ChartKind, ChartSeries, ChartSpec, SheetSpec, write_xlsx_with_charts};

const DOC: &str = "# Field report\n\nOpening paragraph with **bold** and a [link](https://example.com).\n\n## Findings\n\nSome text about findings.\n\n### Detail one\n\nMore text.\n\n## Costs\n\n| Item | Qty |\n|---|---|\n| Sugar | 40 |\n| Salt | 10 |\n\n## Next steps\n\n- one\n  - nested\n- two\n\n1. first\n2. second\n";

const DECK: &str = "# Q4 review\n\nFor the board.\n\n## Results\n\n- Revenue **up** 12%\n  - Uganda *strongest*\n- Costs flat\n\n## Plan\n<!-- layout: two-column -->\n\n1. Hire\n\n---\n\n| item | qty |\n|---|---|\n| Sugar | 40 |\n\n## Code\n\n```\nfn main() {}\n```\n";

/// A folder for this test's files: the kept one when asked for, else a fresh temporary one.
fn workdir(name: &str) -> PathBuf {
    let dir = match std::env::var_os("HQ_SUITE_RENDER_OUT") {
        Some(d) => PathBuf::from(d).join(name),
        None => std::env::temp_dir().join(format!("hq-suite-open-{name}-{}", std::process::id())),
    };
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Writes `bytes` as `file` in `dir`, has LibreOffice convert it to PDF and returns the PDF's text.
///
/// `filter` is the importer to insist on. Without it LibreOffice falls back to opening a file it
/// cannot read as plain text and exits 0, so a corrupt package would pass. With it, a file the
/// importer rejects writes no PDF. Fails on a missing `soffice`, a non-zero exit, no output file,
/// a PDF with nothing in it, or a page that lacks the `wanted` words.
fn open_in_libreoffice(
    dir: &Path,
    file: &str,
    filter: &str,
    wanted: &[&str],
    bytes: &[u8],
) -> String {
    let path = dir.join(file);
    std::fs::write(&path, bytes).unwrap();
    // A private profile, so a leftover lock or a second instance cannot hold the conversion up.
    let profile = dir.join("lo-profile");
    let out = Command::new("soffice")
        .arg(format!(
            "-env:UserInstallation=file://{}",
            profile.display()
        ))
        .arg(format!("--infilter={filter}"))
        .args(["--headless", "--convert-to", "pdf", "--outdir"])
        .arg(dir)
        .arg(&path)
        .output()
        .expect("soffice is not installed, so it cannot open the file");
    let say = || {
        format!(
            "{file}: soffice said {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        )
    };
    assert!(out.status.success(), "{file}: soffice failed. {}", say());
    let pdf_path = path.with_extension("pdf");
    let pdf =
        std::fs::read(&pdf_path).unwrap_or_else(|_| panic!("{file}: no PDF written. {}", say()));
    assert!(pdf.starts_with(b"%PDF"), "{file}: the output is not a PDF");
    assert!(
        pdf.len() > 2_000,
        "{file}: LibreOffice wrote an empty document ({} bytes)",
        pdf.len()
    );
    let text = Command::new("pdftotext")
        .arg(&pdf_path)
        .arg("-")
        .output()
        .expect("pdftotext (poppler-utils) is not installed, so the pages cannot be read");
    let text = String::from_utf8_lossy(&text.stdout).into_owned();
    for word in wanted {
        assert!(
            text.contains(word),
            "{file}: the PDF has no \"{word}\":\n{text}"
        );
    }
    if std::env::var_os("HQ_SUITE_RENDER_OUT").is_none() {
        let _ = std::fs::remove_dir_all(dir);
    }
    text
}

#[test]
#[ignore = "needs LibreOffice (`soffice`) on the PATH; the `Suite files open` workflow runs it"]
fn libreoffice_opens_a_word_file() {
    let opts = hq_suite_docs::DocxOptions {
        toc: true,
        header: "Draft for review".into(),
        accent: None,
        cover: Some("Prepared for the field team | December 2026".into()),
        brand: None,
        layout: hq_export::Layout::Document,
    };
    let bytes = hq_suite_docs::render_docx_with("Field report", DOC, None, &opts).unwrap();
    open_in_libreoffice(
        &workdir("docx"),
        "report.docx",
        "MS Word 2007 XML",
        &[
            "Field report",
            "Findings",
            "Sugar",
            "second",
            "Draft for review",
        ],
        &bytes,
    );
}

#[test]
#[ignore = "needs LibreOffice (`soffice`) on the PATH; the `Suite files open` workflow runs it"]
fn libreoffice_opens_a_deck() {
    let (deck, bytes, _) =
        hq_suite_slides::pptx_from_markdown("Q4 review", DECK, &|_| None).unwrap();
    assert!(deck.cards.len() >= 3, "the fixture has its cards");
    open_in_libreoffice(
        &workdir("pptx"),
        "deck.pptx",
        "Impress MS PowerPoint 2007 XML",
        &["Q4 review", "Results", "Uganda", "Sugar", "fn main"],
        &bytes,
    );
}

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
            vec!["Beans".into(), "22".into(), "12".into()],
        ],
    }
}

fn points() -> SheetSpec {
    SheetSpec {
        heading_rows: 0,
        name: "Points".into(),
        header: vec!["x".into(), "y".into()],
        types: vec![ColType::Num, ColType::Num],
        rows: vec![
            vec!["1.5".into(), "3".into()],
            vec!["2".into(), "5.5".into()],
            vec!["3.5".into(), "4".into()],
            vec!["6".into(), "9".into()],
        ],
    }
}

fn chart(kind: ChartKind) -> ChartSpec {
    if kind == ChartKind::Scatter {
        return ChartSpec {
            sheet: 1,
            kind,
            title: Some("y against x".into()),
            x_col: 0,
            labels: vec!["1.5".into(), "2".into(), "3.5".into(), "6".into()],
            series: vec![ChartSeries {
                name: "y".into(),
                col: 1,
                values: vec![3.0, 5.5, 4.0, 9.0],
            }],
            first_row: 2,
            x_title: Some("x".into()),
            y_title: Some("y".into()),
        };
    }
    let two = matches!(
        kind,
        ChartKind::Area | ChartKind::StackedBar | ChartKind::Line
    );
    let mut series = vec![ChartSeries {
        name: "qty".into(),
        col: 1,
        values: vec![40.0, 10.0, 30.0, 22.0],
    }];
    if two {
        series.push(ChartSeries {
            name: "price".into(),
            col: 2,
            values: vec![15.0, 25.0, 5.0, 12.0],
        });
    }
    ChartSpec {
        sheet: 0,
        kind,
        title: Some(format!("{kind:?} chart")),
        x_col: 0,
        labels: vec!["Sugar".into(), "Salt".into(), "Rice".into(), "Beans".into()],
        series,
        first_row: 2,
        x_title: Some("item".into()),
        y_title: Some("qty".into()),
    }
}

#[test]
#[ignore = "needs LibreOffice (`soffice`) on the PATH; the `Suite files open` workflow runs it"]
fn libreoffice_opens_a_workbook_with_a_chart_of_every_kind() {
    let kinds = [
        ChartKind::Bar,
        ChartKind::Line,
        ChartKind::Pie,
        ChartKind::Donut,
        ChartKind::Area,
        ChartKind::StackedBar,
        ChartKind::Scatter,
    ];
    let charts: Vec<ChartSpec> = kinds.into_iter().map(chart).collect();
    let (bytes, report) = write_xlsx_with_charts(&[stock(), points()], &charts).unwrap();
    assert_eq!(report.charts, kinds.len(), "every chart kind was written");
    let text = open_in_libreoffice(
        &workdir("xlsx"),
        "book.xlsx",
        "Calc MS Excel 2007 XML",
        &["Sugar", "Beans", "item"],
        &bytes,
    );
    // The chart titles are drawn onto the pages, so each chart reached LibreOffice as a chart.
    for kind in kinds {
        let title = format!("{kind:?} chart");
        if kind != ChartKind::Scatter {
            assert!(text.contains(&title), "no \"{title}\" drawn:\n{text}");
        }
    }
    assert!(
        text.contains("y against x"),
        "the scatter chart was not drawn"
    );
}
