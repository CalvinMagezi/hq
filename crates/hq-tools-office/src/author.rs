//! `office_create` and `office_export`: the agent makes a spreadsheet, document or deck as a native
//! note, then renders it as the file the owner opens, saved under `Exports/` in the vault.
//!
//! The note is the truth; the file is a render that can always be made again from it. The work is
//! `hq-suite-adapter::author`, and the file entry the chat draws as a card is
//! `hq_tool_api::files::file_entry`.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use serde_json::{Value, json};

use super::text;
use hq_convert::brand::BrandCue;
use hq_suite_adapter::author::NoteStyle;
use hq_tool_api::registry::HqTool;

pub fn create_author_tools(
    vault: PathBuf,
    seam: Option<hq_tool_api::office::SharedSeam>,
) -> Vec<Box<dyn HqTool>> {
    vec![
        Box::new(OfficeCreateTool {
            vault: vault.clone(),
            seam,
        }),
        Box::new(OfficeExportTool { vault }),
    ]
}

/// Renders the note at `path` as `format` into `Exports/<yyyy-mm>/` and returns the `files` entry
/// and the one-line statement of what was kept. The agent's `office_export` and the apps' Export
/// sheet both call this, so they make the same bytes.
pub async fn export_to_exports(vault: &Path, path: &str, format: &str) -> Result<Value> {
    export_to_exports_stamped(vault, path, format, None).await
}

/// [`export_to_exports`] with a date or time added to the file name (`<name>-<stamp>.<ext>`), for
/// an export a schedule makes again and again.
pub async fn export_to_exports_stamped(
    vault: &Path,
    path: &str,
    format: &str,
    stamp: Option<&str>,
) -> Result<Value> {
    let stem = Path::new(path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("export");
    let dir = vault.join(hq_tool_api::files::exports_month_dir());
    std::fs::create_dir_all(&dir)?;
    let stem = hq_tool_api::files::clean_stem(stem);
    let stem = match stamp {
        Some(stamp) => format!("{stem}-{stamp}"),
        None => stem,
    };
    let out = hq_tool_api::files::unique_path(&dir, &stem, format);
    let (vault_owned, note, fmt, dest) = (
        vault.to_path_buf(),
        path.to_string(),
        format.to_string(),
        out.clone(),
    );
    let declared = std::fs::read_to_string(vault.join(path))
        .ok()
        .and_then(|t| hq_suite_adapter::look::declared_kind(&t));
    let kind = declared.as_deref().unwrap_or("");
    if fmt == "png" && matches!(kind, "slides" | "doc" | "sheet") {
        return pictures_of_pages(vault, path, &out, stem_for_pages(&out)).await;
    }
    let mut done = if fmt == "pdf" && kind == "slides" {
        slides_pdf(&vault_owned, &note, &dest).await?
    } else if fmt == "pdf" || fmt == "png" {
        export_snapshot(&vault_owned, &note, &fmt, &dest).await?
    } else {
        crate::file_work(move || {
            hq_suite_adapter::author::export_note(&vault_owned, &note, &fmt, &dest)
        })
        .await??
    };
    if matches!(format, "docx" | "pptx" | "pdf")
        && let Ok(source) = std::fs::read_to_string(vault.join(path))
    {
        done.warnings
            .extend(hq_suite_adapter::slots::missing(vault, path, &source));
    }
    let rel = out
        .strip_prefix(vault)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut entry = hq_tool_api::files::file_entry(vault, &rel);
    entry["note"] = json!(path);
    entry["fidelity"] = json!(done.fidelity);
    let mut out = json!({
        "files": [entry],
        "web_path": rel,
        "fidelity": done.fidelity,
    });
    if !kind.is_empty() {
        out["kind"] = json!(kind);
    }
    if !done.warnings.is_empty() {
        out["warnings"] = json!(done.warnings);
    }
    Ok(out)
}

fn stem_for_pages(out: &Path) -> String {
    out.file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("pages")
        .to_string()
}

/// A deck as a PDF with one landscape page per slide, laid out by `slide_pages`.
async fn slides_pdf(
    vault: &Path,
    note_rel: &str,
    dest: &Path,
) -> Result<hq_suite_adapter::author::Exported> {
    let (v, rel) = (vault.to_path_buf(), note_rel.to_string());
    let (bytes, warnings) =
        crate::file_work(move || hq_suite_adapter::docs::slides_pdf(&v, &v.join(&rel))).await??;
    std::fs::write(dest, bytes)?;
    Ok(hq_suite_adapter::author::Exported {
        fidelity: "One landscape page per slide, in the house look. A close layout, not PowerPoint's own pixels.".into(),
        warnings,
    })
}

/// `png` of a deck, a document or a sheet: a picture per slide or page, saved beside each other
/// in `Exports/` and returned as `files`. The owner sees them on a phone with no Office app, and an
/// agent that reads pictures can open them to check the layout.
async fn pictures_of_pages(
    vault: &Path,
    note_rel: &str,
    out: &Path,
    stem: String,
) -> Result<Value> {
    const MAX_PAGES: usize = 12;
    let (v, rel) = (vault.to_path_buf(), note_rel.to_string());
    let looked =
        crate::file_work(move || hq_suite_adapter::look::render(&v, &rel, MAX_PAGES)).await??;
    let dir = out.parent().unwrap_or(vault).to_path_buf();
    let what = match looked.kind.as_str() {
        "slides" => "slide",
        "sheet" => "sheet page",
        _ => "page",
    };
    let mut files = Vec::new();
    for (i, png) in looked.images.iter().enumerate() {
        let path = hq_tool_api::files::unique_path(
            &dir,
            &format!("{stem}-{}-{}", what.replace(' ', "-"), i + 1),
            "png",
        );
        std::fs::write(&path, png)?;
        let rel = path
            .strip_prefix(vault)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut entry = hq_tool_api::files::file_entry(vault, &rel);
        entry["note"] = json!(note_rel);
        files.push(entry);
    }
    let (shown, pages) = (looked.images.len(), looked.pages);
    let made = match (shown, pages) {
        (1, 1) => format!("The {what} as a picture"),
        _ if shown == pages => format!("All {pages} {what}s as pictures"),
        _ => format!("The first {shown} of {pages} {what}s as pictures"),
    };
    let fidelity = format!(
        "{made}, drawn here: a close look at the layout, not the pixels Word, Excel or PowerPoint draw."
    );
    let mut result = json!({
        "files": files,
        "web_path": files_first(&files),
        "fidelity": fidelity,
        "kind": looked.kind,
    });
    if !looked.warnings.is_empty() {
        result["warnings"] = json!(looked.warnings);
    }
    Ok(result)
}

fn files_first(files: &[Value]) -> String {
    files
        .first()
        .and_then(|f| f["path"].as_str())
        .unwrap_or_default()
        .to_string()
}

/// The formats a note of this kind can be exported as, in the order the Export sheet lists them.
/// `md` is the note itself, offered for a document.
pub fn export_formats(kind: &str) -> &'static [&'static str] {
    match kind {
        "sheet" => &["xlsx", "csv", "pdf"],
        "doc" => &["docx", "pdf", "md"],
        "slides" => &["pptx", "pdf"],
        "dashboard" => &["pdf", "png"],
        _ => &[],
    }
}

/// The note as a PDF or a PNG by the same exporter `vault_export` uses, after the suite's typed
/// blocks are written out (tiles as numbers, plots and sheets as tables, comments left out).
async fn export_snapshot(
    vault: &Path,
    note_rel: &str,
    format: &str,
    dest: &Path,
) -> Result<hq_suite_adapter::author::Exported> {
    let note = hq_convert::note_pdf::resolve_note(vault, note_rel)
        .with_context(|| format!("note not found in the vault: {note_rel}"))?;
    let (v, rel) = (vault.to_path_buf(), note_rel.to_string());
    let prepared =
        crate::file_work(move || hq_suite_adapter::snapshot::prepare(&v, &rel)).await??;
    let fmt = if format == "png" {
        hq_export::Format::Png
    } else {
        hq_export::Format::Pdf
    };
    let (v, text) = (vault.to_path_buf(), prepared.text);
    let look = hq_suite_adapter::look::page_look(&text, prepared.landscape);
    let (done, warnings) = crate::file_work(move || {
        let done = hq_export::export_note_text_with(&v, &note, &text, fmt, None, &[], &look)?;
        let brand = hq_export::BrandLook::of_note(&v, &text).ok().flatten();
        let gaps = brand.map(|b| b.gaps(true)).unwrap_or_default();
        Ok::<_, hq_export::ExportError>((done, gaps))
    })
    .await?
    .map_err(|e| anyhow::anyhow!("{format} export failed: {e}"))?;
    std::fs::write(dest, &done.output.bytes)?;
    Ok(hq_suite_adapter::author::Exported {
        fidelity: prepared.fidelity,
        warnings,
    })
}

/// The `brand` parameter: the vault's own brands as an enum, `none` with them when `clearable`.
/// Built per call, since a brand is a folder in the vault and not a list in the program.
fn brand_param(vault: &Path, description: &str, clearable: bool) -> Value {
    let mut known: Vec<String> = hq_convert::brand::discover_brands(vault)
        .into_iter()
        .map(|b| b.slug)
        .collect();
    if known.is_empty() {
        return json!({ "type": "string", "description": "No brand kit in the vault yet: a brand is a `Notebooks/Projects/<Name>/Branding/` folder with a `brand-kit.md`." });
    }
    if clearable {
        known.push(hq_suite_adapter::author::NO_BRAND.into());
    }
    json!({ "type": "string", "enum": known, "description": description })
}

/// `office_create`: a native sheet, document or deck note, written from structured content.
pub struct OfficeCreateTool {
    vault: PathBuf,
    seam: Option<hq_tool_api::office::SharedSeam>,
}

#[async_trait]
impl HqTool for OfficeCreateTool {
    fn name(&self) -> &str {
        "office_create"
    }

    /// Shown in the phone's deferred catalog and read by the per-turn hint ranker: the words a
    /// person asks with (Excel, Word, PowerPoint), since the description speaks of notes.
    fn search_hint(&self) -> Option<&str> {
        Some(
            "Make a new spreadsheet, Word document or PowerPoint deck. Excel xlsx docx pptx sheet slide slides presentation write brief report proposal letter page budget ledger invoice table template savings group school fees",
        )
    }

    fn description(&self) -> &str {
        "Make a spreadsheet, document or slide deck as a note in the vault. Give `kind` \
         (sheet, doc or slides), a `title`, and either `sheets` (for a sheet: columns with a \
         `type` of text, int, num, bool, date, pct or a currency code like ugx, and rows; a \
         cell starting with `=` is a formula, a blank cell stays blank) or `content` (Markdown, \
         for a document; for slides one `## heading` per slide). The note is the truth; call \
         `office_export` next to make the .xlsx, .docx or .pptx file the owner opens. Never \
         write a deliverable anywhere else. For a proposal, one-pager, letter or deck, give `template` \
         and `title`, with the finished text as `content` or without it for an outline to fill; the \
         other templates are sheets with sample rows to replace (`sales-dashboard` has tiles and \
         charts, for PDF and PNG). Give `brand` for a company with a brand kit in the vault. Do not hand-write an HTML page and save it with \
         `vault_write_note`; only if the owner asks for a custom HTML page, make it one \
         self-contained document with inline style and markup (the viewer allows no outside \
         network, so no CDN scripts, fonts or images) as the only fenced html block in the \
         note."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "required": ["title"],
            "properties": {
                "kind": { "type": "string", "enum": ["sheet", "doc", "slides"], "description": "Needed unless `template` is given." },
                "template": { "type": "string", "enum": hq_suite_adapter::templates::names(&self.vault), "description": "The layout and sections to use. A company's own version is used when it has one." },
                "title": { "type": "string" },
                "folder": { "type": "string", "description": "Vault-relative folder, default Notebooks/Office." },
                "content": { "type": "string", "description": "Markdown body for doc or slides." },
                "brand": brand_param(&self.vault, "The company this is for: its logo, colours, font and title style go on every file made from the note. Left out, a kit is used when the folder or title names it; `none` for the house look.", true),
                "accent": { "type": "string", "description": "Only when the owner asks for a colour: a dark hex colour for the headings, table headers and bars of every file made from this note. Otherwise leave it out." },
                "toc": { "type": "boolean", "description": "Word only: a table of contents after the title." },
                "header": { "type": "string", "description": "Word only: text for the page header, such as the company name." },
                "cover": { "type": ["string", "boolean"], "description": "Word and PDF: a cover page before the document. A string is the lines under the title, separated by `|` (for example `Prepared for Kampala schools | December 2026`); true is the title alone. For a proposal or report that leaves the building, not for a one page note." },
                "sheets": {
                    "type": "array",
                    "description": "For kind=sheet: one entry per sheet.",
                    "items": {
                        "type": "object",
                        "required": ["columns", "rows"],
                        "properties": {
                            "name": { "type": "string" },
                            "columns": {
                                "type": "array",
                                "items": {
                                    "type": "object",
                                    "required": ["name"],
                                    "properties": {
                                        "name": { "type": "string" },
                                        "type": { "type": "string" }
                                    }
                                }
                            },
                            "rows": { "type": "array", "items": { "type": "array" } }
                        }
                    }
                }
            }
        })
    }

    fn category(&self) -> &str {
        "office"
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        use hq_suite_adapter::author::{Kind, SheetInput, create_note};
        use hq_suite_adapter::tidy;
        let title = text(&args, "title")?.to_string();
        let folder = args
            .get("folder")
            .and_then(Value::as_str)
            .map(str::to_string);
        let (style, brand) = self.style(&args).await?;
        // A brand or colour the call chose needs no reminder of which kits there are.
        let unbranded = brand_arg(&args).is_none() && args.get("accent").is_none();
        if let Some(name) = args.get("template").and_then(Value::as_str) {
            if let Some(made) = self
                .written(name, &title, folder.clone(), &args, &style, &brand)
                .await?
            {
                return Ok(made);
            }
            let vault = self.vault.clone();
            let name = name.to_string();
            let rel = crate::file_work(move || {
                hq_suite_adapter::templates::create(&vault, &name, &title, folder.as_deref())
            })
            .await??;
            self.apply_style(&rel, style).await?;
            if let Some(seam) = &self.seam {
                seam.created(&rel, &args);
            }
            let name = args.get("template").and_then(Value::as_str).unwrap_or("");
            return Ok(self.made(
                &rel,
                hq_suite_adapter::templates::kind(name).unwrap_or("sheet"),
                brand,
                unbranded,
                "Open the note and replace the sample rows, then call office_export: it checks the note as it makes the file.",
            ));
        }
        let mut sheets: Vec<SheetInput> = tidy::sheets_from(&args)?;
        let kind = match args.get("kind").and_then(Value::as_str) {
            Some(k) => Kind::parse(k)?,
            None if !sheets.is_empty() => Kind::Sheet,
            None => bail!("say which `kind`: sheet, doc or slides"),
        };
        let mut tidied: Vec<String> = sheets.iter_mut().flat_map(tidy::sheet).collect();
        let content = args.get("content").and_then(Value::as_str).map(|c| {
            let (text, said) = tidy::markdown(kind, &title, c);
            tidied.extend(said);
            text
        });
        let vault = self.vault.clone();
        let rel = crate::file_work(move || {
            create_note(
                &vault,
                kind,
                &title,
                folder.as_deref(),
                content.as_deref(),
                &sheets,
            )
        })
        .await??;
        self.apply_style(&rel, style).await?;
        if let Some(seam) = &self.seam {
            seam.created(&rel, &args);
        }
        let mut made = self.made(
            &rel,
            kind.name(),
            brand,
            unbranded,
            "Call office_export: it checks the note as it makes the file. Fix anything it lists and export again.",
        );
        if !tidied.is_empty() {
            made["tidied"] = json!(tidied);
        }
        Ok(made)
    }
}

impl OfficeCreateTool {
    /// The look the call asks for, checked before a note is written, so a brand that cannot be
    /// used leaves no plain note behind. `None` when it asks for nothing. A call that names no
    /// brand gets the kit its folder or title plainly points at (the second value says which and
    /// why), so a company's document comes out as that company's without anyone asking.
    async fn style(&self, args: &Value) -> Result<(Option<NoteStyle>, Option<(String, BrandCue)>)> {
        let mut style = NoteStyle {
            accent: args
                .get("accent")
                .and_then(Value::as_str)
                .map(str::to_string),
            brand: brand_arg(args),
            toc: args.get("toc").and_then(Value::as_bool).unwrap_or(false),
            header: args
                .get("header")
                .and_then(Value::as_str)
                .map(str::to_string),
            layout: None,
            cover: match args.get("cover") {
                Some(Value::String(s)) => Some(s.clone()),
                Some(Value::Bool(true)) => Some(String::new()),
                _ => None,
            },
        };
        let folder = args.get("folder").and_then(Value::as_str).unwrap_or("");
        let title = args.get("title").and_then(Value::as_str).unwrap_or("");
        let (vault, folder, title) = (self.vault.clone(), folder.to_string(), title.to_string());
        crate::file_work(move || {
            let guessed = match style.brand {
                None => hq_convert::brand::brand_for(&vault, &folder, &title),
                Some(_) => None,
            };
            if let Some((slug, _)) = &guessed {
                style.brand = Some(slug.clone());
            }
            if style == NoteStyle::default() {
                return Ok((None, None));
            }
            hq_suite_adapter::author::check_style(&vault, &style).map(|_| (Some(style), guessed))
        })
        .await?
    }

    /// A proposal, one-pager, letter or deck, or a template a company keeps: the call's `content`
    /// with the template's standard text put in, or an outline to fill. `None` for a sheet.
    async fn written(
        &self,
        name: &str,
        title: &str,
        folder: Option<String>,
        args: &Value,
        style: &Option<NoteStyle>,
        brand: &Option<(String, BrandCue)>,
    ) -> Result<Option<Value>> {
        use hq_suite_adapter::author::create_note;
        use hq_suite_adapter::{templates::written, tidy};
        let (vault, name_owned) = (self.vault.clone(), name.to_string());
        let slug = style.as_ref().and_then(|s| s.brand.clone());
        let Some(template) =
            crate::file_work(move || written::load(&vault, &name_owned, slug.as_deref())).await??
        else {
            return Ok(None);
        };
        let kind = template.kind;
        let mut tidied = Vec::new();
        let filled = match args.get("content").and_then(Value::as_str) {
            Some(c) if !c.trim().is_empty() => {
                let (text, said) = tidy::markdown(kind, title, c);
                tidied = said;
                (template.fill(&text), true)
            }
            _ => (template.outline(), false),
        };
        let (filled, given) = filled;
        let mut look = template.style.clone();
        if let Some(asked) = style {
            look.accent = asked.accent.clone();
            look.brand = asked.brand.clone();
            look.toc |= asked.toc;
            look.header = asked.header.clone().or(look.header);
            look.cover = asked.cover.clone().or(look.cover);
        }
        if args.get("cover") == Some(&Value::Bool(false)) {
            look.cover = None;
        }
        let (vault, title, text) = (
            self.vault.clone(),
            title.to_string(),
            filled.markdown.clone(),
        );
        let rel = crate::file_work(move || {
            create_note(&vault, kind, &title, folder.as_deref(), Some(&text), &[])
        })
        .await??;
        self.apply_style(&rel, Some(look)).await?;
        if let Some(seam) = &self.seam {
            seam.created(&rel, args);
        }
        let unbranded = brand_arg(args).is_none() && args.get("accent").is_none();
        let next = if given {
            "Call office_export: it checks the note as it makes the file. Fix anything it lists and export again."
        } else {
            "Write each part in `to_write` over its `_drafting_` line with office_edit, using only facts you have; remove a part you have nothing for. Then call office_export."
        };
        let mut made = self.made(&rel, kind.name(), brand.clone(), unbranded, next);
        // A company's own guidance is a note in the vault, read as every note is.
        let listed = |parts: &[(String, String)]| -> Value {
            match &template.own_note {
                Some(_) => json!(parts.iter().map(|(h, _)| h).collect::<Vec<_>>()),
                None => parts
                    .iter()
                    .map(|(h, w)| json!({ "part": h, "write": w }))
                    .collect(),
            }
        };
        let names = |parts: &[(String, String)]| -> Vec<String> {
            parts.iter().map(|(h, _)| h.clone()).collect()
        };
        if given {
            if !filled.to_write.is_empty() {
                made["not_in_content"] = json!(names(&filled.to_write));
                made["not_in_content_why"] = json!(
                    "The template has these parts and `content` did not. Add one with office_edit only if you have the facts for it."
                );
            }
        } else {
            made["to_write"] = listed(&filled.to_write);
            if !filled.optional.is_empty() {
                made["only_if_real"] = listed(&filled.optional);
            }
        }
        if !filled.added.is_empty() {
            made["standard_text"] = json!(filled.added);
        }
        if let Some(note) = &template.own_note {
            made["template_note"] = json!(note);
            if !given {
                made["template_note_why"] = json!(
                    "The company's own template: read it with vault_read for what goes in each part."
                );
            }
        }
        if !template.own_files.is_empty() {
            made["own_files"] = json!(template.own_files);
            made["own_files_why"] = json!(
                "The company also has its own file for this. To keep that exact layout, change it with office_open (`look`, then `set`) instead."
            );
        }
        if !tidied.is_empty() {
            made["tidied"] = json!(tidied);
        }
        Ok(Some(made))
    }

    /// What `office_create` answers: the note, the brand it was given without being asked, and
    /// the step that comes next (the check before the file, so it is not exported twice).
    fn made(
        &self,
        rel: &str,
        kind: &str,
        brand: Option<(String, BrandCue)>,
        unbranded: bool,
        next: &str,
    ) -> Value {
        let mut out = json!({ "note": rel, "kind": kind, "next": next });
        if let Some((slug, cue)) = brand {
            out["brand"] = json!(slug);
            out["brand_why"] = json!(format!(
                "Its {slug} brand kit is on because {}. If it is not for them, pass `brand` `none` to office_export.",
                cue.words()
            ));
        } else if unbranded {
            let kits: Vec<String> = hq_convert::brand::discover_brands(&self.vault)
                .into_iter()
                .map(|b| b.slug)
                .collect();
            if !kits.is_empty() {
                out["brand_kits"] = json!(kits);
                out["brand_why"] = json!(
                    "No brand kit is on. If this goes out for one of these companies, pass `brand` to office_export."
                );
            }
        }
        out
    }

    /// Writes the look into the note's frontmatter.
    async fn apply_style(&self, rel: &str, style: Option<NoteStyle>) -> Result<()> {
        let Some(style) = style else {
            return Ok(());
        };
        write_style(&self.vault, rel, style).await
    }
}

fn brand_arg(args: &Value) -> Option<String> {
    args.get("brand")
        .and_then(Value::as_str)
        .map(|b| b.trim().to_lowercase())
        .filter(|b| !b.is_empty())
}

async fn write_style(vault: &Path, rel: &str, style: NoteStyle) -> Result<()> {
    let (vault, rel) = (vault.to_path_buf(), rel.to_string());
    crate::file_work(move || hq_suite_adapter::author::style_note(&vault, &rel, &style)).await?
}

/// Checks the note as part of exporting it, so a file is never passed on as finished on the
/// strength of having been written, and no second call has to be remembered. The faults join the
/// export's `warnings` and the receipt the handover asks for is kept. A note that is not an office
/// note (`vault_export`'s kind of note) has nothing to check.
async fn check_with_export(vault: &Path, note: &str, out: &mut Value) {
    let office = std::fs::read_to_string(vault.join(note))
        .is_ok_and(|t| hq_tool_api::office_qa::office_kind(&t).is_some());
    if !office {
        return;
    }
    let report = match crate::check::run(vault, note).await {
        Ok(report) => report,
        Err(e) => {
            out["checked"] = json!(false);
            out["check_next"] = json!(format!(
                "The note could not be checked ({e:#}). Say so to the owner; do not call the file finished."
            ));
            return;
        }
    };
    let mut warnings: Vec<Value> = out["warnings"].as_array().cloned().unwrap_or_default();
    for issue in report["issues"].as_array().into_iter().flatten() {
        if !warnings.contains(issue) {
            warnings.push(issue.clone());
        }
    }
    let verdict = report["verdict"].as_str().unwrap_or_default();
    out["checked"] = json!(verdict == hq_tool_api::office_qa::PASS);
    if verdict == hq_tool_api::office_qa::UNAVAILABLE {
        out["check_next"] = json!(
            "The pages could not be drawn, so only formulas and wording were checked. Say so; do not describe how it looks."
        );
    } else if !warnings.is_empty() {
        out["check_next"] = json!(
            "Fix what `warnings` lists in the note (office_edit), then export again. Do not tell the owner it is ready until then."
        );
    }
    if !warnings.is_empty() {
        out["warnings"] = Value::Array(warnings);
    }
}

/// `office_export`: render a note as xlsx, csv, docx, pptx or pdf into `Exports/`.
pub struct OfficeExportTool {
    vault: PathBuf,
}

impl OfficeExportTool {
    pub fn new(vault: PathBuf) -> Self {
        Self { vault }
    }
}

#[async_trait]
impl HqTool for OfficeExportTool {
    fn name(&self) -> &str {
        "office_export"
    }

    /// Shown in the phone's deferred catalog and read by the per-turn hint ranker: the words a
    /// person asks with (Excel, Word, PowerPoint), since the description speaks of notes.
    fn search_hint(&self) -> Option<&str> {
        Some(
            "Turn a sheet, document or deck note into an Excel, Word, PowerPoint, PDF or CSV file to open or send. Export xlsx docx pptx pdf csv png share email attach",
        )
    }

    fn description(&self) -> &str {
        "Turn an office note into a file the owner can open or share: `path` is the note, \
         `format` is xlsx or csv (a note with sheets), docx (a document), pptx (a deck), pdf (a deck is one landscape page per slide), or png (a dashboard as one picture; a deck, document or sheet as a picture per slide or page, to look at the layout or share it from a phone). \
         The file is saved under Exports/ in the vault and returned as a `files` entry the chat \
         shows as a card. The result's `fidelity` says in one line what was kept; repeat it to \
         the owner. An xlsx, docx, pptx or pdf export also checks the note: if it has \
         `warnings` (a total that does not add up, a formula that errors, a crowded slide), fix \
         the note and export again before you send it. `checked` true means nothing was found."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "required": ["path", "format"],
            "properties": {
                "path": { "type": "string", "description": "The note, vault-relative." },
                "format": { "type": "string", "enum": ["xlsx", "csv", "docx", "pptx", "pdf", "png"] },
                "brand": brand_param(&self.vault, "Only to change whose brand kit the note uses, from now on: a company's name, or `none` for the house look. Leave out to keep what the note says.", true)
            }
        })
    }

    fn category(&self) -> &str {
        "office"
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let path = super::note_path(&args)?;
        let format = text(&args, "format")?.to_string();
        // The apps' Export sheet calls export_to_exports too and may open any note of the owner's;
        // only the agent's tool refuses HQ's private folders (the finance ledger lives in _data).
        let private =
            hq_vault::rel_path::protected_folder(&path, hq_vault::rel_path::PRIVATE_FOLDERS);
        if private.map_or(true, |hit| hit.is_some()) {
            bail!("'{path}' is in a folder HQ keeps private; open it in the app to export it");
        }
        if let Some(brand) = brand_arg(&args) {
            let style = NoteStyle {
                brand: Some(brand),
                ..NoteStyle::default()
            };
            write_style(&self.vault, &path, style).await?;
        }
        let mut out = export_to_exports(&self.vault, &path, &format).await?;
        if matches!(format.as_str(), "xlsx" | "docx" | "pptx" | "pdf") {
            check_with_export(&self.vault, &path, &mut out).await;
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_kind_offers_its_own_formats() {
        assert_eq!(export_formats("sheet"), ["xlsx", "csv", "pdf"]);
        assert_eq!(export_formats("doc"), ["docx", "pdf", "md"]);
        assert_eq!(export_formats("slides"), ["pptx", "pdf"]);
        assert_eq!(export_formats("dashboard"), ["pdf", "png"]);
        assert!(export_formats("drive-item").is_empty());
    }

    fn author_tools(vault: &std::path::Path) -> (Box<dyn HqTool>, Box<dyn HqTool>) {
        let mut t = create_author_tools(vault.to_path_buf(), None);
        let export = t.pop().unwrap();
        let create = t.pop().unwrap();
        (create, export)
    }

    fn stock_args() -> Value {
        json!({
            "kind": "sheet",
            "title": "AI stocks",
            "sheets": [{
                "name": "Stocks",
                "columns": [
                    {"name": "ticker"}, {"name": "price", "type": "usd"},
                    {"name": "shares", "type": "int"}, {"name": "value", "type": "usd"},
                    {"name": "source"}, {"name": "as of", "type": "date"}
                ],
                "rows": [
                    ["NVDA", 120.5, 10, "=B2*C2", "example.com/quote", "2026-11-18"],
                    ["AMD", 150, 4, "=B3*C3", "example.com/quote", "2026-11-18"],
                    ["Total", null, "=SUM(C2:C3)", "=SUM(D2:D3)", "", ""]
                ]
            }]
        })
    }

    #[tokio::test]
    async fn a_picture_named_from_the_vaults_root_is_placed_and_a_missing_one_is_named() {
        let vault = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(vault.path().join("_media")).unwrap();
        std::fs::create_dir_all(vault.path().join("Notebooks/Office")).unwrap();
        image::RgbImage::new(4, 4)
            .save(vault.path().join("_media/farm.png"))
            .unwrap();
        std::fs::write(
            vault.path().join("Notebooks/Office/n.md"),
            "---\nsuite_kind: doc\n---\n\n# N\n\n![The farm](_media/farm.png)\n\n![The gate](_media/gate.png)\n",
        )
        .unwrap();
        for format in ["docx", "pdf"] {
            let out = export_to_exports(vault.path(), "Notebooks/Office/n.md", format)
                .await
                .unwrap();
            let warned = out["warnings"].to_string();
            assert!(warned.contains("gate.png"), "{format}: {warned}");
            assert!(!warned.contains("farm.png"), "{format}: {warned}");
        }
        let docx = std::fs::read_dir(vault.path().join(hq_tool_api::files::exports_month_dir()))
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .find(|p| p.extension().is_some_and(|e| e == "docx"))
            .unwrap();
        let bytes = std::fs::read(docx).unwrap();
        assert!(
            bytes.windows(11).any(|w| w == b"word/media/"),
            "the picture is in the Word file"
        );
    }

    #[tokio::test]
    async fn a_small_models_near_misses_still_make_a_right_file_and_wrong_sums_are_named() {
        let vault = tempfile::tempdir().unwrap();
        let (create, export) = author_tools(vault.path());
        let made = create
            .execute(json!({
                "title": "Costs",
                "columns": ["Item", "Cost (UGX)"],
                "rows": [{"item": "Sand", "cost (ugx)": "1,200"}, {"item": "Lime", "cost (ugx)": "800"},
                         {"item": "Total", "cost (ugx)": "2,500"}]
            }))
            .await
            .unwrap();
        assert!(
            made["tidied"][0].as_str().unwrap().contains("ugx"),
            "{made}"
        );
        let note = made["note"].as_str().unwrap();
        let out = export
            .execute(json!({"path": note, "format": "xlsx"}))
            .await
            .unwrap();
        assert_eq!(out["checked"], false, "{out}");
        assert!(out["warnings"].to_string().contains("2,000"), "{out}");

        for (kind, content, expect) in [
            (
                "doc",
                "## Price\n\n| Item | Cost |\n|---|---|\n| a | 10 |\n| b | 20 |\n| Total | 40 |",
                "add to 30",
            ),
            (
                "doc",
                "## Price\n\n| Item | Cost |\n| a | 10 |",
                "did not come out as a table",
            ),
            ("slides", "Just a line.", "no slides"),
        ] {
            let made = create
                .execute(json!({"kind": kind, "title": expect, "content": content}))
                .await
                .unwrap();
            let format = if kind == "doc" { "docx" } else { "pptx" };
            let out = export
                .execute(json!({"path": made["note"], "format": format}))
                .await
                .unwrap();
            assert!(
                out["warnings"].to_string().contains(expect),
                "{expect}: {out}"
            );
        }
    }

    #[tokio::test]
    async fn an_export_says_whether_the_note_was_checked_as_it_stands() {
        let vault = tempfile::tempdir().unwrap();
        let (create, export) = author_tools(vault.path());
        let made = create.execute(stock_args()).await.unwrap();
        let note = made["note"].as_str().unwrap().to_string();

        let out = export
            .execute(json!({"path": note, "format": "xlsx"}))
            .await
            .unwrap();
        assert_eq!(out["checked"], true, "{out}");
        assert!(out.get("check_next").is_none());
        assert!(
            out.get(hq_tool_api::pictures::KEY).is_none(),
            "no pictures ride along with an export"
        );
        assert!(
            hq_tool_api::office_qa::unchecked(vault.path(), [note.as_str()]).is_empty(),
            "the handover finds the receipt"
        );

        // A picture export is a look, not a deliverable: it carries no verdict.
        let png = export
            .execute(json!({"path": note, "format": "png"}))
            .await
            .unwrap();
        assert!(png.get("checked").is_none());
    }

    #[tokio::test]
    async fn a_template_makes_a_working_note_the_owner_can_export() {
        let vault = tempfile::tempdir().unwrap();
        let (create, export) = author_tools(vault.path());
        let made = create
            .execute(json!({"template": "stock", "title": "Shop stock"}))
            .await
            .unwrap();
        let note = made["note"].as_str().unwrap().to_string();
        assert!(vault.path().join(&note).exists());
        let out = export
            .execute(json!({"path": note, "format": "xlsx"}))
            .await
            .unwrap();
        assert!(out["files"][0]["path"].as_str().unwrap().ends_with(".xlsx"));
        let bad = create
            .execute(json!({"template": "nope", "title": "x"}))
            .await
            .unwrap_err();
        assert!(bad.to_string().contains("not a template"));
    }

    #[tokio::test]
    async fn the_private_data_folder_cannot_be_exported_into_the_open() {
        let vault = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(vault.path().join("_data/finance")).unwrap();
        let sheet = "```sheet name=L types=\"text\"\n| a |\n|---|\n| x |\n```\n";
        std::fs::write(vault.path().join("_data/finance/ledger.md"), sheet).unwrap();
        let (_, export) = author_tools(vault.path());
        let out = export
            .execute(json!({"path": "_data/finance/ledger.md", "format": "xlsx"}))
            .await;
        assert!(out.is_err(), "the ledger was exported");
        assert!(
            !vault.path().join("Exports").exists(),
            "nothing was written"
        );
    }

    #[tokio::test]
    async fn a_sheet_goes_from_request_to_note_to_xlsx_in_the_vault() {
        let vault = tempfile::tempdir().unwrap();
        let (create, export) = author_tools(vault.path());
        let made = create.execute(stock_args()).await.unwrap();
        let note = made["note"].as_str().unwrap();
        assert_eq!(note, "Notebooks/Office/AI stocks.md");
        let text = std::fs::read_to_string(vault.path().join(note)).unwrap();
        assert!(text.contains("suite_kind: sheet") && text.contains("suite_fidelity: native"));
        assert!(
            text.contains("```sheet name=Stocks types=\"text,usd,int,usd,text,date\""),
            "{text}"
        );

        let out = export
            .execute(json!({"path": note, "format": "xlsx"}))
            .await
            .unwrap();
        let file = &out["files"][0];
        let rel = file["path"].as_str().unwrap();
        assert!(
            rel.starts_with("Exports/") && rel.ends_with("/AI stocks.xlsx"),
            "{rel}"
        );
        assert_eq!(file["kind"], "sheet");
        assert_eq!(file["note"], note);
        assert!(file["fidelity"].as_str().unwrap().contains("Formulas"));
        assert!(
            out["fidelity"].as_str().unwrap().contains("Formulas"),
            "{out}"
        );
        let bytes = std::fs::read(vault.path().join(rel)).unwrap();
        let sniffed = hq_convert::ingest::sniff::sniff(&bytes, "xlsx");
        assert_eq!(sniffed.kind, hq_convert::ingest::sniff::Kind::Xlsx);

        // A second export never overwrites the first.
        let again = export
            .execute(json!({"path": note, "format": "xlsx"}))
            .await
            .unwrap();
        assert_ne!(again["files"][0]["path"], file["path"]);
        let csv = export
            .execute(json!({"path": note, "format": "csv"}))
            .await
            .unwrap();
        let csv_text =
            std::fs::read_to_string(vault.path().join(csv["web_path"].as_str().unwrap())).unwrap();
        assert!(csv_text.contains("NVDA,120.5,10,1205,"), "{csv_text}");
    }

    #[tokio::test]
    async fn png_of_a_deck_is_a_picture_per_slide_and_its_pdf_is_one_landscape_page_per_slide() {
        let vault = tempfile::tempdir().unwrap();
        let (create, export) = author_tools(vault.path());
        let deck = create
            .execute(json!({"kind": "slides", "title": "Pitch", "content": "## Problem\n\n- slow\n\n## Plan\n\n- fast"}))
            .await
            .unwrap();
        let pngs = export
            .execute(json!({"path": deck["note"], "format": "png"}))
            .await
            .unwrap();
        let files = pngs["files"].as_array().unwrap();
        assert_eq!(files.len(), 3, "title slide and two cards: {pngs}");
        for f in files {
            let bytes = std::fs::read(vault.path().join(f["path"].as_str().unwrap())).unwrap();
            assert!(bytes.starts_with(&[0x89, b'P', b'N', b'G']));
        }
        assert!(
            pngs["fidelity"]
                .as_str()
                .unwrap()
                .starts_with("All 3 slides as pictures"),
            "{pngs}"
        );

        let pdf = export
            .execute(json!({"path": deck["note"], "format": "pdf"}))
            .await
            .unwrap();
        let bytes = std::fs::read(vault.path().join(pdf["web_path"].as_str().unwrap())).unwrap();
        assert!(bytes.starts_with(b"%PDF"));
        let text = String::from_utf8_lossy(&bytes);
        assert!(
            text.contains("/MediaBox [0 0 960 540]") || text.contains("960"),
            "landscape slide pages"
        );
    }

    fn zip_part(vault: &Path, file: &Value, part: &str) -> String {
        use std::io::Read;
        let bytes = std::fs::read(vault.join(file["path"].as_str().unwrap())).unwrap();
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut text = String::new();
        zip.by_name(part)
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        text
    }

    #[tokio::test]
    async fn a_cover_is_a_page_of_its_own_in_the_word_file_and_the_pdf() {
        let vault = tempfile::tempdir().unwrap();
        let (create, export) = author_tools(vault.path());
        let with = create
            .execute(json!({"kind": "doc", "title": "Supplier brief", "content": "## Scope\n\nOne page.", "cover": "Prepared for the schools programme | December 2026"}))
            .await
            .unwrap();
        let text =
            std::fs::read_to_string(vault.path().join(with["note"].as_str().unwrap())).unwrap();
        assert!(
            text.contains("suite_cover: \"Prepared for the schools programme | December 2026\""),
            "{text}"
        );
        let docx = export
            .execute(json!({"path": with["note"], "format": "docx"}))
            .await
            .unwrap();
        let xml = zip_part(vault.path(), &docx["files"][0], "word/document.xml");
        assert!(
            xml.contains("Prepared for the schools programme") && xml.contains("December 2026")
        );
        assert!(
            xml.contains("w:type=\"page\""),
            "a page break follows the cover"
        );

        // The PDF has one more page than the same note without a cover.
        let without = create
            .execute(
                json!({"kind": "doc", "title": "Plain brief", "content": "## Scope\n\nOne page."}),
            )
            .await
            .unwrap();
        let pages = |v: &Value| {
            let pdf =
                std::fs::read(vault.path().join(v["files"][0]["path"].as_str().unwrap())).unwrap();
            String::from_utf8_lossy(&pdf)
                .matches("/Type /Page\n")
                .count()
                + String::from_utf8_lossy(&pdf).matches("/Type/Page/").count()
        };
        let a = export
            .execute(json!({"path": with["note"], "format": "pdf"}))
            .await
            .unwrap();
        let b = export
            .execute(json!({"path": without["note"], "format": "pdf"}))
            .await
            .unwrap();
        assert!(pages(&a) > pages(&b), "{} vs {}", pages(&a), pages(&b));
        // `true` is a cover with the title alone.
        let bare = create
            .execute(json!({"kind": "doc", "title": "Bare", "content": "Text.", "cover": true}))
            .await
            .unwrap();
        let text =
            std::fs::read_to_string(vault.path().join(bare["note"].as_str().unwrap())).unwrap();
        assert!(text.contains("suite_cover: true"), "{text}");
    }

    #[tokio::test]
    async fn a_brand_colour_reaches_the_word_excel_and_powerpoint_files_and_a_bad_one_is_refused() {
        let vault = tempfile::tempdir().unwrap();
        let (create, export) = author_tools(vault.path());
        let doc = create
            .execute(json!({"kind": "doc", "title": "Brief", "content": "## Scope\n\nOne page.\n\n| a | b |\n|---|---|\n| 1 | 2 |", "accent": "#0b6e4f", "toc": true, "header": "Acme"}))
            .await
            .unwrap();
        let docx = export
            .execute(json!({"path": doc["note"], "format": "docx"}))
            .await
            .unwrap();
        let xml = zip_part(vault.path(), &docx["files"][0], "word/document.xml").to_lowercase()
            + &zip_part(vault.path(), &docx["files"][0], "word/styles.xml").to_lowercase();
        assert!(
            xml.contains("0b6e4f") && !xml.contains("1f4e79"),
            "docx accent"
        );

        let deck = create
            .execute(json!({"kind": "slides", "title": "Pitch", "content": "## A\n\n| a | b |\n|---|---|\n| 1 | 2 |", "accent": "0B6E4F"}))
            .await
            .unwrap();
        let pptx = export
            .execute(json!({"path": deck["note"], "format": "pptx"}))
            .await
            .unwrap();
        let theme = zip_part(vault.path(), &pptx["files"][0], "ppt/theme/theme1.xml");
        assert!(
            theme.contains("0B6E4F") && !theme.contains("1F4E79"),
            "{theme}"
        );
        let slide = zip_part(vault.path(), &pptx["files"][0], "ppt/slides/slide1.xml");
        assert!(slide.contains("0B6E4F"), "the title slide is on the accent");

        let sheet = create
            .execute(json!({"kind": "sheet", "title": "Stock", "sheets": [{"columns": [{"name": "item"}, {"name": "qty", "type": "int"}], "rows": [["Sugar", 4]]}], "accent": "#0B6E4F"}))
            .await
            .unwrap();
        let xlsx = export
            .execute(json!({"path": sheet["note"], "format": "xlsx"}))
            .await
            .unwrap();
        let styles = zip_part(vault.path(), &xlsx["files"][0], "xl/styles.xml");
        assert!(
            styles.contains("FF0B6E4F") && !styles.contains("1F4E79"),
            "{styles}"
        );

        let bad = create
            .execute(json!({"kind": "doc", "title": "X", "content": "## a", "accent": "green"}))
            .await
            .unwrap_err();
        assert!(bad.to_string().contains("#0B6E4F"), "{bad}");

        // A colour too pale for white text is named at export.
        let pale = create
            .execute(json!({"kind": "doc", "title": "Pale", "content": "## a\n\ntext", "accent": "#F5D90A"}))
            .await
            .unwrap();
        let out = export
            .execute(json!({"path": pale["note"], "format": "docx"}))
            .await
            .unwrap();
        assert!(
            out["warnings"][0].as_str().unwrap().contains("too light"),
            "{out}"
        );
    }

    #[tokio::test]
    async fn an_export_names_what_a_person_would_see_wrong_and_a_clean_one_names_nothing() {
        let vault = tempfile::tempdir().unwrap();
        let (create, export) = author_tools(vault.path());
        let bullets: String = (0..9).map(|i| format!("- point {i}\n")).collect();
        let crowded = create
            .execute(json!({"kind": "slides", "title": "Pitch", "content": format!("## Costs\n\n{bullets}\n## Plan\n\nTBD")}))
            .await
            .unwrap();
        let out = export
            .execute(json!({"path": crowded["note"], "format": "pptx"}))
            .await
            .unwrap();
        let warnings = out["warnings"].as_array().expect("warnings listed");
        let text = warnings
            .iter()
            .map(|w| w.as_str().unwrap())
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            text.contains("Slide 2") && text.contains("9 bullets"),
            "{text}"
        );
        assert!(text.contains("TBD"), "{text}");

        let clean = create
            .execute(json!({"kind": "slides", "title": "Pitch", "content": "## Problem\n\n- slow\n\n## Plan\n\n- fast"}))
            .await
            .unwrap();
        let out = export
            .execute(json!({"path": clean["note"], "format": "pptx"}))
            .await
            .unwrap();
        assert!(out.get("warnings").is_none(), "{out}");
    }

    #[tokio::test]
    async fn a_document_and_a_deck_export_and_bad_requests_say_why() {
        let vault = tempfile::tempdir().unwrap();
        let (create, export) = author_tools(vault.path());
        let doc = create
            .execute(json!({"kind": "doc", "title": "Brief", "content": "Intro text.\n\n## Scope\n\nOne page."}))
            .await
            .unwrap();
        let deck = create
            .execute(json!({"kind": "slides", "title": "Pitch", "content": "## Problem\n\n- slow\n\n## Plan\n\n- fast"}))
            .await
            .unwrap();
        let d = export
            .execute(json!({"path": doc["note"], "format": "docx"}))
            .await
            .unwrap();
        assert_eq!(d["files"][0]["kind"], "doc");
        let p = export
            .execute(json!({"path": deck["note"], "format": "pptx"}))
            .await
            .unwrap();
        assert_eq!(p["files"][0]["kind"], "slides");
        assert!(p["fidelity"].as_str().unwrap().contains("slide"));

        let no_sheet = export
            .execute(json!({"path": doc["note"], "format": "xlsx"}))
            .await
            .unwrap_err();
        assert!(no_sheet.to_string().contains("no sheet"), "{no_sheet}");
        assert!(
            create
                .execute(json!({"kind": "doc", "title": "x"}))
                .await
                .is_err()
        );
        let bad_type = create
            .execute(json!({"kind": "sheet", "title": "t", "sheets": [{"columns": [{"name": "a", "type": "dollars"}], "rows": []}]}))
            .await
            .unwrap_err();
        assert!(bad_type.to_string().contains("column type"), "{bad_type}");
        let ragged = create
            .execute(json!({"kind": "sheet", "title": "t", "sheets": [{"columns": [{"name": "a"}], "rows": [[1, 2]]}]}))
            .await
            .unwrap_err();
        assert!(ragged.to_string().contains("row 1"), "{ragged}");
    }

    /// Opens an exported workbook in LibreOffice headless and converts it to csv, which only
    /// works when its formulas are intact. Opt in:
    /// `cargo test -p hq-tools --features suite --lib libreoffice_opens -- --ignored`
    #[tokio::test]
    #[ignore = "needs LibreOffice (`soffice`) on the PATH"]
    async fn libreoffice_opens_the_workbook_and_recalculates_its_formulas() {
        let vault = tempfile::tempdir().unwrap();
        let (create, export) = author_tools(vault.path());
        let made = create.execute(stock_args()).await.unwrap();
        let out = export
            .execute(json!({"path": made["note"], "format": "xlsx"}))
            .await
            .unwrap();
        let xlsx = vault.path().join(out["web_path"].as_str().unwrap());
        let dir = tempfile::tempdir().unwrap();
        let status = std::process::Command::new("soffice")
            .args(["--headless", "--convert-to", "csv", "--outdir"])
            .arg(dir.path())
            .arg(&xlsx)
            .status()
            .unwrap();
        assert!(status.success());
        let csv = std::fs::read_to_string(dir.path().join("AI stocks.csv")).unwrap();
        assert!(csv.contains("1205") && csv.contains("1805"), "{csv}");
    }

    #[tokio::test]
    async fn a_dashboard_exports_as_a_pdf_and_a_png_with_its_numbers_and_tables() {
        let vault = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(vault.path().join("Notebooks")).unwrap();
        let note = "---\ntitle: Shop dashboard\nsuite_kind: dashboard\n---\n# Shop dashboard\n\n```sheet name=Stock types=\"text,int\"\n| item | qty |\n|---|---|\n| Sugar | 40 |\n| Salt | 25 |\n```\n\n```tile from=\"B2:B3\" fn=sum label=\"Units\"\n```\n\n```plot type=bar from=\"A1:B3\" x=item y=qty title=\"Units by item\"\n```\n\n```comment on=0123456789ab by=Sam\nDo not share this.\n```\n";
        std::fs::write(vault.path().join("Notebooks/shop.md"), note).unwrap();
        for (format, magic) in [("pdf", &b"%PDF"[..]), ("png", &b"\x89PNG"[..])] {
            let out = export_to_exports(vault.path(), "Notebooks/shop.md", format)
                .await
                .unwrap();
            let rel = out["files"][0]["path"].as_str().unwrap();
            assert!(rel.ends_with(&format!("/shop.{format}")), "{rel}");
            let bytes = std::fs::read(vault.path().join(rel)).unwrap();
            assert!(bytes.starts_with(magic), "{format} bytes");
            let fidelity = out["fidelity"].as_str().unwrap();
            assert!(
                fidelity.contains("harts are drawn") && fidelity.contains("comments"),
                "{fidelity}"
            );
        }
    }
}

#[cfg(test)]
#[path = "brand_tests.rs"]
mod brand_tests;

#[cfg(test)]
#[path = "template_tests.rs"]
mod template_tests;
