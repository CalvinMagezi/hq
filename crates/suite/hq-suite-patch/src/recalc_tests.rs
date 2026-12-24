use super::*;

#[test]
fn a_copied_formula_reads_the_cells_beside_its_own() {
    let at = |text| shifted(text, (4, 2), (5, 4)).unwrap();
    assert_eq!(at("C3*D3"), "D5*E5");
    assert_eq!(at("$C3+C$3+$C$3"), "$C5+D$3+$C$3");
    assert_eq!(at("SUM(A1:B2)&\"A1\""), "SUM(B3:C4)&\"A1\"");
    assert_eq!(at("'A1 tab'!A1+Log10!B2"), "'A1 tab'!B3+Log10!C4");
    assert_eq!(at("LOG10(A1)+1.5"), "LOG10(B3)+1.5");
    assert!(shifted("SUM(A:A)", (0, 0), (0, 1)).is_none());
    assert!(shifted("A1", (0, 1), (0, 0)).is_none());
}

fn tab(cells: &str) -> String {
    format!(
        r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{cells}</sheetData></worksheet>"#
    )
}

#[test]
fn only_what_reads_a_changed_cell_is_worked_out_again() {
    let cells = |a1: &str| {
        tab(&format!(
            concat!(
                r#"<row r="1"><c r="A1"><v>{}</v></c><c r="B1"><f t="shared" ref="B1:B2" si="0">A1*2</f><v>4</v></c>"#,
                r#"<c r="C1" s="3"><f>SUM(B1:B2)</f><v>10</v></c><c r="D1"><f>NOSUCH(A1)</f><v>7</v></c>"#,
                r#"<c r="E1"><f>NOSUCH(Z9)</f><v>8</v></c></row>"#,
                r#"<row r="2"><c r="A2"><v>3</v></c><c r="B2"><f t="shared" si="0"/><v>6</v></c></row>"#
            ),
            a1
        ))
    };
    let mut tabs = [Tab {
        part: "s".into(),
        name: "One".into(),
        before: cells("2"),
        after: cells("5"),
    }];
    let unsaved = refresh(&mut tabs, &[], &[(0, 0, 0)]).unwrap();
    let xml = &tabs[0].after;
    assert!(xml.contains("A1*2</f><v>10</v>"), "{xml}");
    // The copy below it did not read A1, so it is left as it was.
    assert!(xml.contains(r#"<f t="shared" si="0"/><v>6</v>"#), "{xml}");
    assert!(
        xml.contains(r#"<c r="C1" s="3"><f>SUM(B1:B2)</f><v>16</v></c>"#),
        "{xml}"
    );
    // A function HQ lacks: emptied where it reads the change, left alone where it does not.
    assert!(xml.contains(r#"<c r="D1"><f>NOSUCH(A1)</f></c>"#), "{xml}");
    assert!(xml.contains("NOSUCH(Z9)</f><v>8</v>"), "{xml}");
    assert_eq!(unsaved, ["One!D1"]);
}

#[test]
fn a_result_the_engine_did_not_agree_with_before_is_not_replaced_by_its_own() {
    let cells = |a1: u32| {
        tab(&format!(
            r#"<row r="1"><c r="A1"><v>{a1}</v></c><c r="B1"><f>A1*2</f><v>999</v></c></row>"#
        ))
    };
    let mut tabs = [Tab {
        part: "s".into(),
        name: "One".into(),
        before: cells(2),
        after: cells(5),
    }];
    let unsaved = refresh(&mut tabs, &[], &[(0, 0, 0)]).unwrap();
    assert!(
        tabs[0].after.contains(r#"<c r="B1"><f>A1*2</f></c>"#),
        "{}",
        tabs[0].after
    );
    assert_eq!(unsaved, ["One!B1"]);
}
