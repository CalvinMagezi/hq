//! `canvas`: draw, edit and export. A drawing is read and laid out before anything is written, so
//! markup with a mistake changes nothing.

use std::path::Path;

use anyhow::{Context, Result, bail};
use hq_canvas::{Edit, Format, Layout, ModelFile, Place, RenderOptions};
use hq_tool_api::office::SharedSeam;
use serde_json::{Value, json};

use crate::note::{self, DESIGN_DIR, VaultPictures};
use crate::{look, shared, text};

/// Most findings listed in one answer.
pub(crate) const MAX_FINDINGS: usize = 40;
/// Most files one export makes: a reply shows no more.
const MAX_EXPORTS: usize = 10;
/// Most boards a write shows without being asked. Past this it is a design in progress, and the
/// owner sees it when it is exported.
const SHOWN_BOARDS: usize = 4;
/// The long side of a shown picture: it stays readable zoomed on a phone and is quick to draw.
const SHOWN_SIDE: u32 = 2000;

pub(crate) fn run(vault: &Path, seam: Option<&SharedSeam>, args: &Value) -> Result<Value> {
    match text(args, "action")? {
        "help" => Ok(help(vault)),
        "draw" => draw(vault, seam, args),
        "edit" => edit(vault, seam, args),
        "read" => read(vault, args),
        "export" => export(vault, args),
        other => bail!("there is no action `{other}`; use help, draw, read, edit or export"),
    }
}

fn help(vault: &Path) -> Value {
    let icons: Vec<&str> = hq_canvas::icon_names().collect();
    let mut out = json!({ "reference": hq_canvas::REFERENCE, "icons": icons.join(" ") });
    // Only the brands whose kit reads: the others would be refused.
    let brands: Vec<String> = hq_convert::brand::discover_brands(vault)
        .into_iter()
        .filter(|b| hq_convert::brand::load_brand_kit(vault, &b.slug).is_ok())
        .map(|b| b.slug)
        .collect();
    if !brands.is_empty() {
        out["brands"] = json!(brands.join(", "));
    }
    out
}

fn lay(vault: &Path, markup: &str) -> Result<Layout> {
    let canvas = hq_canvas::parse(markup)?;
    Ok(hq_canvas::layout(&canvas, &VaultPictures(vault))?)
}

/// What a write answers with: the boards, what is wrong on them, the note's new version and the
/// picture the reply shows.
fn report(
    vault: &Path,
    rel: &str,
    laid: &Layout,
    mut left_out: Vec<String>,
    args: &Value,
) -> Value {
    let boards: Vec<Value> = laid
        .boards
        .iter()
        .map(|b| {
            json!({ "id": b.id, "name": b.name, "size": format!("{}x{}", b.w.round(), b.h.round()) })
        })
        .collect();
    let mut out = json!({
        "path": rel,
        "hash": shared::note_hash(vault, rel),
        "boards": boards,
        "findings": look::findings(laid),
    });
    let clean = laid.findings.is_empty() && left_out.is_empty();
    if !left_out.is_empty() {
        left_out.truncate(MAX_FINDINGS);
        out["left_out"] = json!(left_out);
    }
    let wanted = args
        .get("show")
        .and_then(Value::as_bool)
        .unwrap_or(laid.boards.len() <= SHOWN_BOARDS);
    let shown = wanted && !laid.boards.is_empty() && {
        // The note is already saved, so a picture that cannot be made is only reported.
        match picture(vault, rel, laid) {
            Ok(entry) => {
                out["files"] = json!([entry]);
                true
            }
            Err(e) => {
                out["not_shown"] = json!(format!("{e:#}"));
                false
            }
        }
    };
    out["next"] = json!(match (clean, shown) {
        (true, true) =>
            "The picture is in your reply: no export needed. For a screen or a design, check it \
             with canvas_look.",
        (true, false) => "Look at it with canvas_look before you say it is ready.",
        (false, true) =>
            "Fix what is listed with action edit: the new picture replaces this one in your reply.",
        (false, false) => "Fix what is listed with action edit, then look with canvas_look.",
    });
    out
}

/// One PNG of the whole canvas under `Exports/`, described as a file the reply shows.
fn picture(vault: &Path, rel: &str, laid: &Layout) -> Result<Value> {
    let opts = RenderOptions {
        format: Format::Png,
        scale: None,
        max_side: Some(SHOWN_SIDE),
        min_side: Some(SHOWN_SIDE),
    };
    let only = match laid.boards.as_slice() {
        [board] => Some(board.id.as_str()),
        _ => None,
    };
    let drawn = hq_canvas::render(laid, only, &opts)?;
    let mut entry = keep(vault, rel, stem(rel), &drawn)?;
    // A later picture of the same note takes this one's place in the reply.
    entry["shows"] = json!(true);
    Ok(entry)
}

fn stem(rel: &str) -> &str {
    Path::new(rel)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("canvas")
}

/// Writes a picture of the note `rel` to this month's exports as `name`, never over another file.
pub(crate) fn keep(
    vault: &Path,
    rel: &str,
    name: &str,
    drawn: &hq_canvas::Picture,
) -> Result<Value> {
    let month = hq_tool_api::files::exports_month_dir();
    std::fs::create_dir_all(vault.join(&month))?;
    let path = hq_tool_api::files::unique_path(
        &vault.join(&month),
        &hq_tool_api::files::clean_stem(name),
        drawn.format.extension(),
    );
    std::fs::write(&path, &drawn.bytes)?;
    let file = path.file_name().context("an export has a name")?;
    let out = format!("{}/{}", month.to_string_lossy(), file.to_string_lossy());
    let mut entry = hq_tool_api::files::file_entry(vault, &out);
    entry["note"] = json!(rel);
    entry["pixels"] = json!(format!("{}x{}", drawn.width, drawn.height));
    Ok(entry)
}

/// Refuses a write when the note moved on since the caller read it. Drawing over a canvas
/// (`required`) must say which version it read, so a second writer cannot wipe the first one's
/// boards without seeing them.
fn unchanged(vault: &Path, rel: &str, args: &Value, required: bool) -> Result<()> {
    let now = shared::note_hash(vault, rel);
    match args.get("if_hash").and_then(Value::as_str) {
        Some(seen) if seen == now => Ok(()),
        Some(_) => bail!(
            "{rel} changed since you read it. Look at it again (canvas_look), then send its new \
             hash as if_hash."
        ),
        None if required => bail!(
            "{rel} already has a canvas. To change part of it use action edit (append to id \
             `canvas` adds a board). To draw over all of it, send if_hash {now}."
        ),
        None => Ok(()),
    }
}

/// Runs `write` under the note's lock when there is a seam.
pub(crate) fn locked(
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

pub(crate) fn save(vault: &Path, rel: &str, content: &str) -> Result<()> {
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

pub(crate) fn told(rel: &str) {
    let revision = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos().to_string())
        .unwrap_or_default();
    hq_tool_api::office::notify_note_changed(rel, &revision);
}

fn draw(vault: &Path, seam: Option<&SharedSeam>, args: &Value) -> Result<Value> {
    let tidied = hq_canvas::tidy(text(args, "markup")?)?;
    let markup = hq_canvas::pin(&tidied.markup)?;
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
            if note::find_block(&before).is_some() {
                unchanged(vault, &rel, args, true)?;
            }
            save(vault, &rel, &note::with_markup(&before, &markup))
        })?;
    } else {
        save(vault, &rel, &note::new_note(&title, &markup))?;
        if let Some(seam) = seam {
            seam.created(&rel, args);
        }
    }
    told(&rel);
    Ok(report(vault, &rel, &laid, tidied.left_out, args))
}

/// The most markup one `read` answers with.
const MAX_READ: usize = 24_000;

fn read(vault: &Path, args: &Value) -> Result<Value> {
    let rel = note::note_path(vault, text(args, "path")?)?;
    let note_text = std::fs::read_to_string(vault.join(&rel))
        .with_context(|| format!("note not found in the vault: {rel}"))?;
    let id = args
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|i| !i.is_empty());
    let markup = hq_canvas::markup_of(note::markup(&note_text, &rel)?, id)?;
    if markup.len() > MAX_READ {
        let boards: Vec<String> = hq_canvas::parts(&markup)?
            .into_iter()
            .map(|p| p.id)
            .collect();
        bail!(
            "that is {} KB of markup; read one element with `id` (at the top: {})",
            markup.len() / 1024,
            boards.join(", ")
        );
    }
    Ok(json!({ "path": rel, "hash": shared::note_hash(vault, &rel), "markup": markup }))
}

/// Where `into`, `before` or `after` sends a copy or a move.
fn place(value: &Value) -> Option<Place> {
    let id = |name: &str| value.get(name).and_then(Value::as_str).map(str::to_string);
    id("into")
        .map(Place::Into)
        .or_else(|| id("before").map(Place::Before))
        .or_else(|| id("after").map(Place::After))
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
        "copy" => Edit::Copy {
            id,
            place: place(value),
        },
        "move" => Edit::Move {
            id,
            place: place(value).context("move needs `into`, `before` or `after`: an id")?,
        },
        other => bail!(
            "there is no op `{other}`; use replace, remove, append, before, after, set, text, \
             copy or move"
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
    let mut left_out = Vec::new();
    let mut copied = Vec::new();
    locked(seam, &rel, args, &mut || {
        let before = std::fs::read_to_string(vault.join(&rel))
            .with_context(|| format!("note not found in the vault: {rel}"))?;
        unchanged(vault, &rel, args, false)?;
        let done = hq_canvas::apply_noted(note::markup(&before, &rel)?, &changes)?;
        left_out = done.left_out;
        copied = done.copied;
        let markup = hq_canvas::pin(&done.markup)?;
        laid = Some(lay(vault, &markup)?);
        save(vault, &rel, &note::with_markup(&before, &markup))
    })?;
    told(&rel);
    let laid = laid.context("the edit produced no result")?;
    let mut out = report(vault, &rel, &laid, left_out, args);
    if !copied.is_empty() {
        out["copied"] = copied
            .into_iter()
            .map(|(from, to)| (from, json!(to)))
            .collect::<serde_json::Map<_, _>>()
            .into();
    }
    Ok(out)
}

/// The 3D models of the boards asked for, each as a file another program opens.
fn export_models(
    vault: &Path,
    rel: &str,
    note_text: &str,
    kind: ModelFile,
    args: &Value,
) -> Result<Value> {
    let laid = lay(vault, note::markup(note_text, rel)?)?;
    let asked = args.get("board").and_then(Value::as_str);
    // A model file is one object, so the whole canvas means each of its models.
    let asked = asked.filter(|b| b.trim() != "sheet");
    let mut boards: Vec<&hq_canvas::Board> = chosen(&laid, asked)?
        .into_iter()
        .flatten()
        .filter(|b| b.has_model())
        .collect();
    if boards.is_empty() {
        bail!(
            "there is no 3D <model> there to write as .{}",
            kind.extension()
        );
    }
    let left = boards.len().saturating_sub(MAX_EXPORTS);
    boards.truncate(MAX_EXPORTS);

    let stem = stem(rel);
    let several = boards.len() > 1;
    let month = hq_tool_api::files::exports_month_dir();
    std::fs::create_dir_all(vault.join(&month))?;
    let mut files = Vec::new();
    for board in boards {
        let bytes = board
            .model_file(kind)
            .context("the board's model was not built")?;
        let name = if several {
            format!("{stem} {}", board.name)
        } else {
            stem.to_string()
        };
        let path = hq_tool_api::files::unique_path(
            &vault.join(&month),
            &hq_tool_api::files::clean_stem(&name),
            kind.extension(),
        );
        std::fs::write(&path, bytes)?;
        let file = path.file_name().context("an export has a name")?;
        let out = format!("{}/{}", month.to_string_lossy(), file.to_string_lossy());
        let mut entry = hq_tool_api::files::file_entry(vault, &out);
        entry["note"] = json!(rel);
        if let Some((_, [w, h, d], units)) = board.model_about() {
            entry["model_size"] = json!(format!("{w:.1} wide, {h:.1} high, {d:.1} deep ({units})"));
        }
        files.push(entry);
    }
    let mut out = json!({ "files": files });
    if left > 0 {
        out["not_exported"] = json!(format!("{left} more boards: ask for each by name"));
    }
    let found = look::findings(&laid);
    if !found.is_empty() {
        out["findings"] = json!(found);
    }
    Ok(out)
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
    let asked = args.get("format").and_then(Value::as_str);
    if let Some(kind) = asked.and_then(ModelFile::from_name) {
        return export_models(vault, &rel, &note_text, kind, args);
    }
    let format = match asked {
        None => Format::Png,
        Some(name) => Format::from_name(name)
            .with_context(|| format!("`{name}` is not a format; use png, jpg, svg, stl or glb"))?,
    };
    let scale = args
        .get("scale")
        .and_then(Value::as_f64)
        .map(|s| s.clamp(0.1, 8.0) as f32);
    let laid = lay(vault, note::markup(&note_text, &rel)?)?;
    let mut boards = chosen(&laid, args.get("board").and_then(Value::as_str))?;
    let left = boards.len().saturating_sub(MAX_EXPORTS);
    boards.truncate(MAX_EXPORTS);

    let stem = stem(&rel);
    let several = boards.len() > 1;
    let mut files = Vec::new();
    let mut smaller = false;
    for board in boards {
        let opts = RenderOptions {
            format,
            scale,
            max_side: None,
            min_side: Some(look::SHARP_SIDE),
        };
        let picture = hq_canvas::render(&laid, board.map(|b| b.id.as_str()), &opts)?;
        smaller |= scale.is_some_and(|s| picture.scale < s);
        let name = match board {
            Some(b) if several => format!("{stem} {}", b.name),
            _ => stem.to_string(),
        };
        files.push(keep(vault, &rel, &name, &picture)?);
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
