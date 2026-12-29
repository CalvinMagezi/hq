use super::*;
use serde_json::json;

fn typed(input: &SheetInput) -> Vec<Option<&str>> {
    input.columns.iter().map(|c| c.ty.as_deref()).collect()
}

#[test]
fn the_shapes_a_small_model_sends_are_read() {
    for args in [
        json!({"sheets": [{"columns": ["Item", "Qty"], "rows": [["Rice", 2]]}]}),
        json!({"sheets": {"columns": ["Item", "Qty"], "rows": [{"item": "Rice", "qty": 2}]}}),
        json!({"columns": [{"title": "Item"}, {"name": "Qty"}], "rows": [["Rice", 2]]}),
        json!({"sheets": "[{\"columns\":[\"Item\",\"Qty\"],\"rows\":[[\"Rice\",2]]}]"}),
    ] {
        let got = sheets_from(&args).unwrap();
        assert_eq!(got.len(), 1, "{args}");
        assert_eq!(got[0].columns[1].name, "Qty", "{args}");
        assert_eq!(got[0].rows[0], vec![json!("Rice"), json!(2)], "{args}");
    }
    let wrong = sheets_from(&json!({"columns": ["Item"], "rows": [{"Colour": "red"}]}));
    assert!(wrong.unwrap_err().to_string().contains("Colour"));
}

#[test]
fn columns_get_the_type_their_header_and_cells_mean() {
    let mut s = sheets_from(&json!({
        "columns": ["Item", "Qty", "Unit price (UGX)", "Phone", "Year", "Paid", "Due", "Note", "Acc"],
        "rows": [
            ["Rice", "2", "12,000", "0772 000001", "2026", "UGX 5,000", "23/12/2026", "about 5", "0012"],
            ["Beans", "3", "4,000", "+256 772 000002", "2027", "7,000/=", "5 Jan 2027", "none", "0013"],
        ]
    }))
    .unwrap()
    .remove(0);
    let said = sheet(&mut s);
    assert_eq!(
        typed(&s),
        [
            None,
            Some("int"),
            Some("ugx"),
            Some("text"),
            Some("text"),
            Some("ugx"),
            Some("date"),
            None,
            Some("text"),
        ],
        "{said:?}"
    );
    assert_eq!(s.rows[0][6], json!("2026-12-23"));
    assert_eq!(s.rows[1][6], json!("2027-01-05"));
}

#[test]
fn percent_points_and_type_words_are_put_right_and_fractions_are_left() {
    let mut s = sheets_from(&json!({
        "columns": [{"name": "Share", "type": "percentage"}, {"name": "Growth", "type": "pct"},
                    {"name": "Cost (UGX)", "type": "currency"}],
        "rows": [[40, 0.5, 1], ["60%", 1.5, 2]]
    }))
    .unwrap()
    .remove(0);
    sheet(&mut s);
    assert_eq!(typed(&s), [Some("pct"), Some("pct"), Some("ugx")]);
    assert_eq!(s.rows[0][0], json!("40%"));
    assert_eq!(
        s.rows[1][1],
        json!(1.5),
        "a mix with fractions is not points"
    );
}

#[test]
fn a_label_word_beside_an_amount_word_is_still_a_figure() {
    let mut s = sheets_from(&json!({
        "columns": ["Invoice total", "Number of pupils", "Receipt"],
        "rows": [["1,200", "40", "1001"]]
    }))
    .unwrap()
    .remove(0);
    sheet(&mut s);
    assert_eq!(typed(&s), [Some("num"), Some("int"), Some("text")]);
}

#[test]
fn an_ambiguous_date_is_left_for_the_check() {
    let mut s = sheets_from(&json!({
        "columns": [{"name": "Due", "type": "date"}], "rows": [["05/06/2026"]]
    }))
    .unwrap()
    .remove(0);
    assert!(sheet(&mut s).is_empty());
    assert_eq!(s.rows[0][0], json!("05/06/2026"));
}

#[test]
fn markdown_wrapped_or_escaped_is_read_as_markdown() {
    let (t, said) = markdown(Kind::Doc, "T", "```markdown\n## A\n\nb\n```");
    assert_eq!((t.as_str(), said.len()), ("## A\n\nb", 1));
    let (t, _) = markdown(Kind::Doc, "T", "## A\\n\\nb\\n- c");
    assert_eq!(t, "## A\n\nb\n- c");
    let (t, _) = markdown(Kind::Doc, "T", "---\ntitle: T\n---\n## A");
    assert_eq!(t, "## A");
    for kept in [
        "Use `\\n` for a new line.",
        "```python\nprint(1)\n```",
        "Before\n\n---\n\nAfter",
    ] {
        assert_eq!(markdown(Kind::Doc, "T", kept), (kept.to_string(), vec![]));
    }
}

#[test]
fn a_deck_with_the_wrong_headings_or_only_rules_still_has_its_slides() {
    let (t, _) = markdown(Kind::Slides, "Deck", "# Deck\n\n# Rent\n- a\n\n# Next\n- b");
    assert_eq!(t, "# Deck\n\n## Rent\n- a\n\n## Next\n- b");
    let (t, _) = markdown(Kind::Slides, "Deck", "### Rent\n- a");
    assert_eq!(t, "## Rent\n- a");
    let (t, _) = markdown(
        Kind::Slides,
        "Deck",
        "Slide 1: Rent is high\n- a\n\n---\n\n**Next steps**\n- b",
    );
    assert_eq!(t, "## Rent is high\n- a\n\n\n## Next steps\n- b");
    let kept = "## One\n\n# not a slide\n---\n## Two";
    assert_eq!(markdown(Kind::Slides, "Deck", kept).0, kept);
}
