//! Changing a workbook, document or deck from elsewhere and keeping the rest of the file as it
//! was (`office_open` with `look` and `set`): cells of a workbook, words of the other two. The
//! original is never written: the changed copy is returned.

use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use hq_convert::ingest::{FormulaCaps, FormulaSheet, Limits, read_formulas};
use hq_suite_patch::{CellChange, NewValue, TextFile, parse_cell, patch_workbook};
use serde_json::{Value, json};

use crate::in_place_text;

/// Most cells one look returns.
const MAX_LOOK: usize = 300;
/// Longest text of a cell shown.
const MAX_SHOWN: usize = 200;

fn read(bytes: &[u8]) -> Result<Vec<FormulaSheet>> {
    read_formulas(bytes, &Limits::default(), &FormulaCaps::default()).map_err(|e| anyhow!("{e}"))
}

/// What a file is changed as.
#[derive(Debug, Clone, Copy)]
enum Kind {
    Cells,
    Words(TextFile),
}

/// The file's bytes and how it is changed, by its extension.
fn load(file: &Path) -> Result<(Vec<u8>, Kind)> {
    let kind = match file
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("xlsx") => Kind::Cells,
        Some("docx") => Kind::Words(TextFile::Docx),
        Some("pptx") => Kind::Words(TextFile::Pptx),
        _ => bail!("only an .xlsx, .docx or .pptx file can be read or changed where it is"),
    };
    let size = std::fs::metadata(file)?.len();
    if size > Limits::default().max_input_bytes {
        bail!("that file is too large to change here");
    }
    let bytes =
        std::fs::read(file).with_context(|| format!("{} cannot be read", file.display()))?;
    Ok((bytes, kind))
}

pub(crate) fn short(text: &str) -> String {
    if text.chars().count() <= MAX_SHOWN {
        text.to_string()
    } else {
        format!("{}...", text.chars().take(MAX_SHOWN).collect::<String>())
    }
}

/// What a cell holds, as a person would type it: the formula with its `=`, else the value.
fn holds(sheet: &FormulaSheet, col: u32, row: u32) -> String {
    sheet
        .cells
        .iter()
        .find(|c| c.col == col && c.row == row)
        .map_or(String::new(), |c| match c.formula.as_deref() {
            Some(f) if !f.is_empty() => format!("={f}"),
            _ => c.value.clone(),
        })
}

/// What the file holds, from `from` (1-based): a workbook's tabs and the filled cells of `tab`
/// (the first visible one when empty) from that row, or the paragraphs from that number.
pub fn look(file: &Path, tab: &str, from: u32) -> Result<Value> {
    let (bytes, kind) = load(file)?;
    match kind {
        Kind::Cells => look_cells(&bytes, tab, from),
        Kind::Words(words) => in_place_text::look(&bytes, words, from),
    }
}

fn look_cells(bytes: &[u8], tab: &str, from: u32) -> Result<Value> {
    let sheets = read(bytes)?;
    let wanted = tab.trim();
    let sheet = if wanted.is_empty() {
        sheets.iter().find(|s| s.visible)
    } else {
        sheets.iter().find(|s| s.name.eq_ignore_ascii_case(wanted))
    }
    .with_context(|| format!("there is no tab called `{wanted}`"))?;
    let from = from.saturating_sub(1);
    let mut cells: Vec<_> = sheet.cells.iter().filter(|c| c.row >= from).collect();
    cells.sort_by_key(|c| (c.row, c.col));
    let more_from = cells.get(MAX_LOOK).map(|c| c.row + 1);
    let shown: Vec<Value> = cells
        .iter()
        .take(MAX_LOOK)
        .map(|c| {
            let at = format!("{}{}", hq_suite_calc::column_name(c.col), c.row + 1);
            match c.formula.as_deref() {
                // The cells that copy another's formula carry no text of their own.
                Some("") => json!([at, short(&c.value), "copied formula"]),
                Some(f) => json!([at, short(&c.value), short(&format!("={f}"))]),
                None => json!([at, short(&c.value)]),
            }
        })
        .collect();
    let mut out = json!({
        "tabs": sheets.iter().map(|s| json!({
            "name": s.name,
            "hidden": !s.visible,
            "rows": s.cells.iter().map(|c| c.row + 1).max().unwrap_or(0),
        })).collect::<Vec<_>>(),
        "tab": sheet.name,
        "cells": shown,
    });
    if let Some(row) = more_from {
        out["more_from"] = json!(row);
    }
    Ok(out)
}

/// A typed value: a number stays a number, text starting `=` is a formula, `null` empties.
fn new_value(v: &Value) -> Result<NewValue> {
    Ok(match v {
        Value::Null => NewValue::Clear,
        Value::Bool(b) => NewValue::Bool(*b),
        Value::Number(n) => NewValue::Number(n.as_f64().context("that number is too large")?),
        Value::String(s) if s.is_empty() => NewValue::Clear,
        Value::String(s) => match s.strip_prefix('=') {
            Some(f) => {
                if !hq_suite_xlsx::formula_is_safe(f) {
                    bail!("the formula `{s}` uses something HQ does not write into a file");
                }
                NewValue::Formula(f.to_string())
            }
            None => NewValue::Text(s.clone()),
        },
        _ => bail!("a cell takes a number, text, true or false, or null to empty it"),
    })
}

/// The changed copy, what each cell held and holds, and the notes to pass on.
#[derive(Debug)]
pub struct Edited {
    pub bytes: Vec<u8>,
    pub changed: Vec<String>,
    pub warnings: Vec<String>,
}

/// Applies `set`, all of it or nothing.
pub fn set(file: &Path, items: &[Value]) -> Result<Edited> {
    let (bytes, kind) = load(file)?;
    match kind {
        Kind::Cells => set_cells(&bytes, items),
        Kind::Words(words) => in_place_text::set(&bytes, words, items),
    }
}

/// A list of `{sheet?, cell, value, expected?}`. A cell that no longer holds `expected` stops
/// the whole change.
fn set_cells(bytes: &[u8], set: &[Value]) -> Result<Edited> {
    let sheets = read(bytes)?;
    let first = sheets
        .iter()
        .find(|s| s.visible)
        .context("that workbook has no visible tab")?;
    let mut changes = Vec::new();
    let mut changed = Vec::new();
    for item in set {
        let name = item
            .get("sheet")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let sheet = if name.is_empty() {
            first
        } else {
            sheets
                .iter()
                .find(|s| s.name.eq_ignore_ascii_case(name))
                .with_context(|| format!("there is no tab called `{name}`"))?
        };
        let cell = item
            .get("cell")
            .and_then(Value::as_str)
            .context("each change names a `cell`, such as B7")?;
        let (col, row) = parse_cell(cell).with_context(|| format!("`{cell}` is not a cell"))?;
        let value = item.get("value").context("each change gives a `value`")?;
        let now = holds(sheet, col, row);
        if let Some(expected) = item.get("expected").filter(|v| !v.is_null()) {
            let expected = expected
                .as_str()
                .map_or_else(|| expected.to_string(), str::to_string);
            if !same(&now, &expected) {
                bail!(
                    "{}!{cell} holds \"{}\", not \"{}\": look again, nothing was changed",
                    sheet.name,
                    short(&now),
                    short(&expected)
                );
            }
        }
        let new = new_value(value)?;
        let after = value
            .as_str()
            .map_or_else(|| value.to_string(), str::to_string);
        changed.push(format!(
            "{}!{}: \"{}\" -> \"{}\"",
            sheet.name,
            cell.to_ascii_uppercase(),
            short(&now),
            if value.is_null() {
                String::new()
            } else {
                short(&after)
            }
        ));
        changes.push(CellChange {
            sheet: sheet.name.clone(),
            cell: cell.to_string(),
            value: new,
        });
    }
    let done = patch_workbook(bytes, &changes).map_err(|e| anyhow!("{e}"))?;
    // The file that comes out must still read, or it is not handed over.
    read(&done.bytes).context("the changed workbook did not read back, so it was not saved")?;
    let mut warnings = done.notes;
    if !done.unsaved.is_empty() {
        let named = done.unsaved.iter().take(8).cloned().collect::<Vec<_>>();
        warnings.push(format!(
            "HQ could not work out {} formula cell{} ({}{}): Excel, Google Sheets or LibreOffice fill {} in when the file is opened, and a phone preview shows {} empty",
            done.unsaved.len(),
            if done.unsaved.len() == 1 { "" } else { "s" },
            named.join(", "),
            if done.unsaved.len() > named.len() { ", ..." } else { "" },
            if done.unsaved.len() == 1 { "it" } else { "them" },
            if done.unsaved.len() == 1 { "it" } else { "them" },
        ));
    }
    Ok(Edited {
        bytes: done.bytes,
        changed,
        warnings,
    })
}

/// Whether two ways of writing a cell mean the same: exact, or the same number.
fn same(a: &str, b: &str) -> bool {
    let number = |s: &str| s.trim().replace(',', "").parse::<f64>().ok();
    a.trim() == b.trim() || matches!((number(a), number(b)), (Some(x), Some(y)) if x == y)
}
