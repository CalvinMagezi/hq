//! What `office_create` puts right before a note is written, so a small model's near-misses still
//! make a good file: columns given as plain words, rows given as objects, `"12,000"` left as words
//! in a column of money, `40` in a column of percentages, `23/12/2026` in a column of dates,
//! Markdown wrapped in a code fence or with its newlines written as `\n`, and a deck whose slides
//! start with the wrong kind of heading.
//!
//! Every change is one the writer plainly meant. Where two readings are possible (`05/06/2026`
//! with nothing else in the column to say which is the day) the value is left alone and the check
//! names it. Each change is said back in a sentence, so nothing is altered silently.

use anyhow::{Context, Result, bail};
use hq_suite_md::ColType;
use hq_suite_xlsx::typed_number;
use serde_json::{Map, Value};

use crate::author::{ColumnInput, Kind, SheetInput};

/// Currency codes a column header may name: `Amount (UGX)`.
const CODES: &[&str] = &["ugx", "kes", "tzs", "rwf", "usd", "eur", "gbp"];
/// Header words that say a column labelled like that is a figure after all: `Invoice total`,
/// `Number of pupils`.
const FIGURE_WORDS: &[&str] = &[
    "amount", "total", "cost", "price", "value", "fee", "paid", "balance", "count", "of",
];
/// Header words that make a column of digits a label and not an amount.
const LABEL_WORDS: &[&str] = &[
    "id",
    "no",
    "number",
    "phone",
    "tel",
    "mobile",
    "contact",
    "code",
    "account",
    "acc",
    "ref",
    "reference",
    "tin",
    "nin",
    "serial",
    "year",
    "receipt",
    "invoice",
    "plot",
    "room",
];

/// `sheets` as a model may send them: a list or one object, or `columns` and `rows` beside the
/// title; columns as names or `{name, type}`; rows as lists or as objects keyed by column name.
pub fn sheets_from(args: &Value) -> Result<Vec<SheetInput>> {
    let given = args.get("sheets").filter(|v| !v.is_null());
    // A list sent as a string of JSON.
    let decoded = given
        .and_then(Value::as_str)
        .and_then(|s| serde_json::from_str::<Value>(s).ok());
    let list: Vec<&Value> = match decoded.as_ref().or(given) {
        Some(Value::Array(a)) => a.iter().collect(),
        Some(one @ Value::Object(_)) => vec![one],
        Some(_) => bail!("`sheets` must be a list of {{name, columns, rows}}"),
        None if args.get("columns").is_some() || args.get("rows").is_some() => vec![args],
        None => Vec::new(),
    };
    list.iter()
        .enumerate()
        .map(|(i, sheet)| one_sheet(sheet, i))
        .collect()
}

fn one_sheet(sheet: &Value, index: usize) -> Result<SheetInput> {
    let n = index + 1;
    let columns = ["columns", "headers", "header"]
        .iter()
        .find_map(|k| sheet.get(*k).and_then(Value::as_array))
        .with_context(|| format!("sheet {n} needs `columns`: a list of names or {{name, type}}"))?
        .iter()
        .map(|c| match c {
            Value::String(name) => Ok(ColumnInput {
                name: name.clone(),
                ty: None,
            }),
            Value::Object(o) => Ok(ColumnInput {
                name: ["name", "title", "header"]
                    .iter()
                    .find_map(|k| o.get(*k).and_then(Value::as_str))
                    .with_context(|| format!("sheet {n}: every column needs a `name`"))?
                    .to_string(),
                ty: o.get("type").and_then(Value::as_str).map(str::to_string),
            }),
            _ => bail!("sheet {n}: a column is a name or {{name, type}}"),
        })
        .collect::<Result<Vec<_>>>()?;
    let rows = sheet
        .get("rows")
        .and_then(Value::as_array)
        .with_context(|| format!("sheet {n} needs `rows`: a list of rows"))?
        .iter()
        .enumerate()
        .map(|(r, row)| match row {
            Value::Array(cells) => Ok(cells.clone()),
            Value::Object(o) => keyed_row(o, &columns, n, r + 1),
            _ => bail!("sheet {n} row {}: a row is a list of cells", r + 1),
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(SheetInput {
        name: sheet
            .get("name")
            .and_then(Value::as_str)
            .map(str::to_string),
        columns,
        rows,
    })
}

fn keyed_row(
    row: &Map<String, Value>,
    columns: &[ColumnInput],
    sheet: usize,
    at: usize,
) -> Result<Vec<Value>> {
    let same = |a: &str, b: &str| a.trim().eq_ignore_ascii_case(b.trim());
    if let Some(unknown) = row
        .keys()
        .find(|k| !columns.iter().any(|c| same(&c.name, k)))
    {
        bail!("sheet {sheet} row {at} has `{unknown}`, which is not one of the columns");
    }
    Ok(columns
        .iter()
        .map(|c| {
            row.iter()
                .find(|(k, _)| same(k, &c.name))
                .map_or(Value::Null, |(_, v)| v.clone())
        })
        .collect())
}

/// Gives every column the type its header and cells plainly mean, and rewrites cells the file
/// would otherwise get wrong. Returns one sentence per kind of change.
pub fn sheet(input: &mut SheetInput) -> Vec<String> {
    let mut said = Vec::new();
    let width = input.columns.len();
    // Uneven rows are refused by the writer, which names them; nothing to guess here.
    if input.rows.iter().any(|r| r.len() != width) {
        return said;
    }
    for i in 0..width {
        let name = input.columns[i].name.clone();
        let cells: Vec<Value> = input
            .rows
            .iter()
            .map(|r| r[i].clone())
            .filter(|v| !blank_or_formula(v))
            .collect();
        match input.columns[i].ty.as_deref() {
            Some(ty) => {
                if let Some(known) = type_name(ty, &name) {
                    input.columns[i].ty = Some(known);
                }
            }
            None => {
                if let Some(ty) = infer(&name, &cells) {
                    if ty != "text" && cells.iter().any(Value::is_string) {
                        said.push(format!("Column \"{name}\" is typed {ty}, not words."));
                    }
                    input.columns[i].ty = Some(ty);
                }
            }
        }
        match input.columns[i].ty.clone().as_deref() {
            Some("pct") if percent_points(input, i) => said.push(format!(
                "Column \"{name}\" was given in percent points, so 40 is written as 40%."
            )),
            Some("date") if iso_dates(input, i) => {
                said.push(format!("Dates in \"{name}\" are written year-month-day."));
            }
            _ => {}
        }
    }
    said
}

fn blank_or_formula(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::String(s) => s.trim().is_empty() || s.trim_start().starts_with('='),
        _ => false,
    }
}

/// The type a column's `type` word means, when it is not one HQ already reads.
fn type_name(given: &str, header: &str) -> Option<String> {
    let t = given.trim().to_ascii_lowercase();
    let known = match t.as_str() {
        "string" | "str" | "words" => "text",
        "number" | "float" | "decimal" | "numeric" => "num",
        "integer" | "count" => "int",
        "boolean" => "bool",
        "percent" | "percentage" | "%" => "pct",
        "datetime" => "date",
        "ush" | "ushs" | "shs" => "ugx",
        "currency" | "money" | "amount" => {
            return Some(header_code(header).unwrap_or("num".into()));
        }
        _ => return None,
    };
    Some(known.to_string())
}

fn words_of(header: &str) -> impl Iterator<Item = String> + '_ {
    header
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_ascii_lowercase)
}

fn header_code(header: &str) -> Option<String> {
    words_of(header).find(|w| CODES.contains(&w.as_str()))
}

/// Digits that are a label: a phone number with its leading zero or `+`, a very long number.
fn is_label_digits(s: &str) -> bool {
    let t = s.trim();
    let digits = t.chars().filter(char::is_ascii_digit).count();
    let plain = t.chars().all(|c| c.is_ascii_digit() || " +-".contains(c));
    digits > 0
        && plain
        && (t.starts_with('+') || (t.len() > 1 && t.starts_with('0')) || digits > 15)
}

fn infer(header: &str, cells: &[Value]) -> Option<String> {
    if cells.is_empty() {
        return None;
    }
    let code = header_code(header);
    let labels = code.is_none()
        && words_of(header).any(|w| LABEL_WORDS.contains(&w.as_str()))
        && !words_of(header).any(|w| FIGURE_WORDS.contains(&w.as_str()));
    if cells.iter().all(Value::is_number) {
        // Left as the writer's own default (`num`) unless the header names the money.
        return code;
    }
    let mut texts = Vec::new();
    for cell in cells {
        match cell {
            Value::String(s) => texts.push(s.trim().to_string()),
            Value::Number(n) => texts.push(n.to_string()),
            _ => return None,
        }
    }
    if labels || texts.iter().any(|t| is_label_digits(t)) {
        return Some("text".into());
    }
    if texts
        .iter()
        .all(|t| t.ends_with('%') && typed_number(t, &ColType::Pct).is_some())
    {
        return Some("pct".into());
    }
    if texts
        .iter()
        .all(|t| iso_date(t).is_some() || loose_date(t).is_some())
    {
        return Some("date".into());
    }
    let money = ColType::Money("ugx".into());
    if !texts.iter().all(|t| typed_number(t, &money).is_some()) {
        return None;
    }
    // A code written in the cells wins over none in the header. Two different ones are left alone.
    let mut marks: Vec<String> = texts
        .iter()
        .flat_map(|t| words_of(t))
        .map(|w| {
            if w == "ush" || w == "ushs" {
                "ugx".into()
            } else {
                w
            }
        })
        .filter(|w| CODES.contains(&w.as_str()))
        .collect();
    marks.sort();
    marks.dedup();
    if marks.len() > 1 {
        return None;
    }
    if let Some(code) = marks.pop().or(code) {
        return Some(code);
    }
    if texts.iter().any(|t| t.contains(',')) {
        return Some("num".into());
    }
    let years = texts
        .iter()
        .all(|t| t.parse::<u32>().is_ok_and(|n| (1900..=2100).contains(&n)));
    if years {
        return None;
    }
    Some(if texts.iter().all(|t| t.parse::<i64>().is_ok()) {
        "int".into()
    } else {
        "num".into()
    })
}

/// A column of percentages given as 40, 60, 100 would read 4000%. When any plain number is above 1
/// and none is a fraction below 1, they are points.
fn percent_points(input: &mut SheetInput, column: usize) -> bool {
    let plain = |v: &Value| match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) if !s.contains('%') => s.trim().parse::<f64>().ok(),
        _ => None,
    };
    let values: Vec<f64> = input
        .rows
        .iter()
        .filter_map(|r| plain(&r[column]))
        .collect();
    let points =
        values.iter().any(|v| v.abs() > 1.0) && values.iter().all(|v| *v == 0.0 || v.abs() >= 1.0);
    if !points {
        return false;
    }
    for row in &mut input.rows {
        if let Some(v) = plain(&row[column]) {
            row[column] = Value::String(format!("{v}%"));
        }
    }
    true
}

fn iso_date(t: &str) -> Option<(u32, u32, u32)> {
    let mut p = t.split('-');
    let (y, m, d) = (p.next()?, p.next()?, p.next()?);
    (p.next().is_none() && y.len() == 4)
        .then(|| Some((y.parse().ok()?, m.parse().ok()?, d.parse().ok()?)))?
}

/// The parts of a date written another way.
enum Loose {
    /// `5 Jan 2027`, `January 5, 2027`: nothing to guess.
    Named(u32, u32, u32),
    /// `23/12/2026`: which of the first two is the day is for the column to say.
    Slashed(u32, u32, u32),
}

fn month_of(word: &str) -> Option<u32> {
    const MONTHS: [&str; 12] = [
        "january",
        "february",
        "march",
        "april",
        "may",
        "june",
        "july",
        "august",
        "september",
        "october",
        "november",
        "december",
    ];
    let w = word.to_ascii_lowercase();
    (w.len() >= 3)
        .then(|| {
            MONTHS
                .iter()
                .position(|m| m.starts_with(&w) || w == "sept" && *m == "september")
        })?
        .map(|i| i as u32 + 1)
}

fn loose_date(t: &str) -> Option<Loose> {
    let number = |s: &str| s.parse::<u32>().ok();
    let parts: Vec<&str> = t.split(['/', '.']).collect();
    if parts.len() == 3 && parts[2].len() == 4 {
        let (a, b, y) = (number(parts[0])?, number(parts[1])?, number(parts[2])?);
        let fits = (1..=31).contains(&a) && (1..=31).contains(&b) && (a <= 12 || b <= 12);
        return fits.then_some(Loose::Slashed(a, b, y));
    }
    let words: Vec<&str> = t.split([' ', ',', '-']).filter(|w| !w.is_empty()).collect();
    let [first, second, year] = words[..] else {
        return None;
    };
    let y = number(year).filter(|_| year.len() == 4)?;
    let day = |s: &str| {
        number(s.trim_end_matches(|c: char| c.is_ascii_alphabetic()))
            .filter(|d| (1..=31).contains(d))
    };
    match (month_of(first), month_of(second)) {
        (None, Some(m)) => Some(Loose::Named(y, m, day(first)?)),
        (Some(m), None) => Some(Loose::Named(y, m, day(second)?)),
        _ => None,
    }
}

/// Rewrites the dates of a column as year-month-day where the column itself says how to read them.
fn iso_dates(input: &mut SheetInput, column: usize) -> bool {
    let texts = |v: &Value| v.as_str().map(|s| s.trim().to_string());
    let slashed: Vec<(u32, u32)> = input
        .rows
        .iter()
        .filter_map(|r| texts(&r[column]))
        .filter_map(|t| match loose_date(&t) {
            Some(Loose::Slashed(a, b, _)) => Some((a, b)),
            _ => None,
        })
        .collect();
    let day_first = match (
        slashed.iter().any(|(a, _)| *a > 12),
        slashed.iter().any(|(_, b)| *b > 12),
    ) {
        (true, false) => Some(true),
        (false, true) => Some(false),
        _ => None,
    };
    let mut changed = false;
    for row in &mut input.rows {
        let Some(t) = texts(&row[column]) else {
            continue;
        };
        let ymd = match loose_date(&t) {
            Some(Loose::Named(y, m, d)) => Some((y, m, d)),
            Some(Loose::Slashed(a, b, y)) => {
                day_first.map(|df| if df { (y, b, a) } else { (y, a, b) })
            }
            None => None,
        };
        if let Some((y, m, d)) = ymd {
            row[column] = Value::String(format!("{y:04}-{m:02}-{d:02}"));
            changed = true;
        }
    }
    changed
}

/// Puts right the Markdown of a document or deck. Returns the text and what was changed.
pub fn markdown(kind: Kind, title: &str, content: &str) -> (String, Vec<String>) {
    let mut said = Vec::new();
    let mut text = content.replace("\r\n", "\n").trim().to_string();

    // Newlines written as the two characters `\n`, the whole text on one line.
    if !text.contains('\n') && ["\\n\\n", "\\n#", "\\n- "].iter().any(|m| text.contains(m)) {
        text = text.replace("\\n", "\n").trim().to_string();
        said.push("Line breaks written as \\n were turned into real ones.".into());
    }
    if let Some(inner) = unfenced(&text) {
        text = inner;
        said.push("The code fence around the whole content was taken off.".into());
    }
    if let Some(rest) = without_frontmatter(&text) {
        text = rest;
        said.push("The frontmatter in the content was dropped: HQ writes its own.".into());
    }
    if kind == Kind::Slides && !has_cards(&text) {
        if let Some(with_cards) = cards_from_headings(title, &text) {
            text = with_cards;
            said.push("Each slide now starts with a `## ` heading.".into());
        } else if let Some(with_cards) = cards_from_rules(&text) {
            text = with_cards;
            said.push("The parts between `---` lines became slides.".into());
        }
    }
    (text, said)
}

fn unfenced(text: &str) -> Option<String> {
    let (first, rest) = text.split_once('\n')?;
    let lang = first.strip_prefix("```")?.trim();
    if !(lang.eq_ignore_ascii_case("markdown") || lang.eq_ignore_ascii_case("md")) {
        return None;
    }
    let inner = rest.strip_suffix("```")?;
    Some(inner.trim().to_string())
}

fn without_frontmatter(text: &str) -> Option<String> {
    let rest = text.strip_prefix("---\n")?;
    let (front, body) = rest.split_once("\n---")?;
    let keys = front.lines().all(|l| {
        l.starts_with([' ', '-'])
            || l.split_once(':').is_some_and(|(k, _)| {
                !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            })
    });
    keys.then(|| body.trim_start_matches('-').trim().to_string())
}

/// The lines of `text` with whether each sits inside a code fence.
fn lines_with_fence(text: &str) -> impl Iterator<Item = (&str, bool)> {
    let mut inside = false;
    text.lines().map(move |line| {
        let t = line.trim_start();
        if t.starts_with("```") || t.starts_with("~~~") {
            inside = !inside;
            return (line, true);
        }
        (line, inside)
    })
}

fn has_cards(text: &str) -> bool {
    lines_with_fence(text).any(|(l, fenced)| !fenced && l.starts_with("## "))
}

/// Slides headed `#` or `###` instead of `##`. A first `#` that is the deck's own title stays.
fn cards_from_headings(title: &str, text: &str) -> Option<String> {
    let level = |l: &str| ["# ", "### "].iter().find(|p| l.starts_with(**p)).copied();
    let is_title = |l: &str| {
        l.strip_prefix("# ")
            .is_some_and(|t| t.trim().eq_ignore_ascii_case(title.trim()))
    };
    let heads: Vec<&str> = lines_with_fence(text)
        .filter(|(l, fenced)| !fenced && level(l).is_some() && !is_title(l))
        .map(|(l, _)| l)
        .collect();
    let mark = level(heads.first()?)?;
    let out: Vec<String> = lines_with_fence(text)
        .map(|(l, fenced)| match l.strip_prefix(mark) {
            Some(rest) if !fenced && !is_title(l) => format!("## {rest}"),
            _ => l.to_string(),
        })
        .collect();
    Some(out.join("\n"))
}

/// Slides separated by `---` with no headings at all: the first line of each part is its headline.
fn cards_from_rules(text: &str) -> Option<String> {
    let mut parts: Vec<Vec<&str>> = vec![Vec::new()];
    for (line, fenced) in lines_with_fence(text) {
        if !fenced && line.trim() == "---" {
            parts.push(Vec::new());
        } else if let Some(part) = parts.last_mut() {
            part.push(line);
        }
    }
    if parts.len() < 2 {
        return None;
    }
    let mut out = Vec::new();
    for part in parts {
        let mut lines = part.into_iter().skip_while(|l| l.trim().is_empty());
        let Some(first) = lines.next() else { continue };
        let head = first.trim().trim_matches(['*', '_']);
        // A list, table or fence has no headline to take.
        if head.is_empty() || first.trim_start().starts_with(['-', '|', '`', '<', '1']) {
            return None;
        }
        let head = match head.split_once(':') {
            Some((label, rest))
                if label.to_ascii_lowercase().starts_with("slide") && !rest.trim().is_empty() =>
            {
                rest.trim()
            }
            _ => head,
        };
        out.push(format!("## {}", head.trim_matches(['*', '_'])));
        out.extend(lines.map(str::to_string));
        out.push(String::new());
    }
    (!out.is_empty()).then(|| out.join("\n").trim_end().to_string())
}

#[cfg(test)]
#[path = "tidy_tests.rs"]
mod tests;
