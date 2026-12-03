//! A note on screen knows today's date, so a calendar's "days away" works. Synthetic note only.

use hq_suite_adapter::sheets;

#[test]
fn today_works_in_a_note_on_screen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Notebooks/Calendar.md");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        &path,
        "---\nsuite_kind: sheet\n---\n# Calendar\n\n```sheet name=Due types=\"text,text,int\"\n| item | due | days |\n|---|---|---|\n| Rent | 2099-01-01 | =B2-TODAY() |\n```\n",
    )
    .unwrap();
    let view = sheets::view(dir.path(), "Notebooks/Calendar.md", 0, 0, 0).unwrap();
    let days = &view.rows[1][2];
    assert!(days.formula);
    assert!(
        !days.error,
        "TODAY() must calculate on screen: {}",
        days.text
    );
    let n: f64 = days.text.replace(',', "").parse().unwrap();
    assert!(n > 25_000.0, "2099 is far in the future, got {n}");
}
