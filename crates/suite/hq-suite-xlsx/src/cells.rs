//! Turning the rows of a sheet block into typed cells, formulas and styles.

use hq_suite_calc::{CalcError, FUNCTIONS, Value, Workbook, column_name};
use hq_suite_md::ColType;

use crate::{MAX_SHEET_NAME, SheetSpec, XlsxReport};

/// Formulas longer than this are written as text.
const MAX_FORMULA_CHARS: usize = 8_192;
/// Column width limits, in characters.
const MIN_WIDTH: usize = 8;
const MAX_WIDTH: usize = 50;
/// Days between 1899-12-30 (the spreadsheet epoch) and 1970-01-01.
const EPOCH_OFFSET_DAYS: i64 = 25_569;

/// How a cell is drawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Style {
    /// The file's default look, and all an exchange sheet's cells use unless they are typed.
    Plain,
    /// Words, `TRUE` and `FALSE`: a small indent, so a number that ends in the column before does
    /// not touch them. `wrap` is for a cell longer than its column may grow.
    Text {
        wrap: bool,
    },
    /// A number with no format of its own.
    Number,
    Header,
    /// A header over a column of numbers, aligned the way the numbers are.
    HeaderRight,
    Int,
    Pct,
    Date,
    Money(String),
}

#[derive(Debug, Clone)]
pub(crate) enum Cell {
    Text(String),
    Number(f64, Style),
    Bool(bool),
    Formula {
        text: String,
        value: Option<CachedValue>,
        style: Style,
    },
}

#[derive(Debug, Clone)]
pub(crate) enum CachedValue {
    Number(f64),
    Text(String),
    Bool(bool),
    Error(String),
}

/// Exchange-only sheet options. A stock sheet has none, and its bytes do not change.
#[derive(Debug, Clone, Default)]
pub(crate) struct Layout {
    pub hidden_cols: Vec<u32>,
    pub unlocked_cols: Vec<u32>,
}

pub(crate) struct BuiltSheet {
    pub name: String,
    pub hidden: bool,
    pub layout: Option<Layout>,
    /// Rows of (column, cell), header first. Blank cells are absent.
    pub rows: Vec<Vec<(u32, Cell)>>,
    pub widths: Vec<usize>,
    /// Rows under the first one that are headings too, so the header the filter and the frozen
    /// line sit under is row `heading_rows`.
    pub heading_rows: usize,
    /// Zero-based row indexes (header is row 0) that are total rows: they get their own look.
    pub total_rows: Vec<usize>,
    /// Columns whose header is right-aligned over numbers.
    pub numeric_cols: Vec<u32>,
}

pub(crate) struct Built {
    pub sheets: Vec<BuiltSheet>,
    pub report: XlsxReport,
    pub style: crate::XlsxStyle,
}

pub(crate) fn build(specs: &[SheetSpec], today: Option<f64>) -> Built {
    build_with(specs, true, today)
}

/// With `formulas` off no cell is a formula: text that starts with `=` stays text.
pub(crate) fn build_with(specs: &[SheetSpec], formulas: bool, today: Option<f64>) -> Built {
    let names = unique_names(specs);
    let mut book = Workbook::new();
    // `TODAY()` works out only where the engine is told the date; without it every formula that
    // uses it, or reads one that does, would be reported as broken. The formula itself is still
    // saved with no value, so the program that opens the file works out its own date.
    if let Some(days) = today {
        book.set_clock(days);
    }
    let indices: Vec<usize> = names
        .iter()
        .map(|n| book.add_sheet(n).unwrap_or(0))
        .collect();
    let mut report = XlsxReport {
        sheets: specs.len(),
        ..XlsxReport::default()
    };
    // First pass: decide which cells are formulas and put every cell in the engine, so a formula
    // may read any other cell or sheet before anything is evaluated.
    let mut kinds: Vec<Vec<Vec<Option<String>>>> = Vec::new();
    for (spec, &si) in specs.iter().zip(&indices) {
        let mut sheet_kinds = Vec::new();
        for (r, row) in spec.rows.iter().enumerate() {
            let mut row_kinds = Vec::new();
            let types: &[ColType] = if r < spec.heading_rows {
                &[]
            } else {
                &spec.types
            };
            for (c, text) in row.iter().enumerate() {
                let formula = formula_body(text).filter(|f| {
                    if !formulas {
                        return false;
                    }
                    let ok = formula_is_safe(f) && book.formula_parses(si, f);
                    if !ok {
                        report.formulas_as_text += 1;
                    }
                    ok
                });
                let input = match &formula {
                    Some(_) => text.trim().to_string(),
                    None => String::new(),
                };
                if formula.is_some() {
                    book.set(si, c as u32, r as u32 + 1, &input);
                } else if let Some(v) = literal_value(text, types.get(c)) {
                    book.set_value(si, c as u32, r as u32 + 1, v);
                }
                row_kinds.push(formula);
            }
            sheet_kinds.push(row_kinds);
        }
        kinds.push(sheet_kinds);
    }
    // Second pass: read the values back and make the cells.
    let mut sheets = Vec::new();
    let mut more = 0usize;
    for ((spec, &si), sheet_kinds) in specs.iter().zip(&indices).zip(&kinds) {
        let name = names[sheets.len()].clone();
        let mut rows: Vec<Vec<(u32, Cell)>> = Vec::new();
        // Header text is bold and carries a filter arrow, so it needs more room than plain text.
        let mut widths: Vec<usize> = spec.header.iter().map(|h| h.chars().count() + 3).collect();
        let mut total_rows = Vec::new();
        rows.push(
            spec.header
                .iter()
                .enumerate()
                .filter(|(_, h)| !h.is_empty())
                .map(|(c, h)| (c as u32, Cell::Text(h.clone())))
                .collect(),
        );
        for (r, row) in spec.rows.iter().enumerate() {
            let mut out = Vec::new();
            let types: &[ColType] = if r < spec.heading_rows {
                &[]
            } else {
                &spec.types
            };
            if is_total_row(row) {
                total_rows.push(r + 1);
            }
            for (c, text) in row.iter().enumerate() {
                let style = style_for(types.get(c));
                let cell = match &sheet_kinds[r][c] {
                    Some(f) => {
                        report.formulas += 1;
                        let shown = book.get(si, c as u32, r as u32 + 1);
                        if let Value::Err(e) = &shown {
                            warn(
                                &mut report,
                                &mut more,
                                format!(
                                    "Sheet \"{name}\", cell {} (={f}) calculates to {e}.",
                                    cell_ref(c as u32, r + 1)
                                ),
                            );
                        }
                        let value = cached(shown).filter(|_| !reads_the_clock(f));
                        if value.is_none() {
                            report.formulas_without_value += 1;
                        }
                        Some(Cell::Formula {
                            text: f.clone(),
                            value,
                            style,
                        })
                    }
                    None => {
                        // The label of a total row ("Total") sits in whatever column comes first.
                        if let Some(ty) = types.get(c)
                            && is_numeric_type(ty)
                            && !text.trim().is_empty()
                            && !is_total_row(row)
                            && matches!(typed_literal(text, Some(ty)), Typed::Text)
                        {
                            warn(
                                &mut report,
                                &mut more,
                                format!(
                                    "Sheet \"{name}\", cell {}: \"{}\" {}.",
                                    cell_ref(c as u32, r + 1),
                                    text.chars().take(30).collect::<String>(),
                                    if *ty == ColType::Date {
                                        "is not a date HQ can read, so it stays text: write it like 2026-12-31"
                                    } else {
                                        "is not a number, so it stays text in a column typed for numbers"
                                    }
                                ),
                            );
                        }
                        match plain_cell(text, types.get(c), style) {
                            // A line break in a note's table is `<br>`. An exchange sheet (no
                            // formulas) comes back to be compared, so its text stays as it is.
                            Some(Cell::Text(t)) if formulas => Some(Cell::Text(line_breaks(t))),
                            cell => cell,
                        }
                    }
                };
                if let Some(cell) = cell {
                    if widths.len() <= c {
                        widths.resize(c + 1, 0);
                    }
                    widths[c] = widths[c].max(shown_len(&cell));
                    out.push((c as u32, cell));
                }
            }
            rows.push(out);
        }
        sheets.push(BuiltSheet {
            name,
            hidden: false,
            layout: None,
            heading_rows: spec.heading_rows.min(spec.rows.len()),
            rows,
            widths: widths
                .into_iter()
                .map(|w| w.clamp(MIN_WIDTH, MAX_WIDTH))
                .collect(),
            total_rows,
            numeric_cols: spec
                .types
                .iter()
                .enumerate()
                .filter(|(_, t)| {
                    matches!(
                        t,
                        ColType::Int | ColType::Num | ColType::Pct | ColType::Money(_)
                    )
                })
                .map(|(i, _)| i as u32)
                .collect(),
        });
    }
    if more > 0 {
        report.warnings.push(format!("{more} more like these."));
    }
    Built {
        sheets,
        report,
        style: crate::XlsxStyle::default(),
    }
}

/// Whether a row is a total row: its first filled cell starts with `total`, `grand total` or
/// `subtotal`, as a ledger's closing line does.
pub fn is_total_row(row: &[String]) -> bool {
    let first = row.iter().map(|c| c.trim()).find(|c| !c.is_empty());
    first.is_some_and(|c| {
        let lower = c.to_ascii_lowercase();
        ["total", "grand total", "subtotal", "sub-total"]
            .iter()
            .any(|w| {
                lower == *w
                    || lower.starts_with(&format!("{w} "))
                    || lower.starts_with(&format!("{w}:"))
            })
    })
}

/// How wide a column must be to show this cell as the program will draw it: the calculated value
/// of a formula and the number format's own text (`UGX 12,650,000`, `19.0%`), not what was typed.
fn shown_len(cell: &Cell) -> usize {
    let n = match cell {
        Cell::Text(t) => t.lines().map(|l| l.chars().count()).max().unwrap_or(0),
        Cell::Bool(_) => 5,
        Cell::Number(n, style) => shown_number(*n, style).chars().count(),
        Cell::Formula { value, style, .. } => match value {
            Some(CachedValue::Number(n)) => shown_number(*n, style).chars().count(),
            Some(CachedValue::Text(t)) => t.chars().count(),
            Some(CachedValue::Bool(_)) => 5,
            Some(CachedValue::Error(e)) => e.chars().count(),
            // No value stored: the program works it out, so leave room for a common size.
            None => 14,
        },
    };
    n + 2
}

/// Whether a cell's words run past the widest a column grows, so it wraps instead of spilling over
/// the next column or being cut there.
fn wraps(cell: &Cell) -> bool {
    matches!(cell, Cell::Text(t) if t.contains('\n')) || shown_len(cell) > MAX_WIDTH
}

/// The style a cell under the header is written with. An exchange sheet keeps the default look.
pub(crate) fn body_style(cell: &Cell, exchange: bool) -> Style {
    let text = || Style::Text { wrap: wraps(cell) };
    match cell {
        Cell::Text(_) | Cell::Bool(_) if exchange => Style::Plain,
        Cell::Text(_) | Cell::Bool(_) => text(),
        Cell::Number(_, s) | Cell::Formula { style: s, .. } if *s != Style::Plain || exchange => {
            s.clone()
        }
        Cell::Formula {
            value: Some(CachedValue::Text(_) | CachedValue::Bool(_)),
            ..
        } => text(),
        Cell::Number(..) | Cell::Formula { .. } => Style::Number,
    }
}

/// A number as its column's format draws it, close enough to size a column by.
fn shown_number(n: f64, style: &Style) -> String {
    match style {
        Style::Pct => format!("{:.1}%", n * 100.0),
        Style::Date => "yyyy-mm-dd".to_string(),
        Style::Int => group(n, 0),
        Style::Money(code) => {
            let decimals = usize::from(!crate::package::is_whole_currency(code)) * 2;
            format!("{} {}", code, group(n, decimals))
        }
        _ => format!("{n}"),
    }
}

/// `12650000.5` as `12,650,001` or `12,650,000.50`.
fn group(n: f64, decimals: usize) -> String {
    let text = format!("{:.*}", decimals, n.abs());
    let (whole, frac) = text.split_once('.').unwrap_or((&text, ""));
    let mut out = String::new();
    for (i, ch) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    if !frac.is_empty() {
        out.push('.');
        out.push_str(frac);
    }
    if n < 0.0 {
        out.insert(0, '-');
    }
    out
}

/// Lists a warning while there is room for it, else counts it.
fn warn(report: &mut XlsxReport, more: &mut usize, line: String) {
    if report.warnings.len() < crate::MAX_WARNINGS {
        report.warnings.push(line);
    } else {
        *more += 1;
    }
}

fn is_numeric_type(ty: &ColType) -> bool {
    matches!(
        ty,
        ColType::Int | ColType::Num | ColType::Pct | ColType::Money(_) | ColType::Date
    )
}

/// The formula's body when the cell is a formula: `=B2*C2` gives `B2*C2`.
fn formula_body(text: &str) -> Option<String> {
    let body = text.trim_start().strip_prefix('=')?.trim();
    (!body.is_empty()).then(|| body.to_string())
}

/// Whether a formula may be written as one: short, no external or DDE syntax, and every function
/// it calls is on the engine's list.
pub fn formula_is_safe(formula: &str) -> bool {
    if formula.chars().count() > MAX_FORMULA_CHARS {
        return false;
    }
    let mut in_text = false;
    let mut word = String::new();
    for c in formula.chars() {
        if c == '"' {
            in_text = !in_text;
            word.clear();
            continue;
        }
        if in_text {
            continue;
        }
        if matches!(c, '[' | ']' | '|' | '{' | '}' | '\\') {
            return false;
        }
        if c.is_alphanumeric() || c == '_' || c == '.' {
            word.push(c);
            continue;
        }
        if c == '(' && !word.is_empty() && !is_function(&word) {
            return false;
        }
        word.clear();
    }
    true
}

fn is_function(name: &str) -> bool {
    // `TODAY` and `NOW` are not in the engine's list (it works them out only when it is given a
    // clock), but they are ordinary Excel functions: written as formulas, with no saved value, so
    // the program that opens the file calculates them.
    FUNCTIONS
        .iter()
        .chain(["TODAY", "NOW"].iter())
        .any(|f| f.eq_ignore_ascii_case(name))
}

/// Whether the formula itself calls `TODAY` or `NOW`: its answer is the reader's, never ours.
fn reads_the_clock(formula: &str) -> bool {
    let upper = formula.to_ascii_uppercase();
    upper.contains("TODAY(") || upper.contains("NOW(")
}

fn style_for(ty: Option<&ColType>) -> Style {
    match ty {
        Some(ColType::Int) => Style::Int,
        Some(ColType::Pct) => Style::Pct,
        Some(ColType::Date) => Style::Date,
        Some(ColType::Money(code)) => Style::Money(code.clone()),
        _ => Style::Plain,
    }
}

/// A literal as the engine should hold it, so formulas can read it. `None` for a blank cell.
fn literal_value(text: &str, ty: Option<&ColType>) -> Option<Value> {
    if text.trim().is_empty() {
        return None;
    }
    Some(match typed_literal(text, ty) {
        Typed::Number(n) => Value::Num(n),
        Typed::Bool(b) => Value::Bool(b),
        Typed::Text => Value::Text(text.to_string()),
    })
}

enum Typed {
    Number(f64),
    Bool(bool),
    Text,
}

fn typed_literal(text: &str, ty: Option<&ColType>) -> Typed {
    let t = text.trim();
    match ty {
        Some(ColType::Int | ColType::Num | ColType::Money(_)) => {
            parse_number(t).map_or(Typed::Text, Typed::Number)
        }
        Some(ColType::Pct) => match t.strip_suffix('%') {
            Some(p) => parse_number(p).map_or(Typed::Text, |n| Typed::Number(n / 100.0)),
            None => parse_number(t).map_or(Typed::Text, Typed::Number),
        },
        Some(ColType::Date) => parse_date(t)
            .or_else(|| parse_serial(t))
            .map_or(Typed::Text, Typed::Number),
        Some(ColType::Bool) => match t.to_ascii_uppercase().as_str() {
            "TRUE" => Typed::Bool(true),
            "FALSE" => Typed::Bool(false),
            _ => Typed::Text,
        },
        _ => Typed::Text,
    }
}

/// The number a person meant by what they typed in a column of amounts, counts or percentages:
/// `150,000`, `UGX 98,000`, `(40)`, `15%`. `None` in any other kind of column, or for words.
pub fn typed_number(text: &str, ty: &ColType) -> Option<f64> {
    match (
        is_numeric_type(ty) && *ty != ColType::Date,
        typed_literal(text, Some(ty)),
    ) {
        (true, Typed::Number(n)) => Some(n),
        _ => None,
    }
}

fn plain_cell(text: &str, ty: Option<&ColType>, style: Style) -> Option<Cell> {
    if text.trim().is_empty() {
        return None;
    }
    Some(match typed_literal(text, ty) {
        Typed::Number(n) => Cell::Number(n, style),
        Typed::Bool(b) => Cell::Bool(b),
        Typed::Text => Cell::Text(text.to_string()),
    })
}

/// `2,700,000`, `UGX 2,700,000`, `150,000/=`, `$12.50`, `(40)` and `-3` as numbers; anything else is
/// not. Words beside a number (`about 5`, `Room 12`) are words, and so are digits a comma or a
/// space splits in some other way (`1,5`), since reading those as 15 would be wrong without a sign.
fn parse_number(text: &str) -> Option<f64> {
    let mut t = text.trim();
    let mut negative = false;
    if let Some(inner) = t.strip_prefix('(').and_then(|t| t.strip_suffix(')')) {
        negative = true;
        t = inner.trim();
    }
    if let Some(rest) = t.strip_prefix('-') {
        negative = !negative;
        t = rest.trim_start();
    }
    let first_digit = t.find(|c: char| c.is_ascii_digit())?;
    let sign_or_point = t[..first_digit].trim_end_matches(['-', '+', '.']).len();
    let (before, rest) = t.split_at(sign_or_point);
    let end = rest
        .rfind(|c: char| c.is_ascii_digit())
        .map_or(0, |i| i + 1);
    let (number, after) = rest.split_at(end);
    let after = after.strip_prefix('.').unwrap_or(after).trim();
    if !is_currency_mark(before.trim())
        || !(matches!(after, "/=" | "/-") || is_currency_mark(after))
    {
        return None;
    }
    let (whole, fraction) = number.split_once('.').unwrap_or((number, ""));
    let mut groups = whole.trim_start_matches(['-', '+']).split([',', ' ']);
    let first = groups.next().unwrap_or("").len();
    let rest: Vec<&str> = groups.collect();
    let grouped = !rest.is_empty();
    if grouped && (!(1..=3).contains(&first) || rest.iter().any(|g| g.len() != 3)) {
        return None;
    }
    if fraction.contains([',', ' ']) {
        return None;
    }
    let cleaned: String = number.chars().filter(|c| !matches!(c, ',' | ' ')).collect();
    let n: f64 = cleaned.parse().ok().filter(|n: &f64| n.is_finite())?;
    Some(if negative { -n } else { n })
}

fn line_breaks(text: String) -> String {
    if !text.contains("<br") && !text.contains("<BR") {
        return text;
    }
    ["<br>", "<br/>", "<br />", "<BR>", "<BR/>", "<BR />"]
        .iter()
        .fold(text, |t, tag| t.replace(tag, "\n"))
        .split('\n')
        .map(str::trim)
        .collect::<Vec<_>>()
        .join("\n")
}

/// Nothing, a currency sign, a three-letter code or one of the ways people here write shillings.
fn is_currency_mark(text: &str) -> bool {
    let t = text.strip_suffix('.').unwrap_or(text);
    let code = t.len() == 3 && t.chars().all(|c| c.is_ascii_uppercase());
    code || matches!(
        t.to_ascii_lowercase().as_str(),
        "" | "$"
            | "us$"
            | "\u{20ac}"
            | "\u{a3}"
            | "ugx"
            | "ush"
            | "ushs"
            | "sh"
            | "shs"
            | "ksh"
            | "kes"
            | "tsh"
            | "usd"
            | "eur"
            | "gbp"
    )
}

/// A spreadsheet's own date serial (`46329`, or `46329.5` with a time), which is how an imported
/// workbook's dates are held: one that cannot be a date (a year 1900 or earlier, past 9999) is not.
fn parse_serial(text: &str) -> Option<f64> {
    let n: f64 = text.trim().parse().ok()?;
    (n.is_finite() && (1.0..2_958_466.0).contains(&n)).then_some(n)
}

/// An ISO date (`2026-11-18`) as a spreadsheet serial number.
fn parse_date(text: &str) -> Option<f64> {
    let mut parts = text.get(..10)?.split('-');
    let (y, m, d): (i64, i64, i64) = (
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    );
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || !(1900..=9999).contains(&y) {
        return None;
    }
    // Days from the civil date to 1970-01-01, then to the spreadsheet's epoch.
    let (y2, m2) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * m2 + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days_since_unix = era * 146_097 + doe - 719_468;
    Some((days_since_unix + EPOCH_OFFSET_DAYS) as f64)
}

fn cached(v: Value) -> Option<CachedValue> {
    match v {
        Value::Num(n) if n.is_finite() => Some(CachedValue::Number(n)),
        Value::Num(_) | Value::Empty => None,
        Value::Text(t) => Some(CachedValue::Text(t)),
        Value::Bool(b) => Some(CachedValue::Bool(b)),
        Value::Err(CalcError::Circular | CalcError::Name) => None,
        Value::Err(e) => Some(CachedValue::Error(e.to_string())),
    }
}

/// Sheet names Excel accepts: at most 31 characters, none of `[]:*?/\`, no blank, unique.
fn unique_names(specs: &[SheetSpec]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (i, spec) in specs.iter().enumerate() {
        let mut base: String = spec
            .name
            .chars()
            .map(|c| {
                if "[]:*?/\\".contains(c) || c.is_control() {
                    '-'
                } else {
                    c
                }
            })
            .collect();
        base = base.trim().trim_matches('\'').to_string();
        if base.is_empty() {
            base = format!("Sheet{}", i + 1);
        }
        let mut name: String = base.chars().take(MAX_SHEET_NAME).collect();
        let mut n = 2;
        while out.iter().any(|o| o.eq_ignore_ascii_case(&name)) {
            let suffix = format!(" {n}");
            let keep = MAX_SHEET_NAME - suffix.chars().count();
            name = format!("{}{suffix}", base.chars().take(keep).collect::<String>());
            n += 1;
        }
        out.push(name);
    }
    out
}

/// A1-style reference for a zero-based column and row.
pub(crate) fn cell_ref(col: u32, row: usize) -> String {
    format!("{}{}", column_name(col), row + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amounts_are_read_the_ways_people_write_them_and_words_are_not_amounts() {
        for (text, wanted) in [
            ("2,700,000", 2_700_000.0),
            ("2 700 000", 2_700_000.0),
            ("UGX 2,700,000", 2_700_000.0),
            ("UGX -500", -500.0),
            ("-UGX 500", -500.0),
            ("ush 4,500", 4_500.0),
            ("150,000/=", 150_000.0),
            ("Shs. 150,000/=", 150_000.0),
            ("98,000 UGX", 98_000.0),
            ("$12.50", 12.5),
            ("(40)", -40.0),
            ("(1,250.75)", -1_250.75),
            (".5", 0.5),
            ("-3", -3.0),
            ("1200", 1_200.0),
        ] {
            assert_eq!(parse_number(text), Some(wanted), "{text}");
        }
        for words in [
            "",
            "about 5",
            "Room 12",
            "1,5",
            "12,34",
            "5 10",
            "3 bags",
            "1.2.3",
            "2026-12-01",
            "n/a",
            "UGX",
            "-",
        ] {
            assert_eq!(parse_number(words), None, "{words}");
        }
    }

    #[test]
    fn a_line_break_written_in_a_note_is_one_in_the_cell() {
        assert_eq!(line_breaks("Rice <br> basmati".into()), "Rice\nbasmati");
        assert_eq!(line_breaks("a < b".into()), "a < b");
    }
}
