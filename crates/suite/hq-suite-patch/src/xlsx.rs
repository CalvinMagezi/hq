//! Changing a few cells of a workbook someone else made, without rewriting it. Only the parts a
//! change has to touch are written again; every other part of the file (styles, dropdowns,
//! conditional colours, charts, pictures, macros) is copied byte for byte.
//!
//! A change that could damage the file or hide itself is refused rather than guessed at: a cell
//! inside an array formula, the anchor of a formula other cells copy, a cell covered by a merge,
//! or a table's column name.

use roxmltree::Node;

use crate::PatchError::{self, Refused, Unreadable};
use crate::opc::{
    Zip, all, escape, named, need, open, open_and_insert, parse, prefix_of, read_part, resolve,
    rewrite,
};
use crate::recalc;

/// Most cells one call changes.
pub const MAX_CHANGES: usize = 500;
/// Longest text a cell holds in Excel.
const MAX_CELL_CHARS: usize = 32_767;
const LAST_ROW: u32 = 1_048_576;
const LAST_COL: u32 = 16_384;

/// What a cell is to hold.
#[derive(Debug, Clone, PartialEq)]
pub enum NewValue {
    Number(f64),
    Text(String),
    Bool(bool),
    /// Without the leading `=`.
    Formula(String),
    /// Empty, with its formatting kept.
    Clear,
}

/// One cell to change, such as sheet `Actions`, cell `B7`.
#[derive(Debug, Clone, PartialEq)]
pub struct CellChange {
    pub sheet: String,
    pub cell: String,
    pub value: NewValue,
}

/// The changed workbook, and anything the person should know about it.
#[derive(Debug)]
pub struct Patched {
    pub bytes: Vec<u8>,
    pub notes: Vec<String>,
    /// Formula cells that read a change and whose new result HQ could not vouch for, so none is
    /// saved: the program that opens the file works them out.
    pub unsaved: Vec<String>,
}

/// Zero-based (column, row) of `B7`; `$` marks are accepted.
pub fn parse_cell(cell: &str) -> Option<(u32, u32)> {
    let c: String = cell.trim().chars().filter(|c| *c != '$').collect();
    let split = c.find(|ch: char| !ch.is_ascii_alphabetic())?;
    let (letters, digits) = c.split_at(split);
    if letters.is_empty() || letters.len() > 3 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let col = letters.bytes().fold(0u32, |n, b| {
        n * 26 + u32::from(b.to_ascii_uppercase() - b'A' + 1)
    });
    let row: u32 = digits.parse().ok()?;
    (col <= LAST_COL && (1..=LAST_ROW).contains(&row)).then(|| (col - 1, row - 1))
}

pub(crate) fn cell_name(col: u32, row: u32) -> String {
    let mut n = col + 1;
    let mut letters = Vec::new();
    while n > 0 {
        letters.push(b'A' + ((n - 1) % 26) as u8);
        n = (n - 1) / 26;
    }
    letters.reverse();
    format!("{}{}", String::from_utf8_lossy(&letters), row + 1)
}

/// Whether the range `A1:C3` (or a single cell) covers the cell.
fn covers(range: &str, col: u32, row: u32) -> bool {
    let (a, b) = range.split_once(':').unwrap_or((range, range));
    match (parse_cell(a), parse_cell(b)) {
        (Some((c0, r0)), Some((c1, r1))) => (c0..=c1).contains(&col) && (r0..=r1).contains(&row),
        _ => false,
    }
}

/// The `<c>` element for `value`; `p` is the part's element prefix (`""` or `x:`).
fn cell_xml(p: &str, at: &str, style: Option<&str>, value: &NewValue) -> String {
    let s = style.map_or(String::new(), |s| format!(r#" s="{}""#, escape(s)));
    match value {
        NewValue::Number(n) => format!(r#"<{p}c r="{at}"{s}><{p}v>{n}</{p}v></{p}c>"#),
        NewValue::Bool(b) => format!(
            r#"<{p}c r="{at}"{s} t="b"><{p}v>{}</{p}v></{p}c>"#,
            u8::from(*b)
        ),
        NewValue::Text(t) => format!(
            r#"<{p}c r="{at}"{s} t="inlineStr"><{p}is><{p}t xml:space="preserve">{}</{p}t></{p}is></{p}c>"#,
            escape(t)
        ),
        NewValue::Formula(f) => {
            format!(r#"<{p}c r="{at}"{s}><{p}f>{}</{p}f></{p}c>"#, escape(f))
        }
        NewValue::Clear => format!(r#"<{p}c r="{at}"{s}/>"#),
    }
}

/// What one change did to a sheet part.
struct Done {
    xml: String,
    formula_changed: bool,
}

fn change_cell(xml: &str, col: u32, row: u32, value: &NewValue) -> Result<Done, PatchError> {
    let at = cell_name(col, row);
    let doc = parse(xml)?;
    let root = doc.root_element();
    let data =
        named(root, "sheetData").ok_or_else(|| Unreadable("a tab has no cells part".into()))?;

    if let Some(m) = all(&doc, "mergeCell").find_map(|m| {
        let range = m.attribute("ref")?;
        let top_left = range.split(':').next()?;
        (covers(range, col, row) && parse_cell(top_left) != Some((col, row)))
            .then(|| (range.to_string(), top_left.to_string()))
    }) {
        return Err(Refused(format!(
            "{at} is hidden inside the merged cells {}: change {} instead",
            m.0, m.1
        )));
    }
    for f in all(&doc, "f") {
        let (Some(kind), Some(range)) = (f.attribute("t"), f.attribute("ref")) else {
            continue;
        };
        if !covers(range, col, row) {
            continue;
        }
        if kind == "array" || kind == "dataTable" {
            return Err(Refused(format!(
                "{at} is part of one formula that fills {range}: change it in Excel"
            )));
        }
        let anchor = f
            .parent()
            .and_then(|c| c.attribute("r"))
            .and_then(parse_cell);
        if kind == "shared" && anchor == Some((col, row)) && range.contains(':') {
            return Err(Refused(format!(
                "{at} holds the formula that {range} copies: changing it would break the others, so change it in Excel"
            )));
        }
    }

    // Rows and cells may leave out `r`, meaning "the one after the last".
    let mut next_row = 0u32;
    let mut found_row = None;
    let mut row_after = None;
    for r in data
        .children()
        .filter(|n| n.is_element() && n.tag_name().name() == "row")
    {
        let index = r
            .attribute("r")
            .and_then(|v| v.parse::<u32>().ok())
            .map_or(next_row, |v| v.saturating_sub(1));
        next_row = index + 1;
        if index == row {
            found_row = Some(r);
            break;
        }
        if index > row {
            row_after = Some(r);
            break;
        }
    }

    let mut had_formula = false;
    let (range, replacement) = match found_row {
        Some(r) => {
            let mut next_col = 0u32;
            let mut found = None;
            let mut after = None;
            for c in r
                .children()
                .filter(|n| n.is_element() && n.tag_name().name() == "c")
            {
                let index = c
                    .attribute("r")
                    .and_then(parse_cell)
                    .map_or(next_col, |(c, _)| c);
                next_col = index + 1;
                if index == col {
                    found = Some(c);
                    break;
                }
                if index > col {
                    after = Some(c);
                    break;
                }
            }
            match found {
                Some(c) => {
                    had_formula = named(c, "f").is_some();
                    // A cell with no `r` that follows would move if this one vanished, so an
                    // emptied cell stays as an element.
                    let p = prefix_of(xml, c);
                    (c.range(), cell_xml(p, &at, c.attribute("s"), value))
                }
                None => {
                    let p = prefix_of(xml, r);
                    let cell = cell_xml(
                        p,
                        &at,
                        r.attribute("s")
                            .filter(|_| r.attribute("customFormat") == Some("1")),
                        value,
                    );
                    let within = after.map(|c| c.range().start - r.range().start);
                    (r.range(), open_and_insert(&xml[r.range()], &cell, within))
                }
            }
        }
        None => {
            let p = prefix_of(xml, data);
            let new_row = format!(
                r#"<{p}row r="{}">{}</{p}row>"#,
                row + 1,
                cell_xml(p, &at, None, value)
            );
            match row_after {
                Some(r) => (r.range().start..r.range().start, new_row),
                None => (
                    data.range(),
                    open_and_insert(&xml[data.range()], &new_row, None),
                ),
            }
        }
    };

    let mut out = String::with_capacity(xml.len() + replacement.len());
    out.push_str(&xml[..range.start]);
    out.push_str(&replacement);
    out.push_str(&xml[range.end..]);
    Ok(Done {
        formula_changed: had_formula || matches!(value, NewValue::Formula(_)),
        xml: widen_dimension(out, col, row)?,
    })
}

/// `<dimension ref>` says which cells the tab uses; a cell outside it widens it.
fn widen_dimension(xml: String, col: u32, row: u32) -> Result<String, PatchError> {
    let found = {
        let doc = parse(&xml)?;
        named(doc.root_element(), "dimension").and_then(|d| {
            let a = d.attributes().find(|a| a.name() == "ref")?;
            Some((a.range_value(), a.value().to_string()))
        })
    };
    let Some((range, value)) = found else {
        return Ok(xml);
    };
    if covers(&value, col, row) {
        return Ok(xml);
    }
    let (a, b) = value.split_once(':').unwrap_or((&value, &value));
    let (Some((c0, r0)), Some((c1, r1))) = (parse_cell(a), parse_cell(b)) else {
        return Ok(xml);
    };
    let wider = format!(
        "{}:{}",
        cell_name(c0.min(col), r0.min(row)),
        cell_name(c1.max(col), r1.max(row))
    );
    Ok(format!(
        "{}{wider}{}",
        &xml[..range.start],
        &xml[range.end..]
    ))
}

/// A note when the new value is not one of the choices of the cell's dropdown.
fn dropdown_note(xml: &str, col: u32, row: u32, value: &NewValue) -> Option<String> {
    let text = match value {
        NewValue::Text(t) => t.clone(),
        NewValue::Number(n) => n.to_string(),
        _ => return None,
    };
    let doc = parse(xml).ok()?;
    let choices = all(&doc, "dataValidation").find_map(|v| {
        if v.attribute("type") != Some("list") {
            return None;
        }
        let here = v
            .attribute("sqref")?
            .split_whitespace()
            .any(|r| covers(r, col, row));
        let list = named(v, "formula1")?.text()?.trim();
        // Only a list written in the rule itself; one read from cells is left to Excel.
        let list = list.strip_prefix('"')?.strip_suffix('"')?;
        here.then(|| list.split(',').map(str::to_string).collect::<Vec<_>>())
    })?;
    (!choices
        .iter()
        .any(|c| c.trim().eq_ignore_ascii_case(text.trim())))
    .then(|| {
        format!(
            "{}: \"{text}\" is not one of that cell's choices ({}).",
            cell_name(col, row),
            choices.join(", ")
        )
    })
}

/// The header rows of the tables on a tab, as ranges.
fn table_headers(zip: &mut Zip<'_>, sheet_part: &str) -> Result<Vec<String>, PatchError> {
    let (dir, file) = sheet_part.rsplit_once('/').unwrap_or(("", sheet_part));
    let Some(rels) = read_part(zip, &format!("{dir}/_rels/{file}.rels"))? else {
        return Ok(Vec::new());
    };
    let targets: Vec<String> = all(&parse(&rels)?, "Relationship")
        .filter(|r| r.attribute("Type").is_some_and(|t| t.ends_with("/table")))
        .filter_map(|r| r.attribute("Target").map(|t| resolve(dir, t)))
        .collect();
    let mut out = Vec::new();
    for target in targets {
        let Some(xml) = read_part(zip, &target)? else {
            continue;
        };
        let doc = parse(&xml)?;
        let table = doc.root_element();
        if table.attribute("headerRowCount") == Some("0") {
            continue;
        }
        if let Some((a, b)) = table.attribute("ref").and_then(|r| r.split_once(':'))
            && let (Some((c0, r0)), Some((c1, _))) = (parse_cell(a), parse_cell(b))
        {
            out.push(format!("{}:{}", cell_name(c0, r0), cell_name(c1, r0)));
        }
    }
    Ok(out)
}

/// The workbook part with "work everything out when opened" set.
fn recalculate_on_open(xml: &str) -> Result<String, PatchError> {
    let doc = parse(xml)?;
    let root = doc.root_element();
    let p = prefix_of(xml, root);
    if let Some(calc) = named(root, "calcPr") {
        let element = &xml[calc.range()];
        let new = match calc.attributes().find(|a| a.name() == "fullCalcOnLoad") {
            Some(a) => {
                let r = a.range_value();
                format!(
                    "{}1{}",
                    &xml[calc.range().start..r.start],
                    &xml[r.end..calc.range().end]
                )
            }
            None => {
                let name_end = element
                    .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
                    .unwrap_or(element.len());
                format!(
                    r#"{} fullCalcOnLoad="1"{}"#,
                    &element[..name_end],
                    &element[name_end..]
                )
            }
        };
        return Ok(format!(
            "{}{new}{}",
            &xml[..calc.range().start],
            &xml[calc.range().end..]
        ));
    }
    // The schema's order: sheets, function groups, external references, defined names, calcPr.
    let after = [
        "definedNames",
        "externalReferences",
        "functionGroups",
        "sheets",
    ]
    .into_iter()
    .find_map(|n| named(root, n))
    .ok_or_else(|| Unreadable("the workbook lists no tabs".into()))?;
    let end = after.range().end;
    Ok(format!(
        r#"{}<{p}calcPr fullCalcOnLoad="1"/>{}"#,
        &xml[..end],
        &xml[end..]
    ))
}

/// `xml` without the elements `drop` picks.
fn without(
    xml: &str,
    name: &'static str,
    drop: impl Fn(Node<'_, '_>) -> bool,
) -> Result<String, PatchError> {
    let doc = parse(xml)?;
    let mut ranges: Vec<_> = all(&doc, name)
        .filter(|n| drop(*n))
        .map(|n| n.range())
        .collect();
    ranges.reverse();
    let mut out = xml.to_string();
    for r in ranges {
        out.replace_range(r, "");
    }
    Ok(out)
}

/// Makes the changes, in order.
pub fn patch_workbook(bytes: &[u8], changes: &[CellChange]) -> Result<Patched, PatchError> {
    if changes.is_empty() {
        return Err(Refused("there is nothing to change".into()));
    }
    if changes.len() > MAX_CHANGES {
        return Err(Refused(format!(
            "at most {MAX_CHANGES} cells can be changed at a time"
        )));
    }
    let mut zip = open(bytes)?;
    let workbook = need(&mut zip, "xl/workbook.xml")?;
    let rels = need(&mut zip, "xl/_rels/workbook.xml.rels")?;
    let sheets: Vec<(String, String)> = {
        let book = parse(&workbook)?;
        let rels = parse(&rels)?;
        all(&book, "sheet")
            .filter_map(|s| {
                let name = s.attribute("name")?.to_string();
                let id = s.attributes().find(|a| a.name() == "id")?.value();
                let target = all(&rels, "Relationship")
                    .find(|r| r.attribute("Id") == Some(id))?
                    .attribute("Target")?;
                Some((name, resolve("xl", target)))
            })
            .collect()
    };

    // The parts written again, by name.
    let mut written: Vec<(String, Option<String>)> = Vec::new();
    let mut notes = Vec::new();
    let mut formulas_changed = false;
    let mut changed = Vec::new();
    for change in changes {
        let (tab, (_, part)) = sheets
            .iter()
            .enumerate()
            .find(|(_, (n, _))| n.eq_ignore_ascii_case(change.sheet.trim()))
            .ok_or_else(|| PatchError::NoSheet(change.sheet.clone()))?;
        let (col, row) =
            parse_cell(&change.cell).ok_or_else(|| PatchError::BadCell(change.cell.clone()))?;
        if let NewValue::Text(t) | NewValue::Formula(t) = &change.value
            && t.chars().count() > MAX_CELL_CHARS
        {
            return Err(Refused("that is more than a cell can hold".into()));
        }
        if let NewValue::Number(n) = change.value
            && !n.is_finite()
        {
            return Err(Refused("that is not a number a cell can hold".into()));
        }
        if table_headers(&mut zip, part)?
            .iter()
            .any(|r| covers(r, col, row))
        {
            return Err(Refused(format!(
                "{} names a column of a table: rename it in Excel so the table's formulas follow",
                cell_name(col, row)
            )));
        }
        let at = match written.iter().position(|(n, _)| n == part) {
            Some(i) => i,
            None => {
                let xml = need(&mut zip, part)?;
                written.push((part.clone(), Some(xml)));
                written.len() - 1
            }
        };
        let xml = written[at].1.take().unwrap_or_default();
        notes.extend(dropdown_note(&xml, col, row, &change.value));
        let done = change_cell(&xml, col, row, &change.value)?;
        formulas_changed |= done.formula_changed;
        written[at].1 = Some(done.xml);
        changed.push((tab, col, row));
    }

    let strings = match read_part(&mut zip, "xl/sharedStrings.xml")? {
        Some(xml) => recalc::shared_strings(&xml)?,
        None => Vec::new(),
    };
    let mut tabs = Vec::new();
    for (name, part) in &sheets {
        // A chart tab has no cells part; its place is kept so tab numbers stay true.
        let before = read_part(&mut zip, part)?.filter(|x| x.contains("sheetData"));
        let before = before.unwrap_or_else(|| "<worksheet/>".into());
        let after = written
            .iter()
            .find(|(n, _)| n == part)
            .and_then(|(_, x)| x.clone())
            .unwrap_or_else(|| before.clone());
        tabs.push(recalc::Tab {
            part: part.clone(),
            name: name.clone(),
            before,
            after,
        });
    }
    let unsaved = recalc::refresh(&mut tabs, &strings, &changed)?;
    for tab in tabs.into_iter().filter(|t| t.before != t.after) {
        match written.iter_mut().find(|(n, _)| *n == tab.part) {
            Some((_, xml)) => *xml = Some(tab.after),
            None => written.push((tab.part, Some(tab.after))),
        }
    }

    let mut workbook = recalculate_on_open(&workbook)?;
    // The chain lists which cells hold formulas. One that no longer matches makes Excel offer to
    // repair the file, and a missing one is simply built again.
    if formulas_changed && zip.index_for_name("xl/calcChain.xml").is_some() {
        written.push(("xl/calcChain.xml".into(), None));
        let rels = without(&rels, "Relationship", |r| {
            r.attribute("Target")
                .is_some_and(|t| t.ends_with("calcChain.xml"))
        })?;
        written.push(("xl/_rels/workbook.xml.rels".into(), Some(rels)));
        let types = need(&mut zip, "[Content_Types].xml")?;
        let types = without(&types, "Override", |o| {
            o.attribute("PartName") == Some("/xl/calcChain.xml")
        })?;
        written.push(("[Content_Types].xml".into(), Some(types)));
    }
    written.push((
        "xl/workbook.xml".into(),
        Some(std::mem::take(&mut workbook)),
    ));

    let bytes = rewrite(&mut zip, &written)?;
    Ok(Patched {
        bytes,
        notes,
        unsaved,
    })
}
