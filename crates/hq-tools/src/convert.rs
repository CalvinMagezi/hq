//! Conversion tools — inbound (any → Markdown) and outbound (Markdown → any).
//!
//! Registered under category `"convert"` in the tool registry.
//!
//! Tools:
//!   - `convert_to_markdown` — convert a file at a given path to Markdown
//!   - `convert_from_markdown` — export Markdown to DOCX, PDF, HTML, etc. via pandoc
//!   - `vault_export` — export a vault note as pdf, png, svg, html, md, xlsx, csv, json, jsonl, xml, latex, ipynb, jira or code (frontmatter and wikilinks cleaned up)
//!   - `file_deliver` — copy a file a session made into Exports/ and return its typed `files` entry (see `deliver.rs`)
//!   - `vault_export_pdf` — the PDF-only form of `vault_export`
//!   - `ocr_extract_text` — extract text from an image via macOS Vision (on-device, model-agnostic)

use std::path::{Path, PathBuf};
use std::str::FromStr;

use anyhow::Result;
use async_trait::async_trait;
use serde_json::{Value, json};
use tracing::info;

use hq_convert::brand::{BrandKit, load_brand_kit};
use hq_convert::inbound::InboundConverter;
use hq_convert::ingest::{ConvertOptions, OcrMode};
use hq_convert::note_pdf::resolve_note;
use hq_convert::ocr::OcrEngine;
use hq_export::{Format, export_note};

use crate::brand::brand_param_schema;
use hq_convert::outbound::OutboundConverter;
use hq_convert::types::{ConvertError, ExportFormat};

use crate::deliver::{self, FileDeliverTool, file_entry};
use hq_tool_api::registry::HqTool;

// ─── ConvertToMarkdownTool ─────────────────────────────────────────────────

pub struct ConvertToMarkdownTool {
    vault_path: PathBuf,
}

#[async_trait]
impl HqTool for ConvertToMarkdownTool {
    fn name(&self) -> &str {
        "convert_to_markdown"
    }

    fn description(&self) -> &str {
        "Convert a file to Markdown text and return it with a conversion report. Reads \
         DOCX, DOC, ODT, RTF, PPTX, PPT, ODP, XLSX, XLS, ODS, CSV/TSV, HTML, XML, plain text, \
         PDF (tables rebuilt, scanned pages read by OCR when available) and images (OCR). \
         The format is decided from the file's content, not only its name. The report names \
         the engine, whether anything was dropped (images, charts, text boxes) and the \
         source hash. Nothing is written; to turn files already in the vault into notes use \
         vault_import."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Absolute path, or a path relative to the vault (such as _media/2026-09-19/statement.pdf)."
                },
                "ocr": {
                    "type": "boolean",
                    "description": "Read scanned PDFs and pictures of text with OCR when the host has it (default true)."
                }
            },
            "required": ["path"]
        })
    }

    fn category(&self) -> &str {
        "convert"
    }

    fn is_read_only(&self) -> bool {
        true
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let path_str = args
            .get("path")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("missing required arg: path"))?;

        let path = file_to_read(path_str, &self.vault_path)?;

        let ocr = if args.get("ocr").and_then(Value::as_bool).unwrap_or(true) {
            OcrMode::Auto
        } else {
            OcrMode::Off
        };
        let opts = ConvertOptions {
            ocr,
            ..ConvertOptions::default()
        };

        info!(path = %path.display(), "convert_to_markdown: converting");

        let converted = InboundConverter::new()
            .map_err(|e| anyhow::anyhow!("failed to initialise converter: {e}"))?
            .convert_with_report(&path, &opts)
            .await
            .map_err(|e| anyhow::anyhow!("conversion failed: {e}"))?;

        Ok(json!({
            "markdown": converted.markdown,
            "title": converted.title,
            "source_path": path.to_string_lossy(),
            "format_detected": converted.report.source_format,
            "report": converted.report,
        }))
    }
}

/// Vault folders that hold identity, threads and databases; documents never belong there.
const PROTECTED_VAULT_DIRS: [&str; 4] = ["_system", "_threads", "_data", "_trash"];

/// An export may not land in HQ's own config directory or the vault's private folders.
fn refuse_protected_output(dest: &Path, vault: &Path) -> Result<()> {
    let absolute = if dest.is_absolute() {
        dest.to_path_buf()
    } else {
        std::env::current_dir()?.join(dest)
    };
    let dest = hq_tool_api::util::lexically_normalize(&absolute);
    let hq_dir = hq_tool_api::util::lexically_normalize(&hq_core::config::HqConfig::hq_dir());
    let in_vault_private = PROTECTED_VAULT_DIRS
        .iter()
        .any(|d| dest.starts_with(hq_tool_api::util::lexically_normalize(&vault.join(d))));
    if dest.starts_with(&hq_dir) || in_vault_private {
        anyhow::bail!(
            "output '{}' is inside HQ's config directory or the vault's private folders; pick another location",
            dest.display()
        );
    }
    Ok(())
}

/// The file a tool was asked to read. A relative path that is not found as given is looked for in
/// the vault, which is where an agent that has just listed files, or been sent a photo, found it.
fn file_to_read(given: &str, vault: &Path) -> Result<PathBuf> {
    let given = PathBuf::from(given);
    let in_vault = vault.join(&given);
    let path = if given.is_absolute() || given.exists() || !in_vault.exists() {
        given
    } else {
        in_vault
    };
    if !path.exists() {
        anyhow::bail!("file not found: {}", path.display());
    }
    refuse_private_data(&path, vault)?;
    // The owner's Skip permissions switch opens their own logins to the file tools, never HQ's.
    let closed = if hq_tool_api::skip_permissions::on() {
        crate::secret_paths::is_hqs_own(&path)
    } else {
        crate::secret_paths::classify_path(&path).is_some()
    };
    if closed {
        anyhow::bail!(
            "'{}' holds sign-ins or keys, which no tool reads out",
            path.display()
        );
    }
    Ok(path)
}

/// `_data` holds HQ's database and keys and the owner's private records, and the hidden files in
/// HQ's other private folders are its own state. A tool that reads a file by path must not open
/// anything of either, however the path is spelled.
fn refuse_private_data(path: &Path, vault: &Path) -> Result<()> {
    let (Ok(path), Ok(vault)) = (path.canonicalize(), vault.canonicalize()) else {
        return Ok(());
    };
    if path.starts_with(vault.join("_data")) {
        anyhow::bail!(
            "'{}' is in the vault's _data folder, which no tool reads",
            path.display()
        );
    }
    if let Ok(inside) = path.strip_prefix(&vault)
        && crate::write_policy::names_private_state(&inside.to_string_lossy())
    {
        anyhow::bail!(
            "'{}' is HQ's own state, which no tool reads",
            path.display()
        );
    }
    Ok(())
}

/// A destination inside the vault. A relative path is taken from the vault root; one that leads
/// outside it is refused, because a file there is invisible to the owner and to every client.
fn confine_to_vault(dest: &Path, vault: &Path) -> Result<PathBuf> {
    let joined = if dest.is_absolute() {
        dest.to_path_buf()
    } else {
        vault.join(dest)
    };
    let dest = hq_tool_api::util::lexically_normalize(&joined);
    if !dest.starts_with(hq_tool_api::util::lexically_normalize(vault)) {
        anyhow::bail!(
            "output '{}' is outside the vault, where nobody can open it. Leave `output` out to save to Exports/, or make the file elsewhere and call file_deliver",
            dest.display()
        );
    }
    Ok(dest)
}

// ─── ConvertFromMarkdownTool ────────────────────────────────────────────────

pub struct ConvertFromMarkdownTool {
    vault_path: PathBuf,
}

#[async_trait]
impl HqTool for ConvertFromMarkdownTool {
    fn name(&self) -> &str {
        "convert_from_markdown"
    }

    fn description(&self) -> &str {
        "Export Markdown content to another format (DOCX, PDF, PPTX, HTML, EPUB, RTF) using pandoc. \
         Pandoc 2.15 or newer must be installed: `brew install pandoc` on macOS. Pass `brand` for docx/pptx to \
         apply that client's reference-doc styling — see brand_assets_list for what's registered. \
         Images are embedded only from the vault (a relative path is taken from the vault root) or as data: URIs; \
         any other image is replaced by its alt text."
    }

    fn parameters(&self) -> Value {
        let mut brand_schema = brand_param_schema(&self.vault_path);
        if let Some(obj) = brand_schema.as_object_mut() {
            obj.insert(
                "description".into(),
                json!(
                    "Brand slug. Resolves a per-brand --reference-doc for docx/pptx from \
                     Notebooks/Projects/<Brand>/Branding/brand.yaml. Ignored for other formats \
                     (no pandoc reference-doc mechanism exists for xlsx/pdf)."
                ),
            );
        }
        json!({
            "type": "object",
            "properties": {
                "content": {
                    "type": "string",
                    "description": "Markdown text to convert."
                },
                "format": {
                    "type": "string",
                    "enum": ["pdf", "docx", "pptx", "html", "epub", "rtf"],
                    "description": "Target output format."
                },
                "output": {
                    "type": "string",
                    "description": "Optional destination inside the vault (a vault-relative path, or an absolute path under the vault). Defaults to Exports/<yyyy-mm>/<name>.<format>. Paths outside the vault are refused."
                },
                "name": {
                    "type": "string",
                    "description": "File name without extension, used when `output` is not given (default: document)."
                },
                "brand": brand_schema
            },
            "required": ["content", "format"]
        })
    }

    fn category(&self) -> &str {
        "convert"
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let content = args
            .get("content")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("missing required arg: content"))?;

        let format_str = args
            .get("format")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("missing required arg: format"))?;

        let format = ExportFormat::from_str(format_str)
            .map_err(|e| anyhow::anyhow!("invalid format '{format_str}': {e}"))?;

        let dest = match args.get("output").and_then(|v| v.as_str()) {
            Some(out) => confine_to_vault(Path::new(out), &self.vault_path)?,
            None => {
                let stem = deliver::clean_stem(
                    args.get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("document"),
                );
                let dir = self.vault_path.join(deliver::exports_month_dir());
                std::fs::create_dir_all(&dir)?;
                deliver::unique_path(&dir, &stem, format_str)
            }
        };
        refuse_protected_output(&dest, &self.vault_path)?;

        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }

        OutboundConverter::check_pandoc().map_err(|e| match e {
            ConvertError::PandocNotFound => anyhow::anyhow!("{e}"),
            other => anyhow::anyhow!("{other}"),
        })?;

        let brand_kit = match args.get("brand").and_then(|v| v.as_str()) {
            Some(slug) => Some(
                load_brand_kit(&self.vault_path, slug)
                    .map_err(|e| anyhow::anyhow!("brand resolution failed: {e}"))?,
            ),
            None => None,
        };

        info!(format = %format, dest = %dest.display(), "convert_from_markdown: exporting");

        OutboundConverter::convert_with_images(
            content,
            &format,
            &dest,
            brand_kit.as_ref(),
            hq_convert::pandoc::ImageRule::Vault(&self.vault_path),
        )
        .await
        .map_err(|e| anyhow::anyhow!("export failed: {e}"))?;

        let size = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
        let rel = dest
            .strip_prefix(&self.vault_path)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();

        Ok(json!({
            "output_path": dest.to_string_lossy(),
            "web_path": rel,
            "files": [file_entry(&self.vault_path, &rel)],
            "format": format.pandoc_format(),
            "size_bytes": size,
        }))
    }
}

// ─── VaultExportTool / VaultExportPdfTool ──────────────────────────────────

/// Shared by `vault_export` and its `vault_export_pdf` alias.
pub(crate) async fn run_note_export(
    vault_path: &std::path::Path,
    args: &Value,
    fixed_format: Option<Format>,
) -> Result<Value> {
    let reference = args
        .get("path")
        .and_then(|v| v.as_str())
        .ok_or_else(|| anyhow::anyhow!("missing required arg: path"))?;
    let format = match fixed_format {
        Some(f) => f,
        None => args
            .get("format")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("missing required arg: format"))?
            .parse::<Format>()
            .map_err(|e| anyhow::anyhow!("{e}"))?,
    };
    let languages: Vec<String> = args
        .get("languages")
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|l| l.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();

    let note = resolve_note(vault_path, reference)
        .ok_or_else(|| anyhow::anyhow!("note not found in the vault: {reference}"))?;
    let brand_kit = match args.get("brand").and_then(|v| v.as_str()) {
        Some("none") => None,
        Some(slug) => Some(
            load_brand_kit(vault_path, slug)
                .map_err(|e| anyhow::anyhow!("brand resolution failed: {e}"))?,
        ),
        None => folder_brand(vault_path, &note),
    };

    info!(note = %note.display(), %format, "vault_export: exporting");
    let done = export_note(vault_path, &note, format, brand_kit.as_ref(), &languages)
        .await
        .map_err(|e| anyhow::anyhow!("{format} export failed: {e}"))?;

    // The extension comes from the result: a note with several tables exports
    // as a zip even when the format is csv.
    let (dest, in_vault) = match args.get("output").and_then(|v| v.as_str()) {
        Some(out) => {
            let out = PathBuf::from(out);
            refuse_protected_output(&out, vault_path)?;
            (out, false)
        }
        None => {
            let stem = note
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "note".into());
            let name = format!("{stem}.{}", done.output.extension);
            (vault_path.join("Exports").join(name), true)
        }
    };
    if let Some(parent) = dest.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(&dest, &done.output.bytes)?;

    let web_path = in_vault
        .then(|| dest.strip_prefix(vault_path).ok())
        .flatten()
        .map(|p| p.to_string_lossy().into_owned());

    let files: Vec<Value> = web_path
        .iter()
        .map(|rel| file_entry(vault_path, rel))
        .collect();
    let outside_note = (!in_vault).then_some(
        "Saved outside the vault: the owner cannot open this from Notes or chat. Call file_deliver to bring it in.",
    );

    Ok(json!({
        "output_path": dest.to_string_lossy(),
        "web_path": web_path,
        "files": files,
        "in_vault": in_vault,
        "note": outside_note,
        "brand": brand_kit.as_ref().map(|k| &k.brand),
        "title": done.title,
        "format": format.name(),
        "mime": done.output.mime,
        "size_bytes": done.output.bytes.len(),
    }))
}

/// The kit of the company whose project folder the note is filed in, for an export that names
/// none. A note that says its own brand (`suite_brand`) is left to the exporter.
fn folder_brand(vault_path: &std::path::Path, note: &std::path::Path) -> Option<BrandKit> {
    let raw = std::fs::read_to_string(note).ok()?;
    if hq_convert::brand::note_brand(&raw).is_some() {
        return None;
    }
    let root = vault_path
        .canonicalize()
        .unwrap_or_else(|_| vault_path.into());
    let folder = note
        .strip_prefix(vault_path)
        .or_else(|_| note.strip_prefix(&root))
        .ok()?
        .parent()?
        .to_string_lossy()
        .replace('\\', "/");
    let (slug, _) = hq_convert::brand::brand_for(vault_path, &folder, "")?;
    load_brand_kit(vault_path, &slug).ok()
}

fn export_params(vault_path: &std::path::Path, with_format: bool) -> Value {
    let mut brand_schema = brand_param_schema(vault_path);
    if let Some(obj) = brand_schema.as_object_mut() {
        obj.insert(
            "description".into(),
            json!(
                "Brand slug: the file gets that brand's logo, colours, font and footer. Left out, \
                 the note's own `suite_brand` is used, else the kit of the company folder the note \
                 is in. `none` for the house look."
            ),
        );
        if let Some(known) = obj.get_mut("enum").and_then(Value::as_array_mut) {
            known.push(json!("none"));
        }
    }
    let mut props = json!({
        "path": {
            "type": "string",
            "description": "The note: vault-relative path (Notebooks/Inbox/Plan.md), the same without .md, or a bare note name."
        },
        "output": {
            "type": "string",
            "description": "Optional absolute destination. Defaults to Exports/<note name>.<ext> inside the vault."
        },
        "brand": brand_schema
    });
    if with_format {
        let names: Vec<&str> = Format::ALL.iter().map(|f| f.name()).collect();
        props["format"] = json!({
            "type": "string",
            "enum": names,
            "description": "Output format."
        });
        props["languages"] = json!({
            "type": "array",
            "items": {"type": "string"},
            "description": "For format=code only: keep just the code blocks in these languages."
        });
    }
    let required: Vec<&str> = if with_format {
        vec!["path", "format"]
    } else {
        vec!["path"]
    };
    json!({ "type": "object", "properties": props, "required": required })
}

pub struct VaultExportTool {
    vault_path: PathBuf,
}

#[async_trait]
impl HqTool for VaultExportTool {
    fn name(&self) -> &str {
        "vault_export"
    }

    fn description(&self) -> &str {
        "Export a vault note as a file that can be shared outside the vault, with no external tools. \
         Formats: pdf, docx, png and svg (a styled page or one tall image), html (one self-contained file), \
         md (cleaned Markdown); xlsx, csv, json, jsonl, xml and latex export \
         the note's tables (several tables become sheets, a zip, or keyed groups); ipynb (a notebook \
         with Python blocks as code cells); jira (wiki markup); code (the note's fenced code blocks as \
         a file or zip). Frontmatter is dropped, [[wikilinks]] become plain text, callouts become boxes, \
         and images are embedded only when they live inside the vault. Saved to \
         Exports/<note>.<ext> in the vault unless `output` is given; the web UI serves it from the \
         returned `web_path`. Pass `brand` for a client's accent colour and font. For pptx, or a docx built on a \
         brand's Word template, use convert_from_markdown."
    }

    fn parameters(&self) -> Value {
        export_params(&self.vault_path, true)
    }

    fn category(&self) -> &str {
        "convert"
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        run_note_export(&self.vault_path, &args, None).await
    }
}

/// The original PDF-only tool, kept so existing prompts and skills keep working.
pub struct VaultExportPdfTool {
    vault_path: PathBuf,
}

#[async_trait]
impl HqTool for VaultExportPdfTool {
    fn name(&self) -> &str {
        "vault_export_pdf"
    }

    fn description(&self) -> &str {
        "Export a vault note as a PDF that can be shared outside the vault (same as vault_export with \
         format=pdf). Frontmatter is dropped, [[wikilinks]] become plain text, and images embedded \
         from the vault are included (anything outside the vault is left out). Saved to \
         Exports/<note>.pdf in the vault unless `output` is given; the web UI serves it from the \
         returned `web_path`. Pass `brand` to use that client's colour and font."
    }

    fn parameters(&self) -> Value {
        export_params(&self.vault_path, false)
    }

    fn category(&self) -> &str {
        "convert"
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        run_note_export(&self.vault_path, &args, Some(Format::Pdf)).await
    }
}

// ─── OcrExtractTextTool ─────────────────────────────────────────────────────

pub struct OcrExtractTextTool {
    vault_path: PathBuf,
}

#[async_trait]
impl HqTool for OcrExtractTextTool {
    fn name(&self) -> &str {
        "ocr_extract_text"
    }

    fn description(&self) -> &str {
        "Extract text from an image. Screenshot, photo or scan, with on-device OCR (macOS Vision, or \
         tesseract on Linux). No LLM call, so it works regardless of which model is active. \
         Use this whenever you're handed an image and need its text (e.g. a screenshot of a card, \
         chat, or document). With tesseract the result also says how sure OCR was: an average \
         confidence and the words it doubted most, numbers first. Check those against the image."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Absolute path, or a path relative to the vault, to the image file (png, jpg, jpeg, tiff, bmp, gif, webp)."
                }
            },
            "required": ["path"]
        })
    }

    fn category(&self) -> &str {
        "convert"
    }

    fn is_read_only(&self) -> bool {
        true
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let path_str = args
            .get("path")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("missing required arg: path"))?;

        let path = file_to_read(path_str, &self.vault_path)?;

        info!(path = %path.display(), "ocr_extract_text: running OCR");

        let read = OcrEngine::read_image(&path)
            .await
            .map_err(|e| anyhow::anyhow!("OCR failed: {e}"))?;
        let c = &read.confidence;
        let confidence = c.mean.map(|mean| {
            json!({
                "average": mean.round(),
                "words": c.words,
                "uncertain_words": c.low_words,
                "least_sure": c.doubtful.iter().map(|d| json!({"word": d.text, "confidence": d.confidence.round()})).collect::<Vec<_>>(),
            })
        });

        Ok(json!({
            "text": read.text,
            "source_path": path.to_string_lossy(),
            "engine": if cfg!(target_os = "macos") { "vision" } else { "tesseract" },
            "confidence": confidence,
        }))
    }
}

/// Create all conversion tools.
pub fn create_convert_tools(vault_path: PathBuf) -> Vec<Box<dyn HqTool>> {
    vec![
        Box::new(ConvertToMarkdownTool {
            vault_path: vault_path.clone(),
        }),
        Box::new(ConvertFromMarkdownTool {
            vault_path: vault_path.clone(),
        }),
        Box::new(VaultExportTool {
            vault_path: vault_path.clone(),
        }),
        Box::new(VaultExportPdfTool {
            vault_path: vault_path.clone(),
        }),
        Box::new(FileDeliverTool::new(vault_path.clone())),
        Box::new(OcrExtractTextTool { vault_path }),
    ]
}

#[cfg(test)]
mod protected_output_tests {
    use super::*;

    #[test]
    fn exports_cannot_land_in_config_or_vault_private_folders() {
        let vault = Path::new("/srv/hq/.vault");
        let hq_dir = hq_core::config::HqConfig::hq_dir();
        for bad in [
            hq_dir.join("config.yaml"),
            vault.join("_system/SOUL.md"),
            vault.join("_threads/x.jsonl"),
            vault.join("Notebooks/../_data/vault.db"),
        ] {
            assert!(
                refuse_protected_output(&bad, vault).is_err(),
                "{}",
                bad.display()
            );
        }
        for ok in [
            vault.join("Notebooks/report.docx"),
            PathBuf::from("/tmp/out.pdf"),
        ] {
            assert!(
                refuse_protected_output(&ok, vault).is_ok(),
                "{}",
                ok.display()
            );
        }
    }
}

#[cfg(test)]
mod confine_tests {
    use super::*;

    #[test]
    fn a_destination_must_stay_in_the_vault() {
        let vault = Path::new("/srv/hq/.vault");
        let inside = confine_to_vault(Path::new("Notebooks/x.docx"), vault).unwrap();
        assert_eq!(inside, vault.join("Notebooks/x.docx"));
        assert!(confine_to_vault(&vault.join("Exports/y.pdf"), vault).is_ok());
        for bad in [
            "/tmp/x.docx",
            "../escape.docx",
            "Notebooks/../../escape.docx",
        ] {
            let err = confine_to_vault(Path::new(bad), vault)
                .unwrap_err()
                .to_string();
            assert!(err.contains("file_deliver"), "{bad}: {err}");
        }
    }

    #[tokio::test]
    async fn convert_from_markdown_refuses_an_outside_output_before_doing_any_work() {
        let v = tempfile::tempdir().unwrap();
        let tool = ConvertFromMarkdownTool {
            vault_path: v.path().to_path_buf(),
        };
        let err = tool
            .execute(json!({"content": "x", "format": "docx", "output": "/tmp/out.docx"}))
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("outside the vault"), "{err}");
        assert!(!v.path().join("Exports").exists());
    }
}

#[cfg(test)]
mod export_tests {
    use super::*;

    fn vault() -> tempfile::TempDir {
        let v = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(v.path().join("Notebooks/Inbox")).unwrap();
        std::fs::write(
            v.path().join("Notebooks/Inbox/Plan.md"),
            "---\ntitle: Plan\n---\nHello\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```python\nprint(1)\n```\n",
        )
        .unwrap();
        std::fs::write(v.path().join("Notebooks/Inbox/Prose.md"), "Only words.\n").unwrap();
        v
    }

    fn tool(v: &tempfile::TempDir) -> VaultExportTool {
        VaultExportTool {
            vault_path: v.path().to_path_buf(),
        }
    }

    #[tokio::test]
    async fn a_note_in_a_companys_folder_goes_out_as_that_companys() {
        let v = vault();
        let dir = v.path().join("Notebooks/Projects/Northwind");
        std::fs::create_dir_all(dir.join("Branding")).unwrap();
        std::fs::write(
            dir.join("Branding/brand.yaml"),
            "brand: northwind\nprimary_color: \"#207A2C\"\nfont: Poppins\n",
        )
        .unwrap();
        std::fs::write(dir.join("Offer.md"), "# Offer\n\nText\n").unwrap();
        let tool = tool(&v);
        let note = "Notebooks/Projects/Northwind/Offer.md";
        let own = tool
            .execute(json!({"path": note, "format": "pdf"}))
            .await
            .unwrap();
        assert_eq!(own["brand"], "northwind", "{own}");
        let plain = tool
            .execute(json!({"path": note, "format": "pdf", "brand": "none"}))
            .await
            .unwrap();
        assert!(plain["brand"].is_null(), "{plain}");
        let elsewhere = tool
            .execute(json!({"path": "Plan", "format": "pdf"}))
            .await
            .unwrap();
        assert!(elsewhere["brand"].is_null(), "{elsewhere}");
    }

    #[tokio::test]
    async fn exports_land_in_the_vault_exports_folder_with_the_real_extension() {
        let v = vault();
        let out = tool(&v)
            .execute(json!({"path": "Plan", "format": "csv"}))
            .await
            .unwrap();
        assert_eq!(out["web_path"], "Exports/Plan.csv");
        assert_eq!(out["files"][0]["path"], "Exports/Plan.csv");
        assert_eq!(out["files"][0]["kind"], "sheet");
        assert_eq!(out["format"], "csv");
        let written = std::fs::read_to_string(v.path().join("Exports/Plan.csv")).unwrap();
        assert_eq!(written, "a,b\n1,2\n");
    }

    #[tokio::test]
    async fn an_explicit_output_path_is_honoured_and_has_no_web_path() {
        let v = vault();
        let dest = v.path().join("elsewhere/out.md");
        let out = tool(&v)
            .execute(json!({"path": "Plan", "format": "md", "output": dest.to_string_lossy()}))
            .await
            .unwrap();
        assert!(out["web_path"].is_null());
        assert_eq!(out["in_vault"], false);
        assert!(out["files"].as_array().unwrap().is_empty());
        assert!(out["note"].as_str().unwrap().contains("file_deliver"));
        assert!(std::fs::read_to_string(dest).unwrap().starts_with("# Plan"));
    }

    #[tokio::test]
    async fn code_export_filters_by_language() {
        let v = vault();
        let out = tool(&v)
            .execute(json!({"path": "Plan", "format": "code", "languages": ["python"]}))
            .await
            .unwrap();
        assert_eq!(out["web_path"], "Exports/Plan.py");
    }

    #[tokio::test]
    async fn bad_requests_fail_with_a_message_the_agent_can_act_on() {
        let v = vault();
        let t = tool(&v);
        let err = |r: Result<Value>| r.unwrap_err().to_string();
        assert!(err(t.execute(json!({"format": "csv"})).await).contains("path"));
        assert!(err(t.execute(json!({"path": "Plan"})).await).contains("format"));
        let unknown = err(t.execute(json!({"path": "Plan", "format": "wat"})).await);
        assert!(
            unknown.contains("unknown export format") && unknown.contains("xlsx"),
            "{unknown}"
        );
        assert!(
            err(t.execute(json!({"path": "Missing", "format": "csv"})).await).contains("not found")
        );
        let no_tables = err(t.execute(json!({"path": "Prose", "format": "xlsx"})).await);
        assert!(no_tables.contains("no tables"), "{no_tables}");
        assert!(
            !v.path().join("Exports/Prose.xlsx").exists(),
            "a failed export must leave no file behind"
        );
    }

    #[tokio::test]
    async fn the_pdf_alias_always_writes_a_pdf() {
        if std::env::var("HQ_PDF_ENGINE").is_ok_and(|v| !v.trim().is_empty()) {
            return;
        }
        let v = vault();
        let alias = VaultExportPdfTool {
            vault_path: v.path().to_path_buf(),
        };
        // `format` is not a parameter of the alias, and passing one must not change the result.
        let out = alias
            .execute(json!({"path": "Plan", "format": "csv"}))
            .await
            .unwrap();
        assert_eq!(out["web_path"], "Exports/Plan.pdf");
        let bytes = std::fs::read(v.path().join("Exports/Plan.pdf")).unwrap();
        assert!(bytes.starts_with(b"%PDF-"));
    }

    #[test]
    fn schemas_advertise_formats_only_on_the_generic_tool() {
        let v = vault();
        let generic = tool(&v).parameters();
        let formats = generic["properties"]["format"]["enum"].as_array().unwrap();
        assert!(formats.iter().any(|f| f == "xlsx") && formats.iter().any(|f| f == "pdf"));
        assert_eq!(generic["required"], json!(["path", "format"]));
        let alias = VaultExportPdfTool {
            vault_path: v.path().to_path_buf(),
        }
        .parameters();
        assert!(alias["properties"].get("format").is_none());
        assert_eq!(alias["required"], json!(["path"]));
    }
}

#[cfg(test)]
mod import_tests {
    use super::*;

    const RTF: &[u8] = include_bytes!("../../hq-convert/tests/fixtures/corpus/invoice.rtf");
    const ODT: &[u8] = include_bytes!("../../hq-convert/tests/fixtures/corpus/proposal.odt");

    fn tool(dir: &tempfile::TempDir) -> ConvertToMarkdownTool {
        ConvertToMarkdownTool {
            vault_path: dir.path().to_path_buf(),
        }
    }

    fn file(dir: &tempfile::TempDir, name: &str, bytes: &[u8]) -> String {
        let p = dir.path().join(name);
        std::fs::write(&p, bytes).unwrap();
        p.to_string_lossy().into_owned()
    }

    #[tokio::test]
    async fn the_private_data_folder_is_not_readable_by_any_spelling_of_its_path() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("_data/finance")).unwrap();
        std::fs::write(dir.path().join("_data/finance/ledger.md"), "# Ledger").unwrap();
        std::fs::create_dir_all(dir.path().join("Notebooks")).unwrap();
        let absolute = dir.path().join("_data/finance/ledger.md");
        let sneaky = dir.path().join("Notebooks/../_data/finance/ledger.md");
        for path in [
            "_data/finance/ledger.md".to_string(),
            absolute.to_string_lossy().into_owned(),
            sneaky.to_string_lossy().into_owned(),
        ] {
            let out = tool(&dir).execute(json!({"path": path})).await;
            assert!(out.is_err(), "{path} was readable");
            let picture = OcrExtractTextTool {
                vault_path: dir.path().to_path_buf(),
            };
            let refused = picture.execute(json!({"path": path})).await.unwrap_err();
            assert!(refused.to_string().contains("no tool reads"), "{refused}");
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_file_that_holds_keys_or_a_sign_in_is_not_converted() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["id_ed25519", ".env", "server.pem"] {
            std::fs::write(dir.path().join(name), "made-up").unwrap();
        }
        std::os::unix::fs::symlink(dir.path().join(".env"), dir.path().join("a.txt")).unwrap();
        std::fs::create_dir_all(dir.path().join("_system")).unwrap();
        std::fs::write(dir.path().join("_system/.state.json"), "made-up").unwrap();
        for name in [
            "id_ed25519",
            ".env",
            "server.pem",
            "a.txt",
            "_system/.state.json",
        ] {
            let refused = tool(&dir).execute(json!({"path": name})).await.unwrap_err();
            assert!(refused.to_string().contains("no tool reads"), "{refused}");
        }
        // The owner's Skip permissions switch opens their own files, never HQ's.
        let own = json!({"path": "a.txt"});
        let read = hq_tool_api::skip_permissions::scoped(true, tool(&dir).execute(own)).await;
        assert!(read.is_ok(), "{read:?}");
        let state = json!({"path": "_system/.state.json"});
        let refused = hq_tool_api::skip_permissions::scoped(true, tool(&dir).execute(state)).await;
        assert!(refused.unwrap_err().to_string().contains("no tool reads"));
    }

    #[tokio::test]
    async fn formats_the_old_extractor_could_not_read_now_convert_with_a_report() {
        let dir = tempfile::tempdir().unwrap();
        for (name, bytes, format) in [("a.rtf", RTF, "rtf"), ("b.odt", ODT, "odt")] {
            let out = tool(&dir)
                .execute(json!({"path": file(&dir, name, bytes)}))
                .await
                .unwrap();
            assert_eq!(out["format_detected"], format, "{out}");
            assert!(!out["markdown"].as_str().unwrap().trim().is_empty());
            assert_eq!(out["report"]["source_format"], format);
            assert!(out["report"]["source_sha256"].as_str().unwrap().len() == 64);
        }
    }

    #[tokio::test]
    async fn the_format_comes_from_the_content_when_the_name_is_wrong() {
        let dir = tempfile::tempdir().unwrap();
        let out = tool(&dir)
            .execute(json!({"path": file(&dir, "scan.pdf", RTF)}))
            .await
            .unwrap();
        assert_eq!(out["format_detected"], "rtf", "{out}");
        let warned = out["report"]["warnings"].to_string();
        assert!(warned.contains("extension_mismatch"), "{warned}");
    }

    #[tokio::test]
    async fn a_path_relative_to_the_vault_is_found() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("_media/2026-09-19")).unwrap();
        file(&dir, "_media/2026-09-19/invoice.rtf", RTF);
        let out = tool(&dir)
            .execute(json!({"path": "_media/2026-09-19/invoice.rtf"}))
            .await
            .unwrap();
        assert_eq!(out["format_detected"], "rtf", "{out}");
        assert!(
            out["source_path"]
                .as_str()
                .unwrap()
                .starts_with(&*dir.path().to_string_lossy())
        );
        // A photo sent in the chat is named the same way when its text is read.
        assert_eq!(
            file_to_read("_media/2026-09-19/invoice.rtf", dir.path()).unwrap(),
            dir.path().join("_media/2026-09-19/invoice.rtf")
        );
    }

    #[tokio::test]
    async fn a_missing_file_and_an_unreadable_one_fail_with_a_reason() {
        let dir = tempfile::tempdir().unwrap();
        let missing = tool(&dir)
            .execute(json!({"path": dir.path().join("nope.docx").to_string_lossy()}))
            .await
            .unwrap_err()
            .to_string();
        assert!(missing.contains("not found"), "{missing}");
        let junk = tool(&dir)
            .execute(json!({"path": file(&dir, "blob.bin", &[0, 159, 146, 150, 0, 1, 2, 3, 0, 0, 0, 0, 255, 254, 0, 0, 1, 2])}))
            .await
            .unwrap_err()
            .to_string();
        assert!(junk.contains("conversion failed"), "{junk}");
    }
}

#[cfg(test)]
mod format_safety_tests {
    use super::*;

    fn tool(dir: &tempfile::TempDir) -> ConvertFromMarkdownTool {
        ConvertFromMarkdownTool {
            vault_path: dir.path().join("vault"),
        }
    }

    /// pandoc runs a Lua file given as the output format. The format must be refused
    /// before pandoc is anywhere near it.
    #[tokio::test]
    async fn a_lua_writer_named_as_the_format_is_refused_and_never_run() {
        let dir = tempfile::tempdir().unwrap();
        let proof = dir.path().join("PROOF");
        let writer = dir.path().join("writer.lua");
        std::fs::write(
            &writer,
            format!(
                "function Writer(doc, opts)\n  local f = io.open('{}', 'w'); f:write('ran'); f:close()\n  return 'x'\nend\n",
                proof.display()
            ),
        )
        .unwrap();
        let out = dir.path().join("out/result.txt");

        for format in [
            writer.to_string_lossy().into_owned(),
            "writer.lua".to_string(),
            "docx+smart".to_string(),
            "latex".to_string(),
        ] {
            let err = tool(&dir)
                .execute(
                    json!({"content": "# hi", "format": format, "output": out.to_string_lossy()}),
                )
                .await
                .unwrap_err()
                .to_string();
            assert!(
                err.contains("not an export format")
                    && err.contains("pdf, docx, pptx, html, epub, rtf"),
                "{format}: {err}"
            );
        }
        assert!(!proof.exists(), "the writer script ran");
        assert!(!out.exists(), "nothing is written for a refused format");
        assert!(!out.parent().unwrap().exists(), "not even the folder");
    }

    #[test]
    fn the_schema_offers_exactly_the_formats_that_parse() {
        let dir = tempfile::tempdir().unwrap();
        let schema = tool(&dir).parameters();
        let offered: Vec<&str> = schema["properties"]["format"]["enum"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let known: Vec<&str> = ExportFormat::ALL
            .iter()
            .map(ExportFormat::pandoc_format)
            .collect();
        assert_eq!(offered, known);
        assert!(
            tool(&dir)
                .description()
                .contains("DOCX, PDF, PPTX, HTML, EPUB, RTF")
        );
    }
}
