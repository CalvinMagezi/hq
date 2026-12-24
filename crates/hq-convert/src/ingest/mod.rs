//! The import pipeline: any supported file in, Markdown and a report out.
//!
//! `convert_file` looks at what the file is (signature first, name second),
//! picks a reader, and returns the Markdown with a [`ConversionReport`] that
//! says which engine ran and what was kept, flattened or dropped. Readers are
//! native Rust over the file's own XML where the generic extractor loses
//! structure; PDFs and images keep their text-layer and OCR paths.

mod chart;
mod docx;
mod docx_comments;
mod docx_header;
mod html;
pub mod ir;
mod keep;
mod legacy;
mod look;
mod numfmt;
mod odf;
mod ods;
pub mod package;
pub mod page;
mod pdf;
mod pdf_layout;
pub(crate) mod pdf_limits;
pub(crate) mod pdf_text;
mod pptx;
pub mod report;
mod rtf;
mod sheet;
pub mod sheet_formulas;
mod sheet_guard;
pub mod sniff;
#[cfg(test)]
pub(crate) mod testutil;
mod text;
mod xls_guard;
mod xlsx_charts;
mod xlsx_features;
mod xlsx_formats;
mod xml_depth;
mod xmlconv;

use std::path::Path;
use std::sync::Arc;

use sha2::{Digest, Sha256};

pub use docx_header::{HeaderFooter, read_header_footer};
pub use ir::CommentCodec;
pub use look::look_losses;
pub use package::Limits;
pub use report::{ConversionReport, LossKind, Losses, Outcome, Stats, Warning};
pub use sheet_formulas::{
    FormulaCaps, FormulaCell, FormulaReadError, FormulaSheet, ValueKind, read_formulas,
};
pub use sniff::{By, Kind, Sniffed, sniff};
pub use xlsx_charts::{CellRange, SeriesRefs, WorkbookChart, read_charts};
pub use xlsx_features::workbook_losses;
pub use xlsx_formats::number_codes;

use crate::types::ConvertError;

/// What this host can do beyond the built-in readers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct Capabilities {
    /// OCR for scanned PDFs and pictures of text.
    pub ocr: bool,
    /// Old `.doc` and `.ppt` files, through LibreOffice.
    pub legacy_office: bool,
}

/// Probes the host for the optional tools the pipeline can use.
pub fn capabilities() -> Capabilities {
    Capabilities {
        ocr: crate::ocr::OcrEngine::available(),
        legacy_office: legacy::available(),
    }
}

/// A reader for one package format (DOCX, PPTX, ODF).
type Reader = fn(&mut package::Package<'_>) -> Result<ir::Parsed, ConvertError>;

/// Whether a PDF or image with no text layer is read by OCR.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OcrMode {
    Off,
    Auto,
}

#[derive(Debug, Clone)]
pub struct ConvertOptions {
    pub limits: Limits,
    /// Rows kept per sheet; the rest are counted in a warning.
    pub max_sheet_rows: usize,
    /// Output cut-off in characters.
    pub max_output_chars: usize,
    pub ocr: OcrMode,
    /// May an installed LibreOffice open legacy `.doc` and `.ppt` files.
    pub external_office: bool,
    /// Write a picture's place in a Word document as `![alt](hqmedia:word/media/imageN.png)` so a
    /// caller that stores the pictures can link each one where it sat. Off by default: the usual
    /// output is `*[image: alt]*`, with the picture left out.
    pub image_markers: bool,
    /// Carry the comments of a Word document as hqmd `comment` blocks placed after the block they
    /// sit on, each anchored by that block's hash. The codec writes them, since the importer does
    /// not know the note format. `None` by default: a plain import has no use for them, and its
    /// output stays as it was. The report counts what was carried and what had no block to sit on.
    pub word_comments: Option<WordComments>,
}

/// A shared [`CommentCodec`], as `ConvertOptions::word_comments` holds it.
#[derive(Clone)]
pub struct WordComments(pub Arc<dyn CommentCodec>);

impl WordComments {
    pub fn new(codec: impl CommentCodec + 'static) -> Self {
        Self(Arc::new(codec))
    }
}

impl std::fmt::Debug for WordComments {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WordComments(..)")
    }
}

impl Default for ConvertOptions {
    fn default() -> Self {
        Self {
            limits: Limits::default(),
            max_sheet_rows: 1000,
            max_output_chars: 2_000_000,
            ocr: OcrMode::Auto,
            external_office: true,
            image_markers: false,
            word_comments: None,
        }
    }
}

#[derive(Debug)]
pub struct Converted {
    pub markdown: String,
    /// A title the file itself names (document properties or a title block).
    pub title: Option<String>,
    pub report: ConversionReport,
    /// What a saved-items export says about the note; empty for every other format.
    pub saved: SavedMeta,
}

/// The address and labels of an item saved in another app.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SavedMeta {
    pub source_url: Option<String>,
    pub labels: Vec<String>,
}

/// Converts the file at `path`.
pub async fn convert_file(path: &Path, opts: &ConvertOptions) -> Result<Converted, ConvertError> {
    let meta = tokio::fs::metadata(path).await?;
    if !meta.is_file() {
        return Err(ConvertError::InboundFailed(format!(
            "{} is not a file",
            path.display()
        )));
    }
    if meta.len() > opts.limits.max_input_bytes {
        return Err(ConvertError::TooLarge(format!(
            "{} bytes (limit {})",
            meta.len(),
            opts.limits.max_input_bytes
        )));
    }
    let bytes = tokio::fs::read(path).await?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_string();
    convert_bytes(bytes, &ext, Some(path), opts).await
}

/// Converts file content already in memory. `ext` is the file's extension, if
/// it has one; `path` is the original location, used only by readers that need
/// a real file.
pub async fn convert_bytes(
    bytes: Vec<u8>,
    ext: &str,
    path: Option<&Path>,
    opts: &ConvertOptions,
) -> Result<Converted, ConvertError> {
    let _ = path;
    if bytes.len() as u64 > opts.limits.max_input_bytes {
        return Err(ConvertError::TooLarge(format!(
            "{} bytes (limit {})",
            bytes.len(),
            opts.limits.max_input_bytes
        )));
    }
    let bytes = Arc::new(bytes);
    let sniffed = sniff(&bytes, ext);
    if sniffed.encrypted {
        return Err(ConvertError::Encrypted(format!(
            "this {} file needs a password; save an unprotected copy and try again",
            sniffed.kind.label()
        )));
    }

    let mut losses = Losses::default();
    let mut saved = SavedMeta::default();
    let ext = ext.to_ascii_lowercase();
    let ext = ext.as_str();
    let (markdown, title, engine) = match sniffed.kind {
        Kind::Docx => {
            let (markers, comments) = (opts.image_markers, opts.word_comments.is_some());
            let parsed = native(bytes.clone(), opts, move |pkg| {
                docx::read_with(pkg, markers, comments)
            })
            .await?;
            let codec = opts.word_comments.as_ref().map(|c| &*c.0);
            finish_with(parsed, &mut losses, "native:docx".into(), codec)
        }
        Kind::Pptx => {
            let markers = opts.image_markers;
            let parsed = native(bytes.clone(), opts, move |pkg| {
                pptx::read_with(pkg, markers)
            })
            .await?;
            finish(parsed, &mut losses, "native:pptx".into())
        }
        Kind::Odt => {
            let parsed = native(bytes.clone(), opts, odf::read_text).await?;
            finish(parsed, &mut losses, "native:odt".into())
        }
        Kind::Odp => {
            let parsed = native(bytes.clone(), opts, odf::read_presentation).await?;
            finish(parsed, &mut losses, "native:odp".into())
        }
        Kind::Html => {
            let b = bytes.clone();
            let parsed = blocking(move || html::read(&b)).await?;
            finish(parsed, &mut losses, "native:html".into())
        }
        Kind::Xml => {
            let b = bytes.clone();
            let (nodes, rows) = (opts.limits.max_xml_nodes, opts.max_sheet_rows);
            let parsed = blocking(move || xmlconv::read(&b, nodes, rows)).await?;
            finish(parsed, &mut losses, "native:xml".into())
        }
        Kind::Csv | Kind::Tsv => {
            let b = bytes.clone();
            let (tab, rows) = (sniffed.kind == Kind::Tsv, opts.max_sheet_rows);
            let parsed = blocking(move || text::read_delimited(&b, tab, rows)).await?;
            finish(parsed, &mut losses, "native:csv".into())
        }
        Kind::Txt | Kind::Markdown => {
            let b = bytes.clone();
            let parsed = blocking(move || text::read_plain(&b)).await?;
            finish(parsed, &mut losses, "native:text".into())
        }
        Kind::KeepNote => {
            let b = bytes.clone();
            let note = blocking(move || keep::read(&b)).await?;
            saved = note.saved;
            finish(note.parsed, &mut losses, "native:keep".into())
        }
        Kind::Rtf => {
            let b = bytes.clone();
            let parsed = blocking(move || rtf::read(&b)).await?;
            finish(parsed, &mut losses, "native:rtf".into())
        }
        Kind::Xlsx | Kind::Xls | Kind::Ods => {
            // An old .xls has no format table to read here, so LibreOffice re-saves it as .xlsx
            // when it can; without it the numbers are shown as stored, and the report says so.
            let mut source = (bytes.clone(), sniffed.kind, false);
            if sniffed.kind == Kind::Xls && opts.external_office && legacy::available() {
                match legacy::upgrade(&bytes, Kind::Xls).await {
                    Ok((modern, kind)) => {
                        losses.note(
                            LossKind::LegacyConverted,
                            "old xls format opened through LibreOffice",
                        );
                        source = (Arc::new(modern), kind, true);
                    }
                    Err(e) => tracing::debug!("LibreOffice could not re-save the .xls: {e}"),
                }
            }
            let (data, kind, via_office) = source;
            let (rows, limits) = (opts.max_sheet_rows, opts.limits.clone());
            let parsed = blocking(move || sheet::read(&data, kind, rows, &limits)).await?;
            let engine = match (via_office, kind) {
                (true, _) => format!("libreoffice+calamine:{}", kind.label()),
                (false, Kind::Ods) => "native:ods".to_string(),
                (false, k) => format!("calamine:{}", k.label()),
            };
            finish(parsed, &mut losses, engine)
        }
        Kind::Pdf => {
            let source = bytes.clone();
            let read = tokio::time::timeout(PDF_TIMEOUT, blocking(move || pdf_text::read(&source)));
            let read = read.await.unwrap_or_else(|_| {
                Err(ConvertError::InboundFailed(
                    "this PDF took too long to read".into(),
                ))
            });
            let text = match read {
                Ok(parsed) => Ok(finish(parsed, &mut losses, "native:pdf".to_string())),
                Err(e @ ConvertError::Encrypted(_)) => return Err(e),
                Err(e) => Err(e),
            };
            match text {
                Ok(text) if text.0.trim().chars().count() >= pdf::MIN_TEXT_CHARS => {
                    if !text.0.contains("| --- |") && looks_tabular(&text.0) {
                        losses.note(
                            LossKind::LayoutNotPreserved,
                            "PDF text carries no table layout; rows and columns may be merged, so check amounts against the original",
                        );
                    }
                    text
                }
                _ if opts.ocr == OcrMode::Auto => {
                    let dir = tempfile::tempdir().map_err(ConvertError::Io)?;
                    let file = dir.path().join("input.pdf");
                    tokio::fs::write(&file, bytes.as_slice()).await?;
                    let parsed = pdf::ocr_pdf(&file).await?;
                    finish(parsed, &mut losses, "ocr:tesseract".to_string())
                }
                Ok(_) => {
                    return Err(ConvertError::InboundFailed(
                        "this PDF has almost no text and OCR is off".into(),
                    ));
                }
                Err(e) => return Err(e),
            }
        }
        Kind::Image => {
            if opts.ocr == OcrMode::Off {
                return Err(ConvertError::UnsupportedFormat("image (OCR is off)".into()));
            }
            let dir = tempfile::tempdir().map_err(ConvertError::Io)?;
            let ext = if ext.is_empty() { "png" } else { ext };
            let file = dir.path().join(format!("input.{ext}"));
            tokio::fs::write(&file, bytes.as_slice()).await?;
            let parsed = pdf::ocr_image(&file).await?;
            finish(parsed, &mut losses, "ocr:tesseract".to_string())
        }
        Kind::Doc | Kind::Ppt => {
            if !opts.external_office || !legacy::available() {
                return Err(legacy::unavailable(sniffed.kind));
            }
            let (modern, kind) = legacy::upgrade(&bytes, sniffed.kind).await?;
            losses.note(
                LossKind::LegacyConverted,
                format!(
                    "old {} format opened through LibreOffice",
                    sniffed.kind.label()
                ),
            );
            let modern = Arc::new(modern);
            let (read, name): (Reader, &str) = match kind {
                Kind::Pptx => (pptx::read, "libreoffice+native:pptx"),
                _ => (docx::read, "libreoffice+native:docx"),
            };
            let parsed = native(modern, opts, read).await?;
            finish(parsed, &mut losses, name.to_string())
        }
        other => {
            return Err(ConvertError::UnsupportedFormat(other.label().to_string()));
        }
    };

    let mut warnings = losses.into_warnings();
    let mut markdown = markdown;
    if markdown.chars().count() > opts.max_output_chars {
        let cut: String = markdown.chars().take(opts.max_output_chars).collect();
        let at = cut.rfind("\n\n").unwrap_or(cut.len());
        markdown = format!("{}\n", cut[..at].trim_end());
        warnings.push(Warning {
            kind: LossKind::Truncated,
            detail: format!("output cut at {} characters", opts.max_output_chars),
        });
    }
    if markdown.trim().is_empty() {
        return Err(ConvertError::InboundFailed(
            "no text found in this file".to_string(),
        ));
    }
    if let Some(says) = sniffed.name_says {
        warnings.push(Warning {
            kind: LossKind::ExtensionMismatch,
            detail: format!(
                "the file name says {} but the content is {}",
                says.label(),
                sniffed.kind.label()
            ),
        });
    }
    let outcome = if warnings.iter().any(|w| w.kind.is_loss()) {
        Outcome::Degraded
    } else {
        Outcome::Ok
    };
    let report = ConversionReport {
        source_format: sniffed.kind.label().to_string(),
        detected_by: sniffed.by.label().to_string(),
        engine,
        outcome,
        warnings,
        stats: Stats::of(&markdown),
        source_bytes: bytes.len() as u64,
        source_sha256: format!("{:x}", Sha256::digest(bytes.as_slice())),
    };
    Ok(Converted {
        markdown,
        title,
        report,
        saved,
    })
}

/// Longest a PDF may take to read. A few kilobytes can ask for the same drawing a billion times.
const PDF_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

/// Stack for a reader. Readers call themselves for each level of nesting, and one held to
/// `xml_depth::MAX_DEPTH` levels can still need more than the 2 MB a pool thread has. Only what
/// is used takes memory.
const READER_STACK: usize = 32 * 1024 * 1024;

/// Runs a reader on a thread of its own with [`READER_STACK`]. A file that trips a parser (a panic)
/// is an error for that file, not the end of HQ.
fn with_room<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, ConvertError> + Send + 'static,
) -> Result<T, ConvertError> {
    std::thread::Builder::new()
        .name("hq-convert".into())
        .stack_size(READER_STACK)
        .spawn(|| hq_panics::guarded(f))?
        .join()
        .unwrap_or_else(|_| Err(ConvertError::Other("reader stopped".into())))
}

/// Runs a synchronous reader on the blocking pool.
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, ConvertError> + Send + 'static,
) -> Result<T, ConvertError> {
    tokio::task::spawn_blocking(move || with_room(f))
        .await
        .map_err(|e| ConvertError::Other(format!("reader stopped: {e}")))?
}

/// Runs a native reader on the blocking pool; they are CPU-bound and synchronous.
async fn native(
    bytes: Arc<Vec<u8>>,
    opts: &ConvertOptions,
    read: impl FnOnce(&mut package::Package<'_>) -> Result<ir::Parsed, ConvertError> + Send + 'static,
) -> Result<ir::Parsed, ConvertError> {
    let limits = opts.limits.clone();
    blocking(move || {
        let mut pkg = package::Package::open(&bytes, &limits)?;
        read(&mut pkg)
    })
    .await
}

/// A PDF whose text is mostly short lines carrying several numbers is probably a table.
fn looks_tabular(md: &str) -> bool {
    let numeric_lines = md
        .lines()
        .filter(|l| {
            l.split_whitespace()
                .filter(|w| {
                    w.chars().any(|c| c.is_ascii_digit())
                        && w.chars()
                            .all(|c| c.is_ascii_digit() || ",.-/:%()".contains(c))
                })
                .count()
                >= 3
        })
        .count();
    numeric_lines >= 6
}

fn finish(
    parsed: ir::Parsed,
    losses: &mut Losses,
    engine: String,
) -> (String, Option<String>, String) {
    finish_with(parsed, losses, engine, None)
}

/// [`finish`], writing Word comments through `codec` (only the Word reader makes any).
fn finish_with(
    parsed: ir::Parsed,
    losses: &mut Losses,
    engine: String,
    codec: Option<&dyn CommentCodec>,
) -> (String, Option<String>, String) {
    losses.merge(parsed.losses);
    let (markdown, orphaned) = ir::render_checked(parsed.blocks, codec);
    if orphaned > 0 {
        losses.note(
            LossKind::CommentsUnanchored,
            format!("{orphaned} comment block(s) point at a block the written note does not hold"),
        );
    }
    (markdown, parsed.title, engine)
}
