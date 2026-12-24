//! `canvas`: draw, edit and export. A drawing is read and laid out before anything is written, so
//! markup with a mistake changes nothing.

use std::path::Path;

use anyhow::{Context, Result, bail};
use hq_canvas::{Edit, Format, Layout, RenderOptions};
use hq_tool_api::office::SharedSeam;
use serde_json::{Value, json};

use crate::note::{self, DESIGN_DIR, VaultPictures};
use crate::{look, text};

/// Most findings listed in one answer.
pub(crate) const MAX_FINDINGS: usize = 40;
/// Most files one export makes: a reply shows no more.
const MAX_EXPORTS: usize = 10;

pub(crate) fn run(vault: &Path, seam: Option<&SharedSeam>, args: &Value) -> Result<Value> {
    match text(args, "action")? {
        "help" => Ok(help()),
        "draw" => draw(vault, seam, args),
        "edit" => edit(vault, seam, args),
        "export" => export(vault, args),
        other => bail!("there is no action `{other}`; use help, draw, edit or export"),
    }
}

fn help() -> Value {
    let icons: Vec<&str> = hq_canvas::icon_names().collect();
    json!({ "reference": hq_canvas::REFERENCE, "icons": icons.join(" ") })
}

fn lay(vault: &Path, markup: &str) -> Result<Layout> {
    let canvas = hq_canvas::parse(markup)?;
    Ok(hq_canvas::layout(&canvas, &VaultPictures(vault))?)
}

/// What a write answers with: the boards and what is wrong on them.
fn report(rel: &str, laid: &Layout) -> Value {
    let boards: Vec<Value> = laid
        .boards
        .iter()
        .map(|b| {
            json!({ "id": b.id, "name": b.name, "size": format!("{}x{}", b.w.round(), b.h.round()) })
        })
        .collect();
    let mut out = json!({ "path": rel, "boards": boards, "findings": look::findings(laid) });
    out["next"] = json!(if laid.findings.is_empty() {
        "Look at it with canvas_look before you say it is ready."
    } else {
        "Fix the findings with action edit, then look with canvas_look."
    });
    out
}

/// Runs `write` under the note's lock when there is a seam.
fn locked(
    seam: Option<&SharedSeam>,
    rel: &str,
    args: &Value,
    write: &mut dyn FnMut() -> Result<()>,
) -> Result<()> {
    match seam {
        Some(seam) => seam.write(rel, args, write),
        None => write(),
    }
}

fn save(vault: &Path, rel: &str, content: &str) -> Result<()> {
    let full = vault.join(rel);
    let dir = full.parent().context("a note sits in a folder")?;
    std::fs::create_dir_all(dir)?;
    let name = full
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("canvas");
    let tmp = dir.join(format!(".{name}.tmp"));
    std::fs::write(&tmp, content)?;
    std::fs::rename(&tmp, &full).with_context(|| format!("could not save {rel}"))?;
    Ok(())
}

fn told(rel: &str) {
    let revision = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos().to_string())
        .unwrap_or_default();
    hq_tool_api::office::notify_note_changed(rel, &revision);
}

fn draw(vault: &Path, seam: Option<&SharedSeam>, args: &Value) -> Result<Value> {
    let markup = hq_canvas::normalize(text(args, "markup")?)?;
    let laid = lay(vault, &markup)?;
    let title = args
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string);
    let named = args
        .get("path")
        .and_then(Value::as_str)
        .filter(|p| !p.trim().is_empty());
    let (rel, title) = match named {
        Some(path) => {
            let rel = note::note_path(vault, path)?;
            let title = title.unwrap_or_else(|| {
                Path::new(&rel)
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default()
            });
            (rel, title)
        }
        None => {
            let title = title
                .or_else(|| {
                    let canvas = hq_canvas::parse(&markup).ok()?;
                    canvas.first_name().map(str::to_string)
                })
                .context("give a `title` or a `path` for the new canvas")?;
            let stem = hq_tool_api::files::clean_stem(&title);
            let dir = vault.join(DESIGN_DIR);
            let free = hq_tool_api::files::unique_path(&dir, &stem, "md");
            let name = free.file_name().context("a note has a name")?;
            let rel = format!("{DESIGN_DIR}/{}", name.to_string_lossy());
            (note::note_path(vault, &rel)?, title)
        }
    };

    if vault.join(&rel).exists() {
        locked(seam, &rel, args, &mut || {
            let before = std::fs::read_to_string(vault.join(&rel))?;
            save(vault, &rel, &note::with_markup(&before, &markup))
        })?;
    } else {
        save(vault, &rel, &note::new_note(&title, &markup))?;
        if let Some(seam) = seam {
            seam.created(&rel, args);
        }
    }
    told(&rel);
    Ok(report(&rel, &laid))
}

fn change(value: &Value) -> Result<Edit> {
    let id = text(value, "id")?.to_string();
    let markup = || text(value, "markup").map(str::to_string);
    Ok(match text(value, "op")? {
        "replace" => Edit::Replace {
            id,
            markup: markup()?,
        },
        "remove" => Edit::Remove { id },
        "append" => Edit::Append {
            id,
            markup: markup()?,
        },
        "before" => Edit::Before {
            id,
            markup: markup()?,
        },
        "after" => Edit::After {
            id,
            markup: markup()?,
        },
        "set" => {
            let attrs = value
                .get("attrs")
                .and_then(Value::as_object)
                .context("set needs `attrs`, an object of attribute values")?;
            let attrs = attrs
                .iter()
                .map(|(k, v)| {
                    let v = match v {
                        Value::Null => None,
                        Value::String(s) => Some(s.clone()),
                        other => Some(other.to_string()),
                    };
                    (k.clone(), v)
                })
                .collect();
            Edit::Set { id, attrs }
        }
        "text" => Edit::Text {
            id,
            text: value
                .get("text")
                .and_then(Value::as_str)
                .context("text needs `text`")?
                .to_string(),
        },
        other => bail!(
            "there is no op `{other}`; use replace, remove, append, before, after, set or text"
        ),
    })
}

fn edit(vault: &Path, seam: Option<&SharedSeam>, args: &Value) -> Result<Value> {
    let rel = note::note_path(vault, text(args, "path")?)?;
    let changes = args
        .get("changes")
        .and_then(Value::as_array)
        .filter(|c| !c.is_empty())
        .context("`changes` is required: a list of {op, id, …}")?
        .iter()
        .map(change)
        .collect::<Result<Vec<_>>>()?;
    let mut laid = None;
    locked(seam, &rel, args, &mut || {
        let before = std::fs::read_to_string(vault.join(&rel))
            .with_context(|| format!("note not found in the vault: {rel}"))?;
        let markup = hq_canvas::apply(note::markup(&before, &rel)?, &changes)?;
        laid = Some(lay(vault, &markup)?);
        save(vault, &rel, &note::with_markup(&before, &markup))
    })?;
    told(&rel);
    Ok(report(&rel, &laid.context("the edit produced no result")?))
}

/// The boards an export asks for: `None` is the whole canvas in one picture.
fn chosen<'a>(laid: &'a Layout, asked: Option<&str>) -> Result<Vec<Option<&'a hq_canvas::Board>>> {
    Ok(match asked.map(str::trim) {
        Some("sheet") => vec![None],
        None | Some("" | "all") => laid.boards.iter().map(Some).collect(),
        Some(one) => vec![Some(look::board(laid, one)?)],
    })
}

fn export(vault: &Path, args: &Value) -> Result<Value> {
    let rel = note::note_path(vault, text(args, "path")?)?;
    let note_text = std::fs::read_to_string(vault.join(&rel))
        .with_context(|| format!("note not found in the vault: {rel}"))?;
    let format = match args.get("format").and_then(Value::as_str) {
        None => Format::Png,
        Some(name) => Format::from_name(name)
            .with_context(|| format!("`{name}` is not a format; use png, jpg or svg"))?,
    };
    let scale = args
        .get("scale")
        .and_then(Value::as_f64)
        .map(|s| s.clamp(0.1, 8.0) as f32);
    let laid = lay(vault, note::markup(&note_text, &rel)?)?;
    let mut boards = chosen(&laid, args.get("board").and_then(Value::as_str))?;
    let left = boards.len().saturating_sub(MAX_EXPORTS);
    boards.truncate(MAX_EXPORTS);

    let stem = Path::new(&rel)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("canvas");
    let month = hq_tool_api::files::exports_month_dir();
    std::fs::create_dir_all(vault.join(&month))?;
    let several = boards.len() > 1;
    let mut files = Vec::new();
    let mut smaller = false;
    for board in boards {
        let opts = RenderOptions {
            format,
            scale,
            max_side: None,
        };
        let picture = hq_canvas::render(&laid, board.map(|b| b.id.as_str()), &opts)?;
        smaller |= scale.is_some_and(|s| picture.scale < s);
        let name = match board {
            Some(b) if several => format!("{stem} {}", b.name),
            _ => stem.to_string(),
        };
        let path = hq_tool_api::files::unique_path(
            &vault.join(&month),
            &hq_tool_api::files::clean_stem(&name),
            format.extension(),
        );
        std::fs::write(&path, &picture.bytes)?;
        let file = path.file_name().context("an export has a name")?;
        let out = format!("{}/{}", month.to_string_lossy(), file.to_string_lossy());
        let mut entry = hq_tool_api::files::file_entry(vault, &out);
        entry["note"] = json!(rel);
        entry["pixels"] = json!(format!("{}x{}", picture.width, picture.height));
        files.push(entry);
    }
    let mut out = json!({ "files": files });
    if left > 0 {
        out["not_exported"] = json!(format!("{left} more boards: ask for each by name"));
    }
    if smaller {
        out["note"] = json!("Drawn at a smaller scale than asked: the picture would be too large.");
    }
    let found = look::findings(&laid);
    if !found.is_empty() {
        out["findings"] = json!(found);
    }
    Ok(out)
}
