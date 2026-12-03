//! The pieces a personal ledger workbook needs: a clock the caller supplies, `CHOOSE`,
//! `SUMPRODUCT` over plain ranges, Google's open-ended ranges (`A2:A`) and the regex functions.

use super::*;

const NAME: Value = Value::Err(CalcError::Name);
const NA: Value = Value::Err(CalcError::Na);
const VALUE: Value = Value::Err(CalcError::Value);

fn n(x: f64) -> Value {
    Value::Num(x)
}

fn t(s: &str) -> Value {
    Value::Text(s.into())
}

fn eval_with(cells: &[(&str, &str)], clock: Option<f64>, f: &str) -> Value {
    let mut s = Sheet::new();
    for (at, text) in cells {
        let (c, r) = parse_cell_ref(at).unwrap();
        s.set(c, r, text);
    }
    if let Some(days) = clock {
        s.set_clock(days);
    }
    let (c, r) = parse_cell_ref("Z99").unwrap();
    s.set(c, r, &format!("={f}"));
    s.get(c, r)
}

fn ev(f: &str) -> Value {
    eval_with(&[], None, f)
}

/// 2026-12-03 is day 20790 since 1970-01-01 and serial 46359 in a spreadsheet.
const DEC_3_2026: f64 = 20790.0;

#[test]
fn today_and_now_work_only_where_the_caller_gave_a_clock() {
    assert_eq!(ev("TODAY()"), NAME);
    assert_eq!(ev("NOW()"), NAME);
    assert_eq!(eval_with(&[], Some(DEC_3_2026), "TODAY()"), n(46359.0));
    assert_eq!(
        eval_with(&[], Some(DEC_3_2026 + 0.5), "TODAY()"),
        n(46359.0)
    );
    assert_eq!(eval_with(&[], Some(DEC_3_2026 + 0.5), "NOW()"), n(46359.5));
    // Days away, the way a calendar column uses it.
    assert_eq!(
        eval_with(&[("A1", "46365")], Some(DEC_3_2026), "A1-TODAY()"),
        n(6.0)
    );
    assert_eq!(
        eval_with(&[], Some(DEC_3_2026), "YEAR(TODAY())*100+MONTH(TODAY())"),
        n(202612.0)
    );
    assert_eq!(eval_with(&[], Some(DEC_3_2026), "TODAY(1)"), VALUE);
}

#[test]
fn a_clock_reaches_every_sheet_of_a_workbook() {
    let mut b = Workbook::new();
    let (a, c) = (b.add_sheet("A").unwrap(), b.add_sheet("C").unwrap());
    b.set_clock(DEC_3_2026);
    b.set(a, 0, 0, "=TODAY()");
    b.set(c, 0, 0, "=A!A1+1");
    assert_eq!(b.get(c, 0, 0), n(46360.0));
}

#[test]
fn choose_picks_one_argument_and_works_out_only_that_one() {
    assert_eq!(ev("CHOOSE(2,10,20,30)"), n(20.0));
    assert_eq!(ev("CHOOSE(2.9,10,20,30)"), n(20.0));
    assert_eq!(ev("CHOOSE(3,\"a\",\"b\",\"c\")"), t("c"));
    assert_eq!(ev("CHOOSE(0,10,20)"), VALUE);
    assert_eq!(ev("CHOOSE(3,10,20)"), VALUE);
    assert_eq!(ev("CHOOSE(1,10,1/0)"), n(10.0));
    assert_eq!(ev("CHOOSE(2,10,1/0)"), Value::Err(CalcError::Div0));
}

#[test]
fn sumproduct_over_plain_ranges_matches_excel() {
    let cells = [
        ("A1", "2"),
        ("A2", "3"),
        ("A3", "x"),
        ("B1", "10"),
        ("B2", "20"),
        ("B3", "30"),
        ("C1", "1"),
    ];
    // Text counts as zero, as in Excel.
    assert_eq!(eval_with(&cells, None, "SUMPRODUCT(A1:A3,B1:B3)"), n(80.0));
    assert_eq!(eval_with(&cells, None, "SUMPRODUCT(B1:B3)"), n(60.0));
    assert_eq!(eval_with(&cells, None, "SUMPRODUCT(A1:A3,B1:B2)"), VALUE);
    // Array arithmetic inside the call is not supported: cannot calculate, never a guess.
    assert_eq!(eval_with(&cells, None, "SUMPRODUCT((A1:A3>1)*B1:B3)"), NAME);
}

#[test]
fn an_open_ended_range_runs_to_the_last_row_in_use() {
    let cells = [
        ("A1", "header"),
        ("A2", "5"),
        ("A3", "7"),
        ("B1", "k"),
        ("B2", "x"),
        ("B3", "y"),
    ];
    assert_eq!(eval_with(&cells, None, "SUM($A$2:$A)"), n(12.0));
    assert_eq!(eval_with(&cells, None, "MAX(A2:A)"), n(7.0));
    assert_eq!(eval_with(&cells, None, "COUNTA(B2:B)"), n(2.0));
    assert_eq!(eval_with(&cells, None, "SUMIFS(A2:A,B2:B,\"y\")"), n(7.0));
    // Rows added later are read too.
    let more = [("A2", "5"), ("A9", "100")];
    assert_eq!(eval_with(&more, None, "SUM(A2:A)"), n(105.0));
}

#[test]
fn regexmatch_matches_anywhere_in_the_text_like_sheets() {
    assert_eq!(
        ev("REGEXMATCH(\"Paid 7 Oct\",\"^(Paid|Received)\")"),
        Value::Bool(true)
    );
    assert_eq!(ev("REGEXMATCH(\"Unpaid\",\"^Paid\")"), Value::Bool(false));
    assert_eq!(ev("REGEXMATCH(\"abc\",\"b\")"), Value::Bool(true));
    assert_eq!(ev("REGEXMATCH(12345,\"^1\\d+5$\")"), Value::Bool(true));
    // A pattern that does not compile is #VALUE!.
    assert_eq!(ev("REGEXMATCH(\"a\",\"(\")"), VALUE);
}

#[test]
fn regexextract_returns_the_group_or_the_whole_match() {
    assert_eq!(ev("REGEXEXTRACT(\"inv-0042\",\"\\d+\")"), t("0042"));
    assert_eq!(ev("REGEXEXTRACT(\"inv-0042\",\"inv-(\\d+)\")"), t("0042"));
    assert_eq!(ev("REGEXEXTRACT(\"abc\",\"\\d+\")"), NA);
    // Two groups would return two cells in Sheets: cannot calculate.
    assert_eq!(ev("REGEXEXTRACT(\"a-b\",\"(a)-(b)\")"), NAME);
}

#[test]
fn regexreplace_replaces_every_match() {
    assert_eq!(
        ev("REGEXREPLACE(\"+256 770 000\",\"\\D\",\"\")"),
        t("256770000")
    );
    assert_eq!(
        ev("REGEXREPLACE(\"a1b22\",\"(\\d+)\",\"<$1>\")"),
        t("a<1>b<22>")
    );
    assert_eq!(ev("REGEXREPLACE(\"abc\",\"x\",\"y\")"), t("abc"));
}

#[test]
fn a_hostile_pattern_is_refused_not_run() {
    let long = "a".repeat(600);
    assert_eq!(ev(&format!("REGEXMATCH(\"a\",\"{long}\")")), VALUE);
    // Too large once compiled.
    assert_eq!(ev("REGEXMATCH(\"a\",\"((a{100}){100}){100}\")"), VALUE);
}
