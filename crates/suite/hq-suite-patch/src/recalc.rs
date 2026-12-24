//! The saved results of a changed workbook's formulas. A viewer that does not work formulas out
//! (a phone preview, LibreOffice as it comes) shows the saved result, so after a change the old
//! one must not stay. Only formulas that read a changed cell, directly or through others, are
//! touched. Each gets HQ's own result where the engine agreed with the file before the change,
//! and no saved result otherwise, so the program that opens the file works it out.

use std::collections::{HashMap, HashSet};

use hq_suite_calc::{Expr, RefContext, Value, Workbook, parse_formula_in};
use roxmltree::Node;

use crate::PatchError;
use crate::opc::{escape, named, parse, prefix_of};
use crate::xlsx::{cell_name, parse_cell};

/// Above this many formulas every one is taken to read a changed cell.
const MAX_TRACED: usize = 20_000;
/// Columns are offset by this much per tab when a formula's references are read.
const TAB_SPAN: u32 = 1 << 15;

type At = (usize, u32, u32);

#[derive(Debug, Default, Clone)]
struct Cell {
    formula: Option<Formula>,
    /// The `t` attribute and the text of `<v>`.
    saved: Option<(String, String)>,
    literal: Option<Value>,
}

#[derive(Debug, Clone)]
enum Formula {
    Text(String),
    /// An array or data-table formula, or one whose text cannot be rebuilt.
    Unknown,
    /// A cell filled by the array formula at this place.
    Filled(u32, u32),
}

/// One tab as it was and as it is now.
pub(crate) struct Tab {
    pub part: String,
    pub name: String,
    pub before: String,
    pub after: String,
}

pub(crate) fn shared_strings(xml: &str) -> Result<Vec<String>, PatchError> {
    let doc = parse(xml)?;
    Ok(doc
        .root_element()
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == "si")
        .map(|si| text_runs(si))
        .collect())
}

/// The words of a string item, without the reading marks some languages add.
fn text_runs(node: Node<'_, '_>) -> String {
    node.descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "t")
        .filter(|n| n.parent().is_none_or(|p| p.tag_name().name() != "rPh"))
        .filter_map(|n| n.text())
        .collect()
}

/// The `<c>` elements of a tab with their place; rows and cells may leave `r` out.
fn elements<'a, 'i>(root: Node<'a, 'i>) -> Vec<((u32, u32), Node<'a, 'i>)> {
    let mut out = Vec::new();
    let Some(data) = named(root, "sheetData") else {
        return out;
    };
    let mut next_row = 0u32;
    for row in data.children().filter(|n| n.is_element()) {
        let index = row
            .attribute("r")
            .and_then(|v| v.parse::<u32>().ok())
            .map_or(next_row, |v| v.saturating_sub(1));
        next_row = index.saturating_add(1);
        let mut next_col = 0u32;
        for c in row.children().filter(|n| n.is_element()) {
            let col = c
                .attribute("r")
                .and_then(parse_cell)
                .map_or(next_col, |(col, _)| col);
            next_col = col.saturating_add(1);
            out.push(((col, index), c));
        }
    }
    out
}

fn read(xml: &str, strings: &[String]) -> Result<HashMap<(u32, u32), Cell>, PatchError> {
    let doc = parse(xml)?;
    let cells = elements(doc.root_element());
    let mut anchors: HashMap<&str, ((u32, u32), &str)> = HashMap::new();
    let mut filled = Vec::new();
    for (at, c) in &cells {
        let Some(f) = named(*c, "f") else { continue };
        match f.attribute("t") {
            Some("shared") => {
                if let (Some(si), Some(text)) = (f.attribute("si"), f.text()) {
                    anchors.insert(si, (*at, text));
                }
            }
            Some("array" | "dataTable") => {
                if let Some((a, b)) = f.attribute("ref").and_then(|r| r.split_once(':'))
                    && let (Some(a), Some(b)) = (parse_cell(a), parse_cell(b))
                {
                    filled.push((*at, a, b));
                }
            }
            _ => {}
        }
    }
    let mut out = HashMap::new();
    for (at, c) in &cells {
        let kind = c.attribute("t").unwrap_or("n");
        let v = named(*c, "v").and_then(|v| v.text());
        let formula = named(*c, "f").map(|f| match f.attribute("t") {
            Some("array" | "dataTable") => Formula::Unknown,
            Some("shared") => f
                .attribute("si")
                .and_then(|si| anchors.get(si))
                .and_then(|&(from, text)| shifted(text, from, *at))
                .map_or(Formula::Unknown, Formula::Text),
            _ => f
                .text()
                .map_or(Formula::Unknown, |t| Formula::Text(t.to_string())),
        });
        let literal = match kind {
            "s" => v
                .and_then(|v| v.trim().parse::<usize>().ok())
                .and_then(|i| strings.get(i))
                .map(|s| Value::Text(s.clone())),
            "inlineStr" => named(*c, "is").map(|is| Value::Text(text_runs(is))),
            "str" | "d" => v.map(|v| Value::Text(v.to_string())),
            "b" => v.map(|v| Value::Bool(v.trim() == "1")),
            "e" => None,
            _ => v.and_then(|v| v.trim().parse().ok()).map(Value::Num),
        };
        out.insert(
            *at,
            Cell {
                saved: v.map(|v| (kind.to_string(), v.to_string())),
                formula,
                literal,
            },
        );
    }
    for (anchor, (c0, r0), (c1, r1)) in filled {
        for (&(col, row), cell) in &mut out {
            if (col, row) != anchor && (c0..=c1).contains(&col) && (r0..=r1).contains(&row) {
                cell.formula = Some(Formula::Filled(anchor.0, anchor.1));
            }
        }
    }
    Ok(out)
}

/// A shared formula's text as it reads in the cell at `to`: references without `$` move with it.
/// `None` when the text holds something this cannot move safely (whole columns or rows).
fn shifted(text: &str, from: (u32, u32), to: (u32, u32)) -> Option<String> {
    let (dc, dr) = (
        i64::from(to.0) - i64::from(from.0),
        i64::from(to.1) - i64::from(from.1),
    );
    let chars: Vec<char> = text.chars().collect();
    let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '.' | '$');
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '"' || c == '\'' {
            let end = (i + 1..chars.len())
                .find(|&j| chars[j] == c)
                .unwrap_or(chars.len() - 1);
            out.extend(&chars[i..=end]);
            i = end + 1;
            continue;
        }
        if !word(c) {
            out.push(c);
            i += 1;
            continue;
        }
        let end = (i..chars.len())
            .find(|&j| !word(chars[j]))
            .unwrap_or(chars.len());
        let token: String = chars[i..end].iter().collect();
        let next = chars.get(end).copied();
        let range_side = next == Some(':') || (i > 0 && chars[i - 1] == ':');
        i = end;
        // A function or a tab name is not a reference.
        if matches!(next, Some('(' | '!')) {
            out.push_str(&token);
            continue;
        }
        let (col_fixed, rest) = match token.strip_prefix('$') {
            Some(rest) => (true, rest),
            None => (false, token.as_str()),
        };
        let letters: String = rest.chars().take_while(char::is_ascii_alphabetic).collect();
        let rest = &rest[letters.len()..];
        let (row_fixed, digits) = match rest.strip_prefix('$') {
            Some(digits) => (true, digits),
            None => (false, rest),
        };
        let reference = (1..=3).contains(&letters.len())
            && !digits.is_empty()
            && digits.bytes().all(|b| b.is_ascii_digit());
        if !reference {
            if range_side {
                return None;
            }
            out.push_str(&token);
            continue;
        }
        let (col, row) = parse_cell(&format!("{letters}{digits}"))?;
        let col = u32::try_from(i64::from(col) + if col_fixed { 0 } else { dc }).ok()?;
        let row = u32::try_from(i64::from(row) + if row_fixed { 0 } else { dr }).ok()?;
        let name = cell_name(col, row);
        let split = name.find(|c: char| c.is_ascii_digit())?;
        if col_fixed {
            out.push('$');
        }
        out.push_str(&name[..split]);
        if row_fixed {
            out.push('$');
        }
        out.push_str(&name[split..]);
    }
    Some(out)
}

/// The blocks of cells a formula reads, as (tab, first column, first row, last column, last row).
/// `false` when it may read more than it names.
fn reads(e: &Expr, out: &mut Vec<(usize, u32, u32, u32, u32)>) -> bool {
    match e {
        Expr::Ref(r) => {
            let (tab, col) = ((r.col / TAB_SPAN) as usize, r.col % TAB_SPAN);
            out.push((tab, col, r.row, col, r.row));
            true
        }
        Expr::Range(a, b) => {
            let tab = (a.col / TAB_SPAN) as usize;
            let (c0, c1) = (a.col % TAB_SPAN, b.col % TAB_SPAN);
            out.push((
                tab,
                c0.min(c1),
                a.row.min(b.row),
                c0.max(c1),
                a.row.max(b.row),
            ));
            true
        }
        Expr::Neg(x) | Expr::Percent(x) => reads(x, out),
        Expr::Binary(_, x, y) | Expr::Compare(_, x, y) => reads(x, out) & reads(y, out),
        Expr::Call(_, args) => args.iter().fold(true, |all, a| reads(a, out) & all),
        Expr::Num(_) | Expr::Text(_) | Expr::Bool(_) => true,
        // A name defined in the workbook may point anywhere.
        Expr::Var(_) => false,
    }
}

/// The formula cells that read one of `changed`, directly or through other formulas.
fn affected(books: &[HashMap<(u32, u32), Cell>], names: &[String], changed: &[At]) -> HashSet<At> {
    let context = |tab: usize| RefContext {
        base: tab as u32 * TAB_SPAN,
        sheets: names
            .iter()
            .enumerate()
            .map(|(i, n)| (n.to_lowercase(), i as u32 * TAB_SPAN))
            .collect(),
    };
    let formulas: usize = books
        .iter()
        .map(|b| b.values().filter(|c| c.formula.is_some()).count())
        .sum();
    let mut found = HashSet::new();
    let mut readers = Vec::new();
    for (tab, book) in books.iter().enumerate() {
        let context = context(tab);
        for (&(col, row), cell) in book {
            let at = (tab, col, row);
            let mut blocks = Vec::new();
            let known = match &cell.formula {
                None => continue,
                Some(Formula::Unknown) => false,
                Some(Formula::Filled(c, r)) => {
                    blocks.push((tab, *c, *r, *c, *r));
                    true
                }
                Some(Formula::Text(text)) => {
                    let upper = text.to_ascii_uppercase();
                    formulas <= MAX_TRACED
                        && !upper.contains("INDIRECT(")
                        && !upper.contains("OFFSET(")
                        && parse_formula_in(text, &context).is_ok_and(|e| reads(&e, &mut blocks))
                }
            };
            if known {
                readers.push((at, blocks));
            } else {
                found.insert(at);
            }
        }
    }
    let mut queue: Vec<At> = changed
        .iter()
        .copied()
        .chain(found.iter().copied())
        .collect();
    while let Some((tab, col, row)) = queue.pop() {
        readers.retain(|(at, blocks)| {
            let hit = blocks.iter().any(|&(t, c0, r0, c1, r1)| {
                t == tab && (c0..=c1).contains(&col) && (r0..=r1).contains(&row)
            });
            if hit {
                found.insert(*at);
                queue.push(*at);
            }
            !hit
        });
    }
    // A changed cell that now holds a formula has no saved result yet.
    for &(tab, col, row) in changed {
        if books[tab]
            .get(&(col, row))
            .is_some_and(|c| c.formula.is_some())
        {
            found.insert((tab, col, row));
        }
    }
    found
}

fn work_out(books: &[HashMap<(u32, u32), Cell>], names: &[String]) -> HashMap<At, Value> {
    let mut engine = Workbook::new();
    let tabs: Vec<Option<usize>> = names.iter().map(|n| engine.add_sheet(n)).collect();
    for (book, &tab) in books.iter().zip(&tabs) {
        let Some(tab) = tab else { continue };
        for (&(col, row), cell) in book {
            match &cell.formula {
                Some(Formula::Text(text)) => {
                    engine.set(tab, col, row, &format!("={text}"));
                }
                // Text the engine cannot read, so what reads this cell is not vouched for.
                Some(_) => {
                    engine.set(tab, col, row, "=#");
                }
                None => {
                    if let Some(v) = &cell.literal {
                        engine.set_value(tab, col, row, v.clone());
                    }
                }
            }
        }
    }
    engine.calculate()
}

fn agrees(value: &Value, saved: &(String, String)) -> bool {
    let (kind, text) = saved;
    match value {
        Value::Num(n) => {
            kind == "n"
                && text
                    .trim()
                    .parse::<f64>()
                    .is_ok_and(|s| (s - n).abs() <= 1e-9 * s.abs().max(1.0))
        }
        Value::Bool(b) => kind == "b" && (text.trim() == "1") == *b,
        Value::Text(t) => matches!(kind.as_str(), "str" | "s") && t == text,
        Value::Empty | Value::Err(_) => false,
    }
}

/// The `<c>` element with `value` as its saved result, or with none.
fn with_result(xml: &str, c: Node<'_, '_>, value: Option<&Value>) -> String {
    let p = prefix_of(xml, c);
    let mut attributes = String::new();
    for a in c.attributes().filter(|a| a.name() != "t") {
        attributes.push(' ');
        attributes.push_str(&xml[a.range()]);
    }
    let (kind, saved) = match value {
        Some(Value::Num(n)) if n.is_finite() => ("", Some(n.to_string())),
        Some(Value::Bool(b)) => (r#" t="b""#, Some(u8::from(*b).to_string())),
        Some(Value::Text(t)) => (r#" t="str""#, Some(escape(t))),
        _ => ("", None),
    };
    let mut inner = String::new();
    for child in c.children().filter(|n| n.is_element()) {
        match child.tag_name().name() {
            "f" => {
                inner.push_str(&xml[child.range()]);
                if let Some(v) = &saved {
                    inner.push_str(&format!("<{p}v>{v}</{p}v>"));
                }
            }
            "v" | "is" => {}
            _ => inner.push_str(&xml[child.range()]),
        }
    }
    // A cell an array formula fills has a result and no formula of its own.
    if named(c, "f").is_none()
        && let Some(v) = &saved
    {
        inner.insert_str(0, &format!("<{p}v>{v}</{p}v>"));
    }
    format!("<{p}c{attributes}{kind}>{inner}</{p}c>")
}

/// Puts the saved results of every formula that reads a `changed` cell right, in the `after` of
/// each tab. Returns the cells left with no saved result, such as `Orders!E3`.
pub(crate) fn refresh(
    tabs: &mut [Tab],
    strings: &[String],
    changed: &[At],
) -> Result<Vec<String>, PatchError> {
    let names: Vec<String> = tabs.iter().map(|t| t.name.clone()).collect();
    let before: Vec<_> = tabs
        .iter()
        .map(|t| read(&t.before, strings))
        .collect::<Result<_, _>>()?;
    let after: Vec<_> = tabs
        .iter()
        .map(|t| read(&t.after, strings))
        .collect::<Result<_, _>>()?;
    let touched = affected(&after, &names, changed);
    if touched.is_empty() {
        return Ok(Vec::new());
    }
    let old = work_out(&before, &names);
    let new = work_out(&after, &names);
    let mut unsaved = Vec::new();
    for (i, tab) in tabs.iter_mut().enumerate() {
        let doc = parse(&tab.after)?;
        let mut edits = Vec::new();
        for ((col, row), c) in elements(doc.root_element()) {
            let at = (i, col, row);
            if !touched.contains(&at) {
                continue;
            }
            // Trusted only where the engine and the file agreed before anything changed.
            let trusted = match before[i].get(&(col, row)) {
                Some(Cell {
                    formula: Some(_),
                    saved: Some(saved),
                    ..
                }) => old.get(&at).is_some_and(|v| agrees(v, saved)),
                _ => true,
            };
            let value = new.get(&at).filter(|v| {
                trusted && matches!(v, Value::Num(_) | Value::Text(_) | Value::Bool(_))
            });
            if value.is_none() {
                unsaved.push((i, row, col));
            }
            edits.push((c.range(), with_result(&tab.after, c, value)));
        }
        let mut out = tab.after.clone();
        for (range, element) in edits.into_iter().rev() {
            out.replace_range(range, &element);
        }
        tab.after = out;
    }
    unsaved.sort_unstable();
    Ok(unsaved
        .into_iter()
        .map(|(i, row, col)| format!("{}!{}", names[i], cell_name(col, row)))
        .collect())
}

#[cfg(test)]
#[path = "recalc_tests.rs"]
mod tests;
