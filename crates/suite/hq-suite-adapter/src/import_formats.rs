//! What a workbook's number formats say about a column, for the imported sheet's column types:
//! a column shown as percentages is `pct`, one shown with a currency is that currency. The cells
//! keep their raw numbers (a note's cells stay raw); the type is what puts the percent sign or the
//! currency back when the sheet is printed or sent as a workbook.

use std::collections::HashMap;

/// The column type word a column of cells with these format codes should have, if its formats
/// agree on one: `pct`, or a lowercase currency code such as `ugx`.
pub fn column_type(codes: &[Option<&String>]) -> Option<String> {
    let coded: Vec<&str> = codes.iter().flatten().map(|c| c.as_str()).collect();
    // Most of the column's numbers must carry a format, and all those that do must agree.
    if coded.is_empty() || coded.len() * 2 < codes.len() {
        return None;
    }
    let kinds: Vec<Option<String>> = coded.iter().map(|c| kind_of(c)).collect();
    let first = kinds.first()?.clone()?;
    kinds
        .iter()
        .all(|k| k.as_deref() == Some(first.as_str()))
        .then_some(first)
}

fn kind_of(code: &str) -> Option<String> {
    // Only the first section applies to a positive number.
    let first = code.split(';').next().unwrap_or(code);
    let quoted = quoted_text(first);
    let bare = unquoted(first);
    if bare.contains('%') {
        return Some("pct".into());
    }
    // `[$UGX-409]`, `"UGX" #,##0`, `UGX #,##0`.
    let mut candidates: Vec<String> = quoted;
    if let Some(start) = first.find("[$") {
        let rest = &first[start + 2..];
        let end = rest.find([']', '-']).unwrap_or(rest.len());
        candidates.push(rest[..end].to_string());
    }
    candidates.extend(
        bare.split(|c: char| !c.is_ascii_alphabetic())
            .map(str::to_string),
    );
    for c in candidates {
        let c = c.trim();
        if c.len() == 3 && c.chars().all(|ch| ch.is_ascii_uppercase()) && !is_format_word(c) {
            return Some(c.to_ascii_lowercase());
        }
    }
    // A symbol, quoted or not, outside any `[...]` section (`[$-409]` only names a locale).
    let mut symbols = String::new();
    let mut inside = false;
    for ch in first.chars() {
        match ch {
            '[' => inside = true,
            ']' => inside = false,
            _ if !inside => symbols.push(ch),
            _ => {}
        }
    }
    if symbols.contains('$') {
        return Some("usd".into());
    }
    if symbols.contains('€') {
        return Some("eur".into());
    }
    if symbols.contains('£') {
        return Some("gbp".into());
    }
    None
}

/// Words of three capital letters that are format syntax, not a currency.
fn is_format_word(w: &str) -> bool {
    matches!(w, "AM" | "PM" | "GMT" | "UTC") || w.len() != 3
}

fn quoted_text(code: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut parts = code.split('"');
    parts.next();
    while let (Some(inside), _) = (parts.next(), parts.next()) {
        out.push(inside.to_string());
    }
    out
}

fn unquoted(code: &str) -> String {
    code.split('"').step_by(2).collect::<Vec<_>>().join(" ")
}

/// The format code of the cell at (row, col) of a tab, if the workbook gave one.
pub fn code_at<'a>(
    all: &'a HashMap<String, HashMap<(u32, u32), String>>,
    sheet: &str,
    row: u32,
    col: u32,
) -> Option<&'a String> {
    all.get(sheet)?.get(&(row, col))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(code: &str) -> Option<String> {
        let c = code.to_string();
        column_type(&[Some(&c), Some(&c)])
    }

    #[test]
    fn percent_and_currency_codes_are_recognised() {
        assert_eq!(one("0.0%").as_deref(), Some("pct"));
        assert_eq!(one("0%").as_deref(), Some("pct"));
        assert_eq!(one(r##""UGX" #,##0"##).as_deref(), Some("ugx"));
        assert_eq!(one("[$KES-441] #,##0.00").as_deref(), Some("kes"));
        assert_eq!(one("UGX #,##0").as_deref(), Some("ugx"));
        assert_eq!(one(r##""$"#,##0.00"##).as_deref(), Some("usd"));
        assert_eq!(one("$#,##0.00_);($#,##0.00)").as_deref(), Some("usd"));
    }

    #[test]
    fn plain_and_literal_percent_signs_are_not_percentages() {
        assert_eq!(one("#,##0"), None);
        assert_eq!(one("0.00"), None);
        // A percent sign inside quotes is a label, not a scale.
        assert_eq!(one(r#"0"%""#), None);
    }

    #[test]
    fn a_column_needs_most_cells_formatted_and_all_of_them_agreeing() {
        let pct = "0.0%".to_string();
        let plain = "#,##0".to_string();
        assert_eq!(column_type(&[Some(&pct), None, None]), None);
        assert_eq!(
            column_type(&[Some(&pct), Some(&pct), None]).as_deref(),
            Some("pct")
        );
        assert_eq!(column_type(&[Some(&pct), Some(&plain)]), None);
    }
}
