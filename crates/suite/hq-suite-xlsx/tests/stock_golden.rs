//! The stock writer's bytes must not change when exchange options are added to the crate.
//! The pin moves only when the stock look changes on purpose (header fill, total row, filter,
//! widths from displayed values: 7 Dec 2026; repeated headings in print, wrap, indents, minus by the
//! figure: 23 Dec 2026).

use hq_suite_md::ColType;
use hq_suite_xlsx::{SheetSpec, write_xlsx};

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[test]
fn publish_stock_write_xlsx_is_byte_identical() {
    let sheets = vec![
        SheetSpec {
            heading_rows: 0,
            name: "Plan".into(),
            header: vec!["item".into(), "qty".into(), "price".into(), "day".into()],
            types: vec![
                ColType::Text,
                ColType::Int,
                ColType::Money("ugx".into()),
                ColType::Date,
            ],
            rows: vec![
                vec![
                    "a & b".into(),
                    "2".into(),
                    "1,500".into(),
                    "2026-01-31".into(),
                ],
                vec!["=SUM(B2:B2)".into(), "3".into(), "20".into(), "".into()],
            ],
        },
        SheetSpec {
            heading_rows: 0,
            name: "Second".into(),
            header: vec!["flag".into()],
            types: vec![ColType::Bool],
            rows: vec![vec!["TRUE".into()]],
        },
    ];
    let (bytes, _) = write_xlsx(&sheets).unwrap();
    assert_eq!((bytes.len(), fnv1a(&bytes)), (3467, 2473520911667395650));
}
