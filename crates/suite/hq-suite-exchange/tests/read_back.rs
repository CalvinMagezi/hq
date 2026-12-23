//! Read back against hand-built "returned" workbooks: the published file with its sheet replaced,
//! the way another program would write it. Synthetic names only.

use std::io::{Read, Write};
use std::time::Instant;

use hq_suite_exchange::{
    Change, ColumnSpec, ExchangeRow, ExchangeSpec, MAX_CHANGES, Marker, Owner, ReadError, Snapshot,
    layout_sha256, normalise_formula, read_back, snapshot_of, write_exchange,
};

const PUB_A: &str = "aaaa1111bbbb2222cccc3333dddd4444";
const PUB_B: &str = "11112222333344445555666677778888";
const ID_A: &str = "0123456789abcdef0123456789abcdef";
const ID_B: &str = "fedcba9876543210fedcba9876543210";

fn cols() -> Vec<ColumnSpec> {
    let c = |h: &str, owner| ColumnSpec {
        header: h.into(),
        ty: "text".into(),
        owner,
    };
    vec![
        c("status", Owner::Hq),
        c("customer", Owner::Person),
        c("amount", Owner::Person),
    ]
}

fn spec(extra_row: bool) -> ExchangeSpec {
    let row = |id: &str, a: &str, b: &str, c: &str| ExchangeRow {
        id: id.into(),
        cells: vec![a.into(), b.into(), c.into()],
    };
    let mut rows = vec![
        row("1", "draft", "Test Person", "100"),
        row("2", "confirmed", "Other Person", "200"),
        row("3", "draft", "Third Person", "300"),
    ];
    if extra_row {
        rows.push(row("4", "draft", "Fourth", "400"));
    }
    ExchangeSpec {
        sheet: "Ledger".into(),
        columns: cols(),
        rows,
    }
}

fn publish(s: &ExchangeSpec, id: &str) -> Vec<u8> {
    publish_as(s, id, PUB_A)
}

fn publish_as(s: &ExchangeSpec, id: &str, publish_id: &str) -> Vec<u8> {
    let m = Marker {
        file_id: id.into(),
        layout_sha256: layout_sha256(&s.columns),
    };
    write_exchange(s, &m, publish_id).unwrap().0
}

fn fixture() -> (Vec<u8>, Snapshot) {
    let s = spec(false);
    let bytes = publish(&s, ID_A);
    let snap = snapshot_of(&bytes, &s.columns).unwrap();
    (bytes, snap)
}

/// A cell of a returned sheet.
enum C {
    T(&'static str),
    N(&'static str),
    /// A formula and its cached value.
    F(&'static str, &'static str),
    /// A shared formula: index, the template (anchor only) and the cached value.
    S(u32, Option<&'static str>, &'static str),
}

fn col_letter(i: usize) -> char {
    (b'A' + i as u8) as char
}

fn cell_xml(r: &str, c: &C) -> String {
    match c {
        C::T(s) => format!(r#"<c r="{r}" t="inlineStr"><is><t>{s}</t></is></c>"#),
        C::N(v) => format!(r#"<c r="{r}"><v>{v}</v></c>"#),
        C::F(f, v) => format!(r#"<c r="{r}"><f>{f}</f><v>{v}</v></c>"#),
        C::S(si, Some(f), v) => {
            format!(r#"<c r="{r}"><f t="shared" si="{si}" ref="{r}:{r}">{f}</f><v>{v}</v></c>"#)
        }
        C::S(si, None, v) => format!(r#"<c r="{r}"><f t="shared" si="{si}"/><v>{v}</v></c>"#),
    }
}

/// Rows from sheet row 1 on; `None` leaves a cell empty.
fn sheet_data(rows: &[Vec<Option<C>>]) -> String {
    let mut out = String::from("<sheetData>");
    for (i, row) in rows.iter().enumerate() {
        out += &format!(r#"<row r="{}">"#, i + 1);
        for (j, c) in row.iter().enumerate() {
            if let Some(c) = c {
                out += &cell_xml(&format!("{}{}", col_letter(j), i + 1), c);
            }
        }
        out += "</row>";
    }
    out + "</sheetData>"
}

fn rezip(bytes: &[u8], f: impl Fn(&str, Vec<u8>) -> Vec<u8>, extra: &[(&str, &[u8])]) -> Vec<u8> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let o = zip::write::SimpleFileOptions::default();
    for i in 0..z.len() {
        let mut e = z.by_index(i).unwrap();
        let name: String = e.name_raw().iter().map(|&b| b as char).collect();
        let mut buf = Vec::new();
        e.read_to_end(&mut buf).unwrap();
        out.start_file(&name, o).unwrap();
        out.write_all(&f(&name, buf)).unwrap();
    }
    for (n, b) in extra {
        out.start_file(*n, o).unwrap();
        out.write_all(b).unwrap();
    }
    out.finish().unwrap().into_inner()
}

/// The published file with the data sheet's rows replaced.
fn returned(published: &[u8], data: &str) -> Vec<u8> {
    rezip(
        published,
        |n, b| {
            if n == "xl/worksheets/sheet1.xml" {
                let s = String::from_utf8(b).unwrap();
                let a = s.find("<sheetData>").unwrap();
                let z = s.find("</sheetData>").unwrap() + "</sheetData>".len();
                format!("{}{}{}", &s[..a], data, &s[z..]).into_bytes()
            } else {
                b
            }
        },
        &[],
    )
}

fn head() -> Vec<Option<C>> {
    ["_id", "status", "customer", "amount"]
        .iter()
        .map(|h| Some(C::T(h)))
        .collect()
}

fn row(id: &'static str, a: &'static str, b: &'static str, c: &'static str) -> Vec<Option<C>> {
    vec![Some(C::T(id)), Some(C::T(a)), Some(C::T(b)), Some(C::N(c))]
}

/// What the three rows look like unchanged, as numbers where the published ones are text.
fn same_rows() -> Vec<Vec<Option<C>>> {
    vec![
        head(),
        row("1", "draft", "Test Person", "100"),
        row("2", "confirmed", "Other Person", "200"),
        row("3", "draft", "Third Person", "300"),
    ]
}

fn go(rows: &[Vec<Option<C>>]) -> Result<Vec<Change>, ReadError> {
    let (bytes, snap) = fixture();
    read_back(&returned(&bytes, &sheet_data(rows)), &snap).map(|r| r.changes)
}

#[test]
fn unchanged_file_gives_no_changes() {
    let (bytes, snap) = fixture();
    assert!(read_back(&bytes, &snap).unwrap().changes.is_empty());
    // The same cells written as numbers by another program are still the same.
    assert_eq!(go(&same_rows()).unwrap(), vec![]);
}

#[test]
fn person_column_edit_gives_edited() {
    let mut r = same_rows();
    r[1][2] = Some(C::T("Renamed Person"));
    let ch = go(&r).unwrap();
    assert_eq!(ch.len(), 1);
    match &ch[0] {
        Change::Edited {
            id,
            col,
            from,
            to,
            formula_unsure,
            unsafe_formula,
        } => {
            assert_eq!((id.as_str(), *col), ("1", 1));
            assert_eq!(from.value, "Test Person");
            assert_eq!(to.value, "Renamed Person");
            assert_eq!(to.formula, None);
            assert!(!formula_unsure && !unsafe_formula);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn hq_column_edit_gives_hq_column_touched_not_edited() {
    let mut r = same_rows();
    r[2][1] = Some(C::T("draft"));
    let ch = go(&r).unwrap();
    assert!(matches!(&ch[..], [Change::HqColumnTouched { id, col: 0, .. }] if id == "2"));
}

#[test]
fn new_row_without_id_gives_new_row() {
    let mut r = same_rows();
    r.push(vec![
        None,
        None,
        Some(C::T("Fresh Person")),
        Some(C::N("50")),
    ]);
    // A fully blank row between is nothing.
    r.insert(2, vec![]);
    let ch = go(&r).unwrap();
    assert!(
        matches!(&ch[..], [Change::NewRow { at_row: 6, cells }] if cells[1].value == "Fresh Person")
    );
}

#[test]
fn deleted_row_gives_removed() {
    let mut r = same_rows();
    r.remove(2);
    assert_eq!(go(&r).unwrap(), vec![Change::Removed { id: "2".into() }]);
}

#[test]
fn cleared_id_gives_removed_and_new_row() {
    let mut r = same_rows();
    r[3][0] = None;
    let ch = go(&r).unwrap();
    assert_eq!(ch.len(), 2);
    assert!(matches!(ch[0], Change::NewRow { at_row: 4, .. }));
    assert_eq!(ch[1], Change::Removed { id: "3".into() });
}

#[test]
fn copied_row_gives_duplicate_and_unknown_id_is_reported() {
    let mut r = same_rows();
    r.push(row("1", "draft", "Test Person", "100"));
    r.push(row("99", "draft", "Nobody", "1"));
    let ch = go(&r).unwrap();
    assert!(ch.iter().any(
        |c| matches!(c, Change::Duplicate { id, at_rows } if id == "1" && at_rows == &[2, 5])
    ));
    assert!(
        ch.iter()
            .any(|c| matches!(c, Change::UnknownId { at_row: 6, id } if id == "99"))
    );
    assert_eq!(
        ch.len(),
        2,
        "a duplicated row is not also compared cell by cell"
    );
}

#[test]
fn row_order_changed_by_sort_is_no_change() {
    let r = vec![
        head(),
        row("3", "draft", "Third Person", "300"),
        row("1", "draft", "Test Person", "100"),
        row("2", "confirmed", "Other Person", "200"),
    ];
    assert_eq!(go(&r).unwrap(), vec![]);
}

#[test]
fn formula_kept_when_person_types_formula_over_value() {
    let mut r = same_rows();
    r[1][3] = Some(C::F("B2 * 2", "400"));
    let ch = go(&r).unwrap();
    match &ch[..] {
        [
            Change::Edited {
                to,
                unsafe_formula: false,
                formula_unsure: false,
                ..
            },
        ] => {
            assert_eq!(to.formula.as_deref(), Some("B2 * 2"));
            assert_eq!(to.value, "400");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn formula_text_equal_after_normalising_xlfn_case_and_spaces() {
    assert_eq!(
        normalise_formula("=_xlfn.CONCAT( a1 , \"x y\" )"),
        normalise_formula("concat(A1,\"x y\")")
    );
    assert_ne!(
        normalise_formula("A1+\"x y\""),
        normalise_formula("A1+\"xy\"")
    );
    assert_eq!(normalise_formula("'My Sheet'!a1"), "'My Sheet'!A1");
}

#[test]
fn shared_formula_cells_are_unsure_never_a_silent_match() {
    let mut r = same_rows();
    r[1][3] = Some(C::S(0, Some("'Q1 A1'!B2"), "100"));
    r[2][3] = Some(C::S(1, None, "200"));
    let ch = go(&r).unwrap();
    assert_eq!(ch.len(), 2);
    for c in &ch {
        assert!(
            matches!(
                c,
                Change::Edited {
                    formula_unsure: true,
                    ..
                }
            ),
            "{c:?}"
        );
    }
}

#[test]
fn unsafe_formula_is_flagged_and_never_kept() {
    let long = format!("1{}", "+1".repeat(4_100));
    for f in [
        long.as_str(),
        "HYPERLINK(\"http://example.com\",\"x\")",
        "WEBSERVICE(\"http://example.com\")",
        "cmd|' /c calc'!A1",
    ] {
        let mut r = same_rows();
        let f: &'static str = Box::leak(f.to_string().into_boxed_str());
        r[1][3] = Some(C::F(f, "1"));
        let ch = go(&r).unwrap();
        match &ch[..] {
            [
                Change::Edited {
                    to,
                    unsafe_formula: true,
                    ..
                },
            ] => assert_eq!(to.formula, None),
            other => panic!("{f}: {other:?}"),
        }
    }
}

#[test]
fn text_starting_with_formula_characters_stays_text() {
    for t in ["=1+1", "+5", "-5", "@x"] {
        let mut r = same_rows();
        r[1][2] = Some(C::T(t));
        let ch = go(&r).unwrap();
        match &ch[..] {
            [Change::Edited { to, .. }] => {
                assert_eq!((to.value.as_str(), &to.formula), (t, &None));
            }
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn extra_cells_right_of_the_columns_are_the_persons_own() {
    let mut r = same_rows();
    r[1].push(Some(C::T("my own note")));
    assert_eq!(go(&r).unwrap(), vec![]);
}

#[test]
fn files_that_are_not_this_publish_are_refused() {
    let (bytes, snap) = fixture();
    // Another book.
    let other = publish(&spec(false), ID_B);
    assert_eq!(read_back(&other, &snap).unwrap_err(), ReadError::WrongFile);
    // An earlier publish of the same book: even with the rows unchanged, a publish has its own id.
    let same_spec = spec(false);
    let newer = snapshot_of(&publish_as(&same_spec, ID_A, PUB_B), &same_spec.columns).unwrap();
    assert_eq!(
        read_back(&bytes, &newer).unwrap_err(),
        ReadError::OlderPublish
    );
    // No marker.
    let plain = hq_suite_xlsx::write_xlsx(&[hq_suite_xlsx::SheetSpec {
        heading_rows: 0,
        name: "Sheet".into(),
        header: vec!["a".into()],
        types: vec![hq_suite_md::ColType::Text],
        rows: vec![vec!["x".into()]],
    }])
    .unwrap()
    .0;
    assert_eq!(read_back(&plain, &snap).unwrap_err(), ReadError::NotOurs);
    // A snapshot without a publish id matches nothing.
    let mut old = snap.clone();
    old.publish_id.clear();
    assert_eq!(
        read_back(&bytes, &old).unwrap_err(),
        ReadError::OlderPublish
    );
}

#[test]
fn header_renamed_or_column_inserted_is_layout_changed() {
    let mut r = same_rows();
    r[0][2] = Some(C::T("client"));
    assert_eq!(go(&r).unwrap_err(), ReadError::LayoutChanged);
    let mut r = same_rows();
    for row in r.iter_mut().skip(1) {
        row.insert(1, Some(C::T("new")));
    }
    r[0].insert(1, Some(C::T("new")));
    assert_eq!(go(&r).unwrap_err(), ReadError::LayoutChanged);
    // No header row at all.
    let mut r = same_rows();
    r.remove(0);
    assert_eq!(go(&r).unwrap_err(), ReadError::LayoutChanged);
}

#[test]
fn more_changes_than_the_cap_are_cut_and_say_so() {
    let (bytes, snap) = fixture();
    let n = MAX_CHANGES + 5;
    let mut rows = same_rows();
    for _ in 0..n {
        rows.push(vec![None, None, Some(C::T("x"))]);
    }
    let rb = read_back(&returned(&bytes, &sheet_data(&rows)), &snap).unwrap();
    assert_eq!(rb.changes.len(), MAX_CHANGES);
    assert!(rb.truncated);
}

#[test]
fn hostile_files_give_plain_errors_quickly() {
    let t = Instant::now();
    let (bytes, snap) = fixture();
    let err = |b: &[u8]| read_back(b, &snap).unwrap_err();
    assert_eq!(err(b"not a zip"), ReadError::NotXlsx);
    assert_eq!(err(b""), ReadError::NotXlsx);
    assert_eq!(err(&bytes[..bytes.len() / 2]), ReadError::NotXlsx);
    let with = |n: &str| rezip(&bytes, |_, b| b, &[(n, b"x")]);
    assert_eq!(err(&with("xl/vbaProject.bin")), ReadError::Macros);
    assert_eq!(
        err(&with("xl/externalLinks/externalLink1.xml")),
        ReadError::ExternalLinks
    );
    assert_eq!(
        err(&with("xl/embeddings/oleObject1.bin")),
        ReadError::EmbeddedObjects
    );
    // A cell past the column cap and one past the row cap, in a tiny file.
    for (cell, want) in [
        (
            r#"<row r="1"><c r="ZZ1"><v>1</v></c></row>"#,
            ReadError::TooManyColumns,
        ),
        (
            r#"<row r="20001"><c r="A20001"><v>1</v></c></row>"#,
            ReadError::TooManyRows,
        ),
    ] {
        let b = returned(&bytes, &format!("<sheetData>{cell}</sheetData>"));
        assert_eq!(err(&b), want);
    }
    // A truncated sheet part.
    let cut = rezip(
        &bytes,
        |n, b| {
            if n == "xl/worksheets/sheet1.xml" {
                b[..b.len() / 2].to_vec()
            } else {
                b
            }
        },
        &[],
    );
    assert_eq!(err(&cut), ReadError::Malformed);
    assert!(t.elapsed().as_secs() < 10);
}

#[test]
fn debug_and_errors_carry_no_cell_text() {
    let mut r = same_rows();
    r[1][2] = Some(C::T("Secret Name"));
    r.push(row("Secret Id", "x", "Secret Name", "1"));
    let (bytes, snap) = fixture();
    let rb = read_back(&returned(&bytes, &sheet_data(&r)), &snap).unwrap();
    let text = format!("{rb:?} {:?}", rb.changes);
    assert!(!text.contains("Secret"), "{text}");
}

#[test]
fn the_read_carries_the_publish_id_it_matched() {
    let (bytes, snap) = fixture();
    assert_eq!(read_back(&bytes, &snap).unwrap().publish_id, PUB_A);
}

#[test]
fn a_snapshot_whose_rows_do_not_match_its_columns_is_malformed_not_a_panic() {
    let (bytes, snap) = fixture();
    // From JSON: a row with a missing cell.
    let mut v: serde_json::Value = serde_json::from_slice(&snap.to_json()).unwrap();
    v["rows"][0]["cells"].as_array_mut().unwrap().pop();
    assert_eq!(
        Snapshot::from_json(&serde_json::to_vec(&v).unwrap()).unwrap_err(),
        ReadError::Malformed
    );
    // Built by hand: read_back checks too.
    let mut short = snap.clone();
    short.rows[1].cells.pop();
    assert_eq!(read_back(&bytes, &short).unwrap_err(), ReadError::Malformed);
}

#[test]
fn a_snapshot_written_before_the_shared_flag_still_loads() {
    let (_, snap) = fixture();
    let mut v: serde_json::Value = serde_json::from_slice(&snap.to_json()).unwrap();
    for row in v["rows"].as_array_mut().unwrap() {
        for cell in row["cells"].as_array_mut().unwrap() {
            cell.as_object_mut().unwrap().remove("shared").unwrap();
        }
    }
    let old = Snapshot::from_json(&serde_json::to_vec(&v).unwrap()).unwrap();
    assert!(old.rows.iter().all(|r| r.cells.iter().all(|c| !c.shared)));
    assert_eq!(old, snap);
}
