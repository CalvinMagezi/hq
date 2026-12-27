//! One board at a time, for several writers on one canvas. `office_part` hands each helper a
//! board; this file reads it, writes it back under the note's lock and shows it.

use std::collections::HashSet;
use std::path::Path;

use anyhow::{Context, Result, bail};
use hq_canvas::Part;
use hq_tool_api::office::SharedSeam;
use hq_tool_api::office_qa::content_hash;
use serde_json::Value;

use crate::look::{self, CHECKS_DIR, MODEL_SIDE};
use crate::{note, write};

/// What `note` hashes to, the way `vault_read` reports it, or `none` when there is no such file.
pub(crate) fn note_hash(vault: &Path, rel: &str) -> String {
    std::fs::read_to_string(vault.join(rel)).map_or_else(
        |_| "none".to_string(),
        |raw| hq_db::search::content_hash(&raw),
    )
}

/// One board in a listing.
#[derive(Debug, Clone)]
pub struct PartRow {
    pub key: String,
    /// `empty` or `written`.
    pub state: String,
    pub hash: String,
}

/// One board as a writer sees it.
#[derive(Debug, Clone)]
pub struct PartView {
    pub row: PartRow,
    /// The board's element.
    pub markup: String,
    /// What is wrong on this board.
    pub findings: Vec<String>,
    /// The canvas's theme and accent, so a writer keeps to them.
    pub theme: Option<String>,
    pub accent: Option<String>,
    /// A picture of the board: an absolute path.
    pub picture: Option<String>,
    /// Ids renamed because another board already used them.
    pub renamed: Vec<(String, String)>,
    /// What was written that has no place on a canvas.
    pub left_out: Vec<String>,
}

fn row(part: &Part) -> PartRow {
    PartRow {
        key: part.key.clone(),
        state: if part.empty { "empty" } else { "written" }.to_string(),
        hash: content_hash(&part.markup),
    }
}

fn read_note(vault: &Path, raw: &str) -> Result<(String, String)> {
    let rel = note::note_path(vault, raw)?;
    let text = std::fs::read_to_string(vault.join(&rel))
        .with_context(|| format!("note not found in the vault: {rel}"))?;
    Ok((rel, text))
}

/// The boards of the canvas note, in order.
pub fn part_rows(vault: &Path, note: &str) -> Result<Vec<PartRow>> {
    let (rel, text) = read_note(vault, note)?;
    let parts = hq_canvas::parts(note::markup(&text, &rel)?)?;
    Ok(parts.iter().map(row).collect())
}

fn find(parts: Vec<Part>, key: &str) -> Result<Part> {
    let keys: Vec<String> = parts.iter().map(|p| p.key.clone()).collect();
    parts
        .into_iter()
        .find(|p| p.key == key)
        .with_context(|| format!("there is no board `{key}`; there is {}", keys.join(", ")))
}

fn view(vault: &Path, rel: &str, part: Part, renamed: Vec<(String, String)>) -> Result<PartView> {
    let laid = look::lay(vault, rel)?;
    let text = std::fs::read_to_string(vault.join(rel))?;
    let canvas = hq_canvas::parse(note::markup(&text, rel)?)?;
    let (theme, accent) = canvas.look();
    let board = laid.boards.iter().find(|b| b.id == part.id);
    let mine: HashSet<&str> = board
        .map(|b| b.elements().iter().map(|e| e.id.as_str()).collect())
        .unwrap_or_default();
    let findings = laid
        .findings
        .iter()
        .filter(|f| f.id == part.id || mine.contains(f.id.as_str()))
        .take(write::MAX_FINDINGS)
        .map(ToString::to_string)
        .collect();
    // An empty board has nothing to show.
    let picture = match board {
        Some(b) if !part.empty => {
            let stem = Path::new(rel)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("canvas");
            let dir = format!("{CHECKS_DIR}/{}", hq_tool_api::files::clean_stem(stem));
            std::fs::create_dir_all(vault.join(&dir))?;
            let file = format!("{dir}/part-{}.png", hq_tool_api::files::clean_stem(&b.id));
            std::fs::write(
                vault.join(&file),
                look::png(&laid, Some(&b.id), MODEL_SIDE)?,
            )?;
            let root = vault.canonicalize().unwrap_or_else(|_| vault.to_path_buf());
            Some(root.join(file).to_string_lossy().into_owned())
        }
        _ => None,
    };
    Ok(PartView {
        row: row(&part),
        markup: part.markup,
        findings,
        theme: theme.map(str::to_string),
        accent: accent.map(str::to_string),
        picture,
        renamed,
        left_out: Vec::new(),
    })
}

/// One board, with what is wrong on it and a picture of it.
pub fn read_part(vault: &Path, note: &str, key: &str) -> Result<PartView> {
    let (rel, text) = read_note(vault, note)?;
    let part = find(hq_canvas::parts(note::markup(&text, &rel)?)?, key)?;
    view(vault, &rel, part, Vec::new())
}

/// Writes the board `key`, refused when it is no longer what the writer read (`seen`).
pub fn write_part(
    vault: &Path,
    seam: Option<&SharedSeam>,
    note: &str,
    key: &str,
    markup: &str,
    seen: &str,
    args: &Value,
) -> Result<PartView> {
    let rel = note::note_path(vault, note)?;
    let mut done = None;
    let mut run = || {
        let text = std::fs::read_to_string(vault.join(&rel))
            .with_context(|| format!("note not found in the vault: {rel}"))?;
        let canvas = note::markup(&text, &rel)?;
        let part = find(hq_canvas::parts(canvas)?, key)?;
        // Ids are written on every element the first time, so compare what is written.
        if content_hash(&part.markup) != seen {
            bail!("`{key}` was changed since you read it: call office_part read and write again");
        }
        let replaced = hq_canvas::replace_part(canvas, key, markup)?;
        // Read and laid out before anything is saved.
        hq_canvas::layout(
            &hq_canvas::parse(&replaced.markup)?,
            &note::VaultPictures(vault),
        )?;
        write::save(vault, &rel, &note::with_markup(&text, &replaced.markup))?;
        done = Some((replaced.part, replaced.renamed, replaced.left_out));
        Ok(())
    };
    match seam {
        Some(seam) => seam.write(&rel, args, &mut run)?,
        None => run()?,
    }
    write::told(&rel);
    let (part, renamed, left_out) = done.context("the write produced no result")?;
    Ok(PartView {
        left_out,
        ..view(vault, &rel, part, renamed)?
    })
}
