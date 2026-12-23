//! Publish, read back, recognise. Synthetic names only.

use hq_suite_exchange::{
    ColumnSpec, ExchangeError, ExchangeRow, ExchangeSpec, Marker, Owner, ReadError, Snapshot,
    layout_sha256, recognise, snapshot_of, write_exchange,
};
use hq_suite_md::ColType;
use hq_suite_xlsx::{SheetSpec, write_xlsx};

const PUB_A: &str = "aaaa1111bbbb2222cccc3333dddd4444";
const ID_A: &str = "0123456789abcdef0123456789abcdef";
const ID_B: &str = "fedcba9876543210fedcba9876543210";

fn cols() -> Vec<ColumnSpec> {
    let c = |h: &str, ty: &str, owner| ColumnSpec {
        header: h.into(),
        ty: ty.into(),
        owner,
    };
    vec![
        c("status", "text", Owner::Hq),
        c("customer", "text", Owner::Person),
        c("date", "date", Owner::Person),
        c("amount", "ugx", Owner::Person),
    ]
}

fn spec() -> ExchangeSpec {
    let row = |id: &str, cells: [&str; 4]| ExchangeRow {
        id: id.into(),
        cells: cells.iter().map(|s| s.to_string()).collect(),
    };
    ExchangeSpec {
        sheet: "Ledger".into(),
        columns: cols(),
        rows: vec![
            row("r1", ["draft", "Test Person", "2026-03-01", "1500"]),
            row("r2", ["confirmed", "=1+1", "2026-03-02", "20"]),
            row("r3", ["draft", "", "", ""]),
        ],
    }
}

fn marker(id: &str, columns: &[ColumnSpec]) -> Marker {
    Marker {
        file_id: id.into(),
        layout_sha256: layout_sha256(columns),
    }
}

fn publish(spec: &ExchangeSpec, id: &str) -> Vec<u8> {
    write_exchange(spec, &marker(id, &spec.columns), PUB_A)
        .unwrap()
        .0
}

#[test]
fn snapshot_equals_what_was_written() {
    let s = spec();
    let snap = snapshot_of(&publish(&s, ID_A), &s.columns).unwrap();
    assert_eq!(snap.marker, marker(ID_A, &s.columns));
    assert_eq!(snap.rows.len(), s.rows.len());
    for (got, want) in snap.rows.iter().zip(&s.rows) {
        assert_eq!(got.id, want.id);
        for (g, w) in got.cells.iter().zip(&want.cells) {
            assert_eq!(&g.value, w, "{}", want.id);
            assert_eq!(g.formula, None);
        }
    }
    // The formula-looking text is data: no formula in the snapshot either.
    assert_eq!(snap.rows[1].cells[1].value, "=1+1");
}

#[test]
fn snapshot_is_stable_across_two_publishes_of_same_rows() {
    let s = spec();
    let a = snapshot_of(&publish(&s, ID_A), &s.columns).unwrap();
    let b = snapshot_of(&publish(&s, ID_A), &s.columns).unwrap();
    assert_eq!(a, b);
    assert_eq!(a.to_json(), b.to_json());
    assert_eq!(Snapshot::from_json(&a.to_json()).unwrap(), a);
}

#[test]
fn layout_hash_changes_when_a_header_or_owner_changes() {
    let base = layout_sha256(&cols());
    let mut renamed = cols();
    renamed[1].header = "client".into();
    let mut owner = cols();
    owner[0].owner = Owner::Person;
    let mut ty = cols();
    ty[3].ty = "int".into();
    let mut moved = cols();
    moved.swap(1, 2);
    for other in [renamed, owner, ty, moved] {
        assert_ne!(layout_sha256(&other), base);
    }
    let s = spec();
    let bytes = publish(&s, ID_A);
    let mut changed = cols();
    changed[1].header = "client".into();
    assert_eq!(
        snapshot_of(&bytes, &changed).unwrap_err(),
        ReadError::LayoutChanged
    );
}

#[test]
fn recognise_accepts_our_file_and_refuses_the_rest() {
    let bytes = publish(&spec(), ID_A);
    assert_eq!(recognise(&bytes, None).unwrap().file_id, ID_A);
    assert!(recognise(&bytes, Some(ID_A)).is_ok());
    assert_eq!(
        recognise(&bytes, Some(ID_B)).unwrap_err(),
        ReadError::WrongFile
    );

    let plain = |name: &str| {
        write_xlsx(&[SheetSpec {
            heading_rows: 0,
            name: name.into(),
            header: vec!["a".into()],
            types: vec![ColType::Text],
            rows: vec![vec!["x".into()]],
        }])
        .unwrap()
        .0
    };
    // No marker, and a marker sheet that is not hidden, are both not ours.
    assert_eq!(
        recognise(&plain("Sheet"), None).unwrap_err(),
        ReadError::NotOurs
    );
    assert_eq!(
        recognise(&plain("_hq"), None).unwrap_err(),
        ReadError::NotOurs
    );
    for junk in [&b""[..], b"hello", b"PK\x03\x04"] {
        assert_eq!(recognise(junk, None).unwrap_err(), ReadError::NotXlsx);
    }
}

#[test]
fn a_marker_with_a_bad_file_id_is_not_ours() {
    let mut s = spec();
    s.rows.truncate(1);
    assert_eq!(
        write_exchange(&s, &marker("short", &s.columns), PUB_A).unwrap_err(),
        ExchangeError::BadFileId
    );
    assert_eq!(
        write_exchange(&s, &marker(&ID_A.to_uppercase(), &s.columns), PUB_A).unwrap_err(),
        ExchangeError::BadFileId
    );
}

#[test]
fn a_bad_publish_id_is_refused() {
    let mut s = spec();
    s.rows.truncate(1);
    for bad in ["", "short", &PUB_A.to_uppercase()] {
        assert_eq!(
            write_exchange(&s, &marker(ID_A, &s.columns), bad).unwrap_err(),
            ExchangeError::BadPublishId,
            "{bad}"
        );
    }
}

#[test]
fn the_publish_id_is_the_one_given_so_unchanged_rows_can_still_be_a_new_publish() {
    let s = spec();
    let m = marker(ID_A, &s.columns);
    let a = write_exchange(&s, &m, PUB_A).unwrap().0;
    let b = write_exchange(&s, &m, "11112222333344445555666677778888")
        .unwrap()
        .0;
    assert_eq!(snapshot_of(&a, &s.columns).unwrap().publish_id, PUB_A);
    assert_eq!(
        snapshot_of(&b, &s.columns).unwrap().publish_id,
        "11112222333344445555666677778888"
    );
}

#[test]
fn bad_input_is_refused_by_kind() {
    let m = |s: &ExchangeSpec| marker(ID_A, &s.columns);
    let mut dup = spec();
    dup.rows[1].id = "r1".into();
    assert_eq!(
        write_exchange(&dup, &m(&dup), PUB_A).unwrap_err(),
        ExchangeError::BadRow
    );
    let mut short = spec();
    short.rows[0].cells.pop();
    assert_eq!(
        write_exchange(&short, &m(&short), PUB_A).unwrap_err(),
        ExchangeError::BadRow
    );
    let mut name = spec();
    name.sheet = "_HQ".into();
    assert_eq!(
        write_exchange(&name, &m(&name), PUB_A).unwrap_err(),
        ExchangeError::BadSheetName
    );
    let mut ty = spec();
    ty.columns[0].ty = "not a type".into();
    assert_eq!(
        write_exchange(&ty, &m(&ty), PUB_A).unwrap_err(),
        ExchangeError::BadColumn
    );
    let mut many = spec();
    many.rows = (0..20_000)
        .map(|i| ExchangeRow {
            id: format!("r{i}"),
            cells: vec![String::new(); 4],
        })
        .collect();
    assert_eq!(
        write_exchange(&many, &m(&many), PUB_A).unwrap_err(),
        ExchangeError::TooBig
    );
}

#[test]
fn debug_output_and_errors_carry_no_cell_text() {
    let s = spec();
    let snap = snapshot_of(&publish(&s, ID_A), &s.columns).unwrap();
    for text in [
        format!("{snap:?}"),
        format!("{s:?}"),
        format!("{:?}", s.rows[0]),
    ] {
        assert!(!text.contains("Test Person"), "{text}");
    }
    for e in [
        ReadError::NotOurs,
        ReadError::WrongFile,
        ReadError::LayoutChanged,
    ] {
        assert!(!e.to_string().contains("Test Person"));
    }
}

#[test]
fn a_full_size_ledger_reads_back() {
    let mut big = spec();
    big.rows = (1..=19_999)
        .map(|i| ExchangeRow {
            id: format!("r{i}"),
            cells: vec![
                "draft".into(),
                format!("Person {i}"),
                "2026-03-01".into(),
                "5".into(),
            ],
        })
        .collect();
    let t = std::time::Instant::now();
    let snap = snapshot_of(&publish(&big, ID_A), &big.columns).unwrap();
    assert_eq!(snap.rows.len(), 19_999);
    assert!(t.elapsed().as_secs() < 60);
}
