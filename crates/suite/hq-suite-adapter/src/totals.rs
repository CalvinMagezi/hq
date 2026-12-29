//! Arithmetic a reader would check: a `Total` row whose typed figure is not what the rows above add
//! to, and a `SUM` that stops short of them. A model that does sums in its head, or counts rows
//! from the wrong line, produces a file that looks finished and is wrong, which no layout check
//! sees.
//!
//! Narrow on purpose. A table with a subtotal, tax, discount or balance line is left alone, as is a
//! column of rates, prices or percentages, or one with any cell that is not a plain figure. A
//! warning here should always be worth reading.

use hq_suite_md::ColType;
use hq_suite_xlsx::{is_total_row, typed_number};

/// Row labels that make a column's plain sum the wrong thing to compare with.
const MIXED: &[&str] = &[
    "total", "subtotal", "sub", "vat", "tax", "discount", "balance", "average", "paid", "deposit",
    "less", "net", "opening", "closing", "margin",
];
/// Header words for columns that are not added up.
const NOT_ADDED: &[&str] = &[
    "price", "rate", "per", "average", "avg", "percent", "share", "year", "no", "id", "unit",
    "target", "score", "age",
];

fn figure(cell: &str) -> Option<(f64, usize)> {
    let t = cell.trim().trim_matches(['*', '_']).trim();
    if t.contains('%') {
        return None;
    }
    let n = typed_number(t, &ColType::Num)?;
    let digits = t.trim_end_matches(['/', '=', '-', ')']);
    let decimals = digits.rsplit_once('.').map_or(0, |(_, d)| {
        d.chars().take_while(char::is_ascii_digit).count()
    });
    Some((n, decimals))
}

fn label(row: &[String]) -> String {
    row.first()
        .map(|c| {
            c.trim()
                .trim_matches(['*', '_'])
                .trim()
                .to_ascii_lowercase()
        })
        .unwrap_or_default()
}

/// The body rows a final `Total` row should add up, or `None` when the table is not that simple.
fn plain_total(rows: &[Vec<String>]) -> Option<(&[Vec<String>], &[String])> {
    let (last, body) = rows.split_last()?;
    let head = label(last);
    let plain = matches!(
        head.trim_end_matches(':'),
        "total" | "totals" | "grand total"
    );
    let mixed = body.iter().any(|r| {
        label(r)
            .split(|c: char| !c.is_alphanumeric())
            .any(|w| MIXED.contains(&w))
    });
    (plain && !mixed && body.len() >= 2).then_some((body, last.as_slice()))
}

fn added_column(header: &str) -> bool {
    !header.contains('%')
        && !header
            .split(|c: char| !c.is_alphanumeric())
            .any(|w| NOT_ADDED.contains(&w.to_ascii_lowercase().as_str()))
}

fn shown(n: f64, decimals: usize) -> String {
    let s = format!("{n:.decimals$}");
    let (sign, s) = s.strip_prefix('-').map_or(("", s.as_str()), |r| ("-", r));
    let (whole, fraction) = s.split_once('.').map_or((s, None), |(w, f)| (w, Some(f)));
    let mut grouped = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(c);
    }
    match fraction {
        Some(f) => format!("{sign}{grouped}.{f}"),
        None => format!("{sign}{grouped}"),
    }
}

/// Faults in one table of words and figures (`rows` without the header). `place` names it in the
/// warning: `The table under "Price"`.
pub fn table(header: &[String], rows: &[Vec<String>], place: &str) -> Vec<String> {
    let mut out = Vec::new();
    let Some((body, last)) = plain_total(rows) else {
        return out;
    };
    for (c, name) in header.iter().enumerate().skip(1) {
        if !added_column(name) {
            continue;
        }
        let Some((said, mut decimals)) = last.get(c).and_then(|t| figure(t)) else {
            continue;
        };
        let mut sum = 0.0;
        let mut count = 0usize;
        let all_figures = body.iter().all(|r| {
            let cell = r.get(c).map_or("", |s| s.trim());
            if cell.is_empty() || cell == "-" {
                return true;
            }
            figure(cell).is_some_and(|(n, d)| {
                sum += n;
                count += 1;
                decimals = decimals.max(d);
                true
            })
        });
        if !all_figures || count < 2 {
            continue;
        }
        // Rounded figures may be out by half a place each; whole numbers must agree.
        let slack = if decimals == 0 {
            0.5
        } else {
            count as f64 * 0.5 * 10f64.powi(-(decimals as i32))
        };
        if (sum - said).abs() > slack + 1e-9 {
            out.push(format!(
                "{place}: the Total row says {} under \"{}\" but the rows above add to {}. Correct the total or the rows.",
                shown(said, decimals),
                name.trim().trim_matches(['*', '_']),
                shown(sum, decimals),
            ));
        }
    }
    out
}

fn column_letters(c: usize) -> String {
    hq_suite_calc::column_name(c as u32)
}

/// `=SUM(D2:D3)` as the column letters and the two row numbers, when it is that and no more.
fn one_sum(formula: &str) -> Option<(String, usize, usize)> {
    let inner = formula.trim().to_ascii_uppercase();
    let inner = inner.strip_prefix("=SUM(")?.strip_suffix(')')?.to_string();
    let (a, b) = inner.split_once(':')?;
    let split = |r: &str| -> Option<(String, usize)> {
        let r = r.replace('$', "");
        let at = r.find(|c: char| c.is_ascii_digit())?;
        let (col, row) = r.split_at(at);
        Some((col.to_string(), row.parse().ok()?))
    };
    let ((ca, ra), (cb, rb)) = (split(a.trim())?, split(b.trim())?);
    (ca == cb).then_some((ca, ra, rb))
}

/// Faults in one sheet (`rows` without the header, so `rows[0]` is row 2). Typed totals are
/// compared like a table's; a `SUM` over its own column must reach every row of figures.
pub fn sheet(name: &str, header: &[String], rows: &[Vec<String>]) -> Vec<String> {
    let mut out = table(header, rows, &format!("Sheet \"{name}\""));
    let Some((last, body)) = rows.split_last() else {
        return out;
    };
    if !is_total_row(last) || body.iter().any(|r| is_total_row(r)) || body.is_empty() {
        return out;
    }
    let end = body.len() + 1;
    for (c, formula) in last.iter().enumerate() {
        let Some((col, from, to)) = one_sum(formula) else {
            continue;
        };
        if col != column_letters(c) {
            continue;
        }
        let missed = (2..=end)
            .filter(|row| *row < from || *row > to)
            .filter(|row| {
                body[row - 2].get(c).is_some_and(|t| {
                    let t = t.trim();
                    t.starts_with('=') || figure(t).is_some()
                })
            })
            .count();
        if missed > 0 {
            out.push(format!(
                "Sheet \"{name}\", cell {col}{}: {} leaves out {missed} row{} above it. It should be =SUM({col}2:{col}{end}).",
                end + 1,
                formula.trim(),
                if missed == 1 { "" } else { "s" },
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(lines: &[&str]) -> Vec<Vec<String>> {
        lines
            .iter()
            .map(|l| l.split('|').map(str::to_string).collect())
            .collect()
    }

    fn head(line: &str) -> Vec<String> {
        rows(&[line]).remove(0)
    }

    #[test]
    fn a_typed_total_that_does_not_add_up_is_named_and_a_right_one_is_not() {
        let h = head("Item|Cost (UGX)");
        let bad = rows(&[
            "Setup|2,500,000",
            "Licence|1,200,000",
            "**Total**|**3,900,000**",
        ]);
        let found = table(&h, &bad, "The table");
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("3,900,000") && found[0].contains("3,700,000"));
        let good = rows(&[
            "Setup|UGX 2,500,000",
            "Licence|1,200,000/=",
            "Total|3,700,000",
        ]);
        assert!(table(&h, &good, "The table").is_empty());
    }

    #[test]
    fn tables_that_are_not_a_plain_sum_are_left_alone() {
        let h = head("Item|Cost|Unit price|Share %");
        for t in [
            rows(&["a|10|5|50", "b|20|5|50", "VAT|5||", "Total|35|9|7"]),
            rows(&["a|10|5|50", "Subtotal|10||", "Total|99||"]),
            rows(&["a|ten|5|50", "b|20|5|50", "Total|99|9|7"]),
        ] {
            assert!(table(&h, &t, "t").is_empty(), "{t:?}");
        }
        // Prices and shares are not added up, and rounded parts may be a little out.
        let t = rows(&["a|1.3|5|33", "b|1.3|5|33", "Total|2.7|5|100"]);
        assert!(table(&h, &t, "t").is_empty());
    }

    #[test]
    fn a_sum_that_stops_short_is_named() {
        let h = head("Item|Cost");
        let t = rows(&["a|1", "b|2", "c|3", "Total|=SUM(B2:B3)"]);
        let found = sheet("S", &h, &t);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found[0].contains("B5") && found[0].contains("=SUM(B2:B4)"),
            "{found:?}"
        );
        let t = rows(&["a|1", "b|2", "c|3", "Total|=SUM($B$2:$B$4)"]);
        assert!(sheet("S", &h, &t).is_empty());
    }
}
