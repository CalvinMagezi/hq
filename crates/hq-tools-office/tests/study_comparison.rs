//! A layout study's comparison is a Suite sheet note: it reads cleanly and exports to Excel with
//! live sums, and an unknown price never turns into a zero on the way.

use hq_suite_md::{Document, Severity, validate};

#[test]
fn the_comparison_note_is_a_clean_sheet_that_exports() {
    let study = hq_study::Study::read(hq_study::EXAMPLE).unwrap();
    let note = hq_study::comparison_note(&study, "2027-01-02").unwrap();
    let problems: Vec<String> = validate(&Document::parse(&note))
        .into_iter()
        .filter(|d| !matches!(d.severity, Severity::Info))
        .map(|d| format!("{}: {}", d.code, d.message))
        .collect();
    assert!(problems.is_empty(), "{problems:?}\n{note}");

    let vault = tempfile::tempdir().unwrap();
    std::fs::write(vault.path().join("c.md"), &note).unwrap();
    let out = vault.path().join("c.xlsx");
    let exported =
        hq_suite_adapter::author::export_note(vault.path(), "c.md", "xlsx", &out).unwrap();
    println!("{:?}", exported.warnings);
    let mut zip = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
    let mut all = String::new();
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).unwrap();
        if entry
            .name()
            .is_ok_and(|n| n.starts_with("xl/worksheets/sheet"))
        {
            std::io::Read::read_to_string(&mut entry, &mut all).unwrap();
        }
    }
    // The expansion's known total: a live sum whose saved result is the one worked by hand.
    assert!(all.contains("SUM(H2:H9)"), "{all}");
    assert!(all.contains("<v>2268000</v>"), "{all}");
    assert!(all.contains("unknown"));
}
