//! `pdf_form` and `pdf_sign`: the chat fills in a PDF form and puts the owner's signature on it.
//!
//! Both write a new file under `Exports/Forms/` and never change the one that came in. `pdf_sign`
//! uses only the signature the owner saved themselves ([`hq_db::owner_prefs::signature`]); no
//! tool can set one. It is on the owner's own typed turns only, and no helper or connector has it.
//! The picture handed to the model after signing shows a stand-in box where the signature is, so
//! the signature itself is not sent to a model provider.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use hq_convert::pdf_form::{self, Form, Kind, Marks, Placement, Request, SignAt, Signature};
use hq_db::Database;
use serde_json::{Map, Value, json};

use hq_tool_api::registry::HqTool;

use crate::look_at_image;

pub const FORM_TOOL: &str = "pdf_form";
pub const SIGN_TOOL: &str = "pdf_sign";

const OUT_DIR: &str = "Exports/Forms";
/// Longer side of a page picture, in pixels.
const PICTURE_EDGE: u32 = 1280;
/// Pages shown after writing.
const MAX_PICTURES: usize = 3;
/// Fields and printed lines listed for one call.
const MAX_FIELDS: usize = 150;
const MAX_LINES: usize = 120;

pub fn create_pdf_form_tools(vault: PathBuf, db: Option<Arc<Database>>) -> Vec<Box<dyn HqTool>> {
    let mut tools: Vec<Box<dyn HqTool>> = vec![Box::new(PdfFormTool {
        vault: vault.clone(),
    })];
    if let Some(db) = db {
        tools.push(Box::new(PdfSignTool { vault, db }));
    }
    tools
}

struct PdfFormTool {
    vault: PathBuf,
}

struct PdfSignTool {
    vault: PathBuf,
    db: Arc<Database>,
}

fn read_pdf(vault: &Path, raw: &str) -> Result<Vec<u8>> {
    let file = look_at_image::resolve(vault, raw)?;
    let size = std::fs::metadata(&file)?.len();
    if size > pdf_form::MAX_BYTES as u64 {
        bail!("{raw} is {} MB; the limit is 25 MB", size >> 20);
    }
    std::fs::read(&file).with_context(|| format!("could not read {raw}"))
}

fn file_arg(args: &Value) -> Result<String> {
    args.get("file")
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|f| !f.trim().is_empty())
        .context("missing required arg: file")
}

/// The name a copy is saved under: what the file is called, without the numbers an upload got or
/// the word an earlier step added.
fn clean_stem(raw: &str) -> String {
    let mut stem = Path::new(raw)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    // `_media/web/<day>/<millis>-<count>-name.pdf`
    let mut parts = stem.splitn(3, '-');
    if let (Some(at), Some(count), Some(rest)) = (parts.next(), parts.next(), parts.next())
        && at.len() >= 12
        && at.bytes().all(|b| b.is_ascii_digit())
        && count.bytes().all(|b| b.is_ascii_digit())
    {
        stem = rest.to_string();
    }
    for tail in [" (filled)", " (signed)"] {
        if let Some(at) = stem.rfind(tail) {
            stem.truncate(at);
        }
    }
    let stem: String = stem.chars().take(80).collect();
    let stem = stem.trim().trim_start_matches(['.', '_']).to_string();
    if stem.is_empty() { "form".into() } else { stem }
}

/// Writes a new file and never over an old one. Returns its vault path.
fn save(vault: &Path, source: &str, word: &str, bytes: &[u8]) -> Result<String> {
    hq_tool_api::util::assert_within_vault(vault, OUT_DIR)?;
    let dir = vault.join(OUT_DIR);
    std::fs::create_dir_all(&dir)?;
    if !dir.canonicalize()?.starts_with(vault.canonicalize()?) {
        bail!("{OUT_DIR} points outside the vault");
    }
    let stem = clean_stem(source);
    for n in 1..200 {
        let name = if n == 1 {
            format!("{stem} ({word}).pdf")
        } else {
            format!("{stem} ({word}) {n}.pdf")
        };
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(dir.join(&name))
        {
            Ok(mut file) => {
                file.write_all(bytes)?;
                return Ok(format!("{OUT_DIR}/{name}"));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
    }
    bail!("there are too many copies of {stem} in {OUT_DIR}; remove some first")
}

/// A picture of one page, written where a tool picture is read from.
fn picture(bytes: &[u8], page: u32, marks: &Marks) -> Result<String> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let png = pdf_form::render_page(bytes.to_vec(), page, PICTURE_EDGE, marks)?;
    let dir = look_at_image::copies_dir();
    look_at_image::sweep(&dir);
    std::fs::create_dir_all(&dir)?;
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let file = dir.join(format!("look-form-{}-{n}.png", std::process::id()));
    std::fs::write(&file, png)?;
    Ok(file.to_string_lossy().into_owned())
}

fn round(v: f32) -> i64 {
    v.round() as i64
}

fn looked(bytes: &[u8], form: &Form, page: u32) -> Result<Value> {
    let info = form
        .pages
        .get((page as usize).saturating_sub(1))
        .with_context(|| format!("there is no page {page}; this PDF has {}", form.pages.len()))?;
    let numbered: Vec<(usize, &pdf_form::Field)> = form
        .fields
        .iter()
        .enumerate()
        .filter(|(_, f)| f.page == page)
        .take(MAX_FIELDS)
        .collect();
    let fields: Vec<Value> = numbered
        .iter()
        .map(|(i, f)| {
            let mut v = serde_json::to_value(f).unwrap_or_default();
            if let Some(o) = v.as_object_mut() {
                o.remove("area");
                o.remove("page");
                o.insert("number".into(), json!(i + 1));
                // Only a signature box needs its size to be judged.
                if f.kind == Kind::Signature {
                    o.insert(
                        "size".into(),
                        json!([round(f.area.width), round(f.area.height)]),
                    );
                }
            }
            v
        })
        .collect();
    let mut out = json!({
        "pages": form.pages.len(),
        "page": page,
        "page_size": [round(info.width), round(info.height)],
    });
    let marks = if form.fields.is_empty() {
        out["no_fields"] = json!(
            "This PDF has no fillable fields. Write on it with `add` in fill: x and y are points \
             from the top left, y is the line the words sit on. The picture has a grid every 50 \
             points, numbered every 100."
        );
        out["printed_lines"] = info
            .lines
            .iter()
            .take(MAX_LINES)
            .map(|l| {
                json!({ "text": l.text, "x": round(l.x), "y": round(l.y), "ends": round(l.x + l.width) })
            })
            .collect();
        Marks::Grid
    } else {
        out["fields"] = json!(fields);
        if form.fields.iter().any(|f| f.page != page) {
            let mut others: Vec<u32> = form.fields.iter().map(|f| f.page).collect();
            others.sort_unstable();
            others.dedup();
            out["pages_with_fields"] = json!(others);
        }
        Marks::Boxes(
            numbered
                .iter()
                .map(|(i, f)| (*i as u32 + 1, f.area))
                .collect(),
        )
    };
    if form.digitally_signed {
        out["digitally_signed"] =
            json!("It already carries a digital signature; it will be added to, not rewritten.");
    }
    if form.xfa_only {
        out["cannot_fill"] = json!(
            "This is an Adobe XML form (XFA). Its boxes can only be filled in Adobe's reader; tell \
             the owner. Words can still be written on it with `add`, if the picture shows the form."
        );
    }
    match picture(bytes, page, &marks) {
        Ok(file) => out[hq_tool_api::pictures::KEY] = json!([file]),
        Err(e) => out["no_picture"] = json!(e.to_string()),
    }
    Ok(out)
}

/// Saves what was filled and shows the changed pages. `shown` is what the pictures are drawn
/// from, which for a signed form has a stand-in for the signature.
fn finished(
    vault: &Path,
    source: &str,
    word: &str,
    filled: &pdf_form::Filled,
    shown: &[u8],
) -> Result<Value> {
    let saved = save(vault, source, word, &filled.bytes)?;
    let mut out = json!({
        "saved": saved,
        "files": [{ "path": saved }],
        "pages_changed": filled.pages,
    });
    if !filled.notes.is_empty() {
        out["notes"] = json!(filled.notes);
    }
    let pictures: Vec<String> = filled
        .pages
        .iter()
        .take(MAX_PICTURES)
        .filter_map(|&p| picture(shown, p, &Marks::None).ok())
        .collect();
    if !pictures.is_empty() {
        out[hq_tool_api::pictures::KEY] = json!(pictures);
    }
    Ok(out)
}

fn request(args: &Value) -> Result<Request> {
    let values: Vec<(String, Value)> = match args.get("values") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Object(map)) => map.clone().into_iter().collect(),
        Some(_) => bail!("`values` is an object of field name to value"),
    };
    let add: Vec<Placement> = match args.get("add") {
        None | Some(Value::Null) => Vec::new(),
        Some(list) => serde_json::from_value(list.clone())
            .context("each entry of `add` needs page, x, y and text or tick")?,
    };
    if values.is_empty() && add.is_empty() {
        bail!("fill needs `values` or `add`; call look first to see what the form takes");
    }
    Ok(Request {
        values,
        add,
        sign: Vec::new(),
        keep_fields: args
            .get("keep_fields")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

#[async_trait]
impl HqTool for PdfFormTool {
    fn name(&self) -> &str {
        FORM_TOOL
    }

    fn description(&self) -> &str {
        "Fill in a PDF form. `look` shows a page's fields (names, kinds, the words beside them) \
         with a picture that numbers them; a form with no fields gets a grid to read places from. \
         `fill` writes a new copy (the original is not changed) and shows you the changed pages: \
         check them and fix anything off by filling the original again. Ask the owner for facts \
         you do not have; never invent them. To sign, use pdf_sign on the filled copy."
    }

    fn search_hint(&self) -> Option<&str> {
        Some("fill in complete a PDF form application fields write on PDF")
    }

    fn parameters(&self) -> Value {
        let mut add = Map::new();
        for (key, kind) in [
            ("page", "integer"),
            ("x", "number"),
            ("y", "number"),
            ("text", "string"),
            ("tick", "boolean"),
            ("size", "number"),
            ("width", "number"),
        ] {
            add.insert(key.into(), json!({ "type": kind }));
        }
        json!({
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ["look", "fill"] },
                "file": { "type": "string", "description": "Vault path of the PDF." },
                "page": { "type": "integer", "description": "For look: which page, from 1." },
                "values": {
                    "type": "object",
                    "description": "For fill: field name to value. True or false for a tick box."
                },
                "add": {
                    "type": "array",
                    "description": "For fill: words or ticks placed where there is no field. x, y in points from the top left; y is the line the words sit on, or the middle of a tick box. width wraps the words.",
                    "items": { "type": "object", "properties": add, "required": ["page", "x", "y"] }
                },
                "keep_fields": { "type": "boolean", "description": "For fill: leave the form fillable." }
            },
            "required": ["action", "file"]
        })
    }

    fn category(&self) -> &str {
        "convert"
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let vault = self.vault.clone();
        tokio::task::spawn_blocking(move || {
            let source = file_arg(&args)?;
            let bytes = read_pdf(&vault, &source)?;
            match args.get("action").and_then(Value::as_str) {
                Some("look") => {
                    let page = args.get("page").and_then(Value::as_u64).unwrap_or(1);
                    let form = pdf_form::inspect(bytes.clone())?;
                    looked(&bytes, &form, u32::try_from(page).unwrap_or(u32::MAX))
                }
                Some("fill") => {
                    let filled = pdf_form::fill(&bytes, &request(&args)?, None)?;
                    finished(&vault, &source, "filled", &filled, &filled.bytes)
                }
                _ => bail!("action must be look or fill"),
            }
        })
        .await?
    }
}

/// A box with a cross, the shape of the real signature, for the picture the model sees.
fn stand_in(shape: f32) -> Signature {
    let (w, h) = (shape * 100.0, 100.0);
    Signature::Strokes {
        width: w,
        height: h,
        strokes: vec![
            vec![[0.0, 0.0], [w, 0.0]],
            vec![[w, 0.0], [w, h]],
            vec![[w, h], [0.0, h]],
            vec![[0.0, h], [0.0, 0.0]],
            vec![[0.0, 0.0], [w, h]],
        ],
    }
}

#[async_trait]
impl HqTool for PdfSignTool {
    fn name(&self) -> &str {
        SIGN_TOOL
    }

    fn description(&self) -> &str {
        "Put the owner's saved signature on a PDF, when they ask you to sign it. Writes a new \
         signed copy and shows the page with a box where the signature is. Place it at a \
         signature field, or at page, x, y (y is the line to sign on). If none is saved yet, a \
         pad to draw it appears under your reply."
    }

    fn search_hint(&self) -> Option<&str> {
        Some("sign a PDF form document with my signature")
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "file": { "type": "string", "description": "Vault path of the PDF, usually the filled copy. Fields still in it are fixed into the page." },
                "at": {
                    "type": "array",
                    "description": "Where to sign.",
                    "items": {
                        "type": "object",
                        "properties": {
                            "field": { "type": "string" },
                            "page": { "type": "integer" },
                            "x": { "type": "number" },
                            "y": { "type": "number" },
                            "width": { "type": "number" }
                        }
                    }
                }
            },
            "required": ["file", "at"]
        })
    }

    fn category(&self) -> &str {
        "convert"
    }

    fn requires_live_user_turn(&self) -> bool {
        true
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let vault = self.vault.clone();
        let saved = hq_db::owner_prefs::signature(&self.db)?;
        tokio::task::spawn_blocking(move || {
            let source = file_arg(&args)?;
            let at: Vec<SignAt> = serde_json::from_value(
                args.get("at").cloned().context("missing required arg: at")?,
            )
            .context("`at` is a list of places: {field} or {page, x, y}")?;
            if at.is_empty() {
                bail!("`at` is empty; say where to sign");
            }
            let bytes = read_pdf(&vault, &source)?;
            let Some(signature) =
                saved.and_then(|s| serde_json::from_str::<Signature>(&s).ok())
            else {
                return Ok(json!({
                    "settings_card": hq_core::settings_cards::Card::Signature.id(),
                    "not_signed": "No signature is saved yet. A pad to draw it is under your reply. \
                                   Tell the owner to draw it and then ask you to sign again.",
                }));
            };
            let ask = Request {
                sign: at,
                ..Default::default()
            };
            let filled = pdf_form::fill(&bytes, &ask, Some(&signature))?;
            let shape = stand_in(signature.shape());
            let shown = pdf_form::fill(&bytes, &ask, Some(&shape))?;
            let mut out = finished(&vault, &source, "signed", &filled, &shown.bytes)?;
            out["picture_note"] = json!(
                "The picture shows a crossed box where the signature is; the saved file has the real one."
            );
            Ok(out)
        })
        .await?
    }
}

#[cfg(test)]
mod tests;
