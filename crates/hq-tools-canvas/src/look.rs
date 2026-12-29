//! `canvas_look`, and the board pictures the apps show as a note's pages.
//!
//! The pictures a model looks at are saved under `Exports/Checks/<name>/`, overwritten by the
//! next look at the same note, so they never pile up.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use base64::Engine as _;
use hq_canvas::{Board, Layout, RenderOptions};
use serde_json::{Value, json};

use crate::note::{self, VaultPictures};
use crate::text;
use crate::write::MAX_FINDINGS;

/// Pictures handed to the model by one look (a request carries at most this many).
const SHOWN: usize = 4;
/// The longest side of a picture a model looks at.
pub(crate) const MODEL_SIDE: u32 = 1568;
/// The longest side of a picture a person keeps or zooms into: exports and the apps' pages.
pub(crate) const SHARP_SIDE: u32 = 3000;
/// Most lines of the element list.
const MAX_OUTLINE: usize = 300;
pub(crate) const CHECKS_DIR: &str = "Exports/Checks";

pub(crate) fn findings(laid: &Layout) -> Vec<String> {
    let mut out: Vec<String> = laid
        .findings
        .iter()
        .take(MAX_FINDINGS)
        .map(ToString::to_string)
        .collect();
    let more = laid.findings.len().saturating_sub(MAX_FINDINGS);
    if more > 0 {
        out.push(format!("and {more} more"));
    }
    out
}

/// The board `name` names, by id or by name.
pub(crate) fn board<'a>(laid: &'a Layout, name: &str) -> Result<&'a Board> {
    laid.boards
        .iter()
        .find(|b| b.id == name)
        .or_else(|| {
            laid.boards
                .iter()
                .find(|b| b.name.eq_ignore_ascii_case(name))
        })
        .with_context(|| {
            let names: Vec<&str> = laid.boards.iter().map(|b| b.name.as_str()).collect();
            format!("there is no board `{name}`; there is {}", names.join(", "))
        })
}

pub(crate) fn lay(vault: &Path, rel: &str) -> Result<Layout> {
    let note_text = std::fs::read_to_string(vault.join(rel))
        .with_context(|| format!("note not found in the vault: {rel}"))?;
    let canvas = hq_canvas::parse(note::markup(&note_text, rel)?)?;
    Ok(hq_canvas::layout(&canvas, &VaultPictures(vault))?)
}

pub(crate) fn png(laid: &Layout, board: Option<&str>, max_side: u32) -> Result<Vec<u8>> {
    let opts = RenderOptions {
        max_side: Some(max_side),
        ..Default::default()
    };
    draw(laid, board, &opts)
}

fn draw(laid: &Layout, board: Option<&str>, opts: &RenderOptions) -> Result<Vec<u8>> {
    Ok(hq_canvas::render(laid, board, opts)?.bytes)
}

/// A canvas note's boards as pictures.
pub struct Pages {
    pub images: Vec<Vec<u8>>,
    /// Boards in all.
    pub boards: usize,
    pub findings: Vec<String>,
}

/// The pages (counted from 1) of the canvas note `rel` that hold a 3D model.
pub fn model_pages(vault: &Path, rel: &str) -> Result<Vec<usize>> {
    let laid = lay(vault, rel)?;
    let boards = laid.boards.iter().enumerate();
    Ok(boards
        .filter(|(_, b)| b.has_model())
        .map(|(i, _)| i + 1)
        .collect())
}

/// The triangles of the model on page `n` (see `hq_canvas::Board::mesh`), if it holds one.
pub fn mesh(vault: &Path, rel: &str, n: usize) -> Result<Option<Vec<u8>>> {
    let laid = lay(vault, rel)?;
    let board = n.checked_sub(1).and_then(|i| laid.boards.get(i));
    Ok(board.and_then(Board::mesh))
}

/// Up to `max` boards of the canvas note `rel`, drawn for the apps to show. The caller has
/// already decided the path may be read.
pub fn pages(vault: &Path, rel: &str, max: usize) -> Result<Pages> {
    let laid = lay(vault, rel)?;
    let opts = RenderOptions {
        max_side: Some(SHARP_SIDE),
        min_side: Some(SHARP_SIDE),
        ..Default::default()
    };
    let images = laid
        .boards
        .iter()
        .take(max)
        .map(|b| draw(&laid, Some(&b.id), &opts))
        .collect::<Result<Vec<_>>>()?;
    Ok(Pages {
        images,
        boards: laid.boards.len(),
        findings: findings(&laid),
    })
}

/// One model for a view the person turns: its triangles for the page that draws them, a still
/// picture for the model and for a chat with no such page, and where it is kept.
fn turning(vault: &Path, rel: &str, laid: &Layout, asked: Option<&str>) -> Result<Value> {
    let shown = match asked {
        Some(name) => board(laid, name)?,
        None => laid
            .boards
            .iter()
            .find(|b| b.has_model())
            .context("there is no 3D <model> on that canvas to show")?,
    };
    let (Some((name, [w, h, d], units)), Some(mesh)) = (shown.model_about(), shown.view_mesh())
    else {
        bail!("the board `{}` holds no 3D <model>", shown.name);
    };
    let size = format!("{w:.1} wide, {h:.1} high, {d:.1} deep ({units})");
    let saved = save(
        vault,
        rel,
        &[(shown.id.clone(), png(laid, Some(&shown.id), MODEL_SIDE)?)],
    )?;
    let canonical: PathBuf = vault.canonicalize().unwrap_or_else(|_| vault.to_path_buf());
    let files: Vec<String> = saved
        .iter()
        .map(|p| canonical.join(p).to_string_lossy().into_owned())
        .collect();
    let mut out = json!({
        "name": name,
        "size": size,
        "path": rel,
        "findings": findings(laid),
        "next": "The person sees it turn if this chat shows HQ's view; if they do not, tell them \
                 to open the note at `path` in HQ.",
        "_hq_view": {
            "name": name,
            "size": size,
            "path": rel,
            "mesh": base64::engine::general_purpose::STANDARD.encode(mesh),
        },
    });
    out[hq_tool_api::pictures::KEY] = json!(files);
    Ok(out)
}

fn save(vault: &Path, rel: &str, pictures: &[(String, Vec<u8>)]) -> Result<Vec<String>> {
    let stem = Path::new(rel)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("canvas");
    let rel_dir = format!("{CHECKS_DIR}/{}", hq_tool_api::files::clean_stem(stem));
    let dir = vault.join(&rel_dir);
    if dir.is_dir() {
        for e in std::fs::read_dir(&dir)?.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with("board-") && name.ends_with(".png") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    std::fs::create_dir_all(&dir)?;
    let mut rels = Vec::new();
    for (name, bytes) in pictures {
        let rel = format!(
            "{rel_dir}/board-{}.png",
            hq_tool_api::files::clean_stem(name)
        );
        std::fs::write(vault.join(&rel), bytes)?;
        rels.push(rel);
    }
    Ok(rels)
}

pub(crate) fn run(vault: &Path, args: &Value) -> Result<Value> {
    let rel = note::note_path(vault, text(args, "path")?)?;
    let laid = lay(vault, &rel)?;
    if laid.boards.is_empty() {
        bail!("{rel} has nothing to show");
    }
    let asked = args
        .get("board")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|b| !b.is_empty());
    // Set by the MCP gateway for `hq_show`; a model cannot set an `_hq_` argument.
    if args.get("_hq_view").and_then(Value::as_bool) == Some(true) {
        return turning(vault, &rel, &laid, asked);
    }

    let mut pictures = Vec::new();
    let mut not_shown = 0;
    match asked {
        Some(name) => {
            let b = board(&laid, name)?;
            pictures.push((b.id.clone(), png(&laid, Some(&b.id), MODEL_SIDE)?));
        }
        None => {
            // Too many to show each: the whole canvas first, then the first boards closer.
            let close = if laid.boards.len() > SHOWN {
                pictures.push(("sheet".into(), png(&laid, None, MODEL_SIDE)?));
                SHOWN - 1
            } else {
                SHOWN
            };
            for b in laid.boards.iter().take(close) {
                pictures.push((b.id.clone(), png(&laid, Some(&b.id), MODEL_SIDE)?));
            }
            not_shown = laid.boards.len().saturating_sub(close);
        }
    }

    let saved = save(vault, &rel, &pictures)?;
    let canonical: PathBuf = vault.canonicalize().unwrap_or_else(|_| vault.to_path_buf());
    let files: Vec<String> = saved
        .iter()
        .map(|p| canonical.join(p).to_string_lossy().into_owned())
        .collect();

    let outline = hq_canvas::outline(&laid);
    let mut lines: Vec<&str> = outline.lines().collect();
    let cut = lines.len().saturating_sub(MAX_OUTLINE);
    lines.truncate(MAX_OUTLINE);
    let mut out = json!({
        "path": rel,
        "hash": crate::shared::note_hash(vault, &rel),
        "findings": findings(&laid),
        "elements": lines.join("\n"),
        "picture_files": saved,
        "next": "Look at the pictures. Fix what is wrong with canvas action edit, by id.",
    });
    if cut > 0 {
        out["elements_not_listed"] = json!(cut);
    }
    if not_shown > 0 {
        out["boards_not_shown_closely"] = json!(format!("{not_shown}: ask for each by name"));
    }
    out[hq_tool_api::pictures::KEY] = json!(files);
    Ok(out)
}
