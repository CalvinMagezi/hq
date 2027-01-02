//! Making an office note from structured content, and rendering a note as an office file.
//!
//! `create_note` writes a native hqmd note (the truth). `export_note` renders it as `.xlsx`,
//! `.csv`, `.docx` or `.pptx` at a path the caller picked inside the vault; the file is a render
//! that can always be made again from the note.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use hq_suite_calc::{Value, Workbook};
use hq_suite_md::{
    BlockType, ColType, Document, Grid, Severity, TypedBlock, frontmatter, has_errors, validate,
};
use hq_suite_store::{SuitePaths, fsx};
use hq_suite_xlsx::{SheetSpec, XlsxStyle};
use serde::Deserialize;

use crate::docs;
use crate::shrink::vault_relative;

/// Cells one `office_create` call may write, so a runaway model cannot fill the vault.
const MAX_CREATE_CELLS: usize = 20_000;
/// What `brand` says to make a note's files plain again.
pub const NO_BRAND: &str = "none";
/// The folder a note goes in when the caller names none.
const DEFAULT_FOLDER: &str = "Notebooks/Office";

#[derive(Debug, Clone, Deserialize)]
pub struct ColumnInput {
    pub name: String,
    /// `text`, `int`, `num`, `bool`, `date`, `pct` or a three-letter currency code. Default `text`.
    #[serde(rename = "type", default)]
    pub ty: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SheetInput {
    #[serde(default)]
    pub name: Option<String>,
    pub columns: Vec<ColumnInput>,
    /// Rows of cells. A string starting with `=` is a formula.
    pub rows: Vec<Vec<serde_json::Value>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Sheet,
    Doc,
    Slides,
}

impl Kind {
    pub fn parse(s: &str) -> Result<Kind> {
        match s {
            "sheet" => Ok(Kind::Sheet),
            "doc" => Ok(Kind::Doc),
            "slides" => Ok(Kind::Slides),
            other => bail!("kind must be sheet, doc or slides, not `{other}`"),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Kind::Sheet => "sheet",
            Kind::Doc => "doc",
            Kind::Slides => "slides",
        }
    }
}

fn cell_text(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::Null => String::new(),
        serde_json::Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// A file-system safe name for a title.
pub(crate) fn stem_of(title: &str) -> String {
    let s: String = title
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || " -_()".contains(c) {
                c
            } else {
                '-'
            }
        })
        .collect();
    let s = s.trim_matches(|c: char| c == '-' || c == ' ');
    if s.is_empty() {
        "Untitled".into()
    } else {
        s.chars().take(80).collect()
    }
}

pub(crate) fn yaml_quoted(s: &str) -> String {
    format!(
        "\"{}\"",
        s.replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace(['\n', '\r'], " ")
    )
}

/// The type of a column that names none: numbers when every cell given is a number or a formula
/// beside one, words otherwise. Left as words, a column of numbers would add up to 0 in Excel.
fn type_from_cells(input: &SheetInput, column: usize) -> &'static str {
    let mut numbers = false;
    for cell in input.rows.iter().filter_map(|row| row.get(column)) {
        match cell {
            serde_json::Value::Number(_) => numbers = true,
            serde_json::Value::Null => {}
            serde_json::Value::String(s) if s.trim().is_empty() || s.trim().starts_with('=') => {}
            _ => return "text",
        }
    }
    if numbers { "num" } else { "text" }
}

/// Uneven rows named in one refusal.
const FAULTS_SHOWN: usize = 8;

fn sheet_block(input: &SheetInput, index: usize) -> Result<String> {
    let name = input
        .name
        .clone()
        .unwrap_or_else(|| format!("Sheet{}", index + 1));
    let types: Vec<String> = input
        .columns
        .iter()
        .enumerate()
        .map(|(i, c)| match &c.ty {
            Some(ty) => ty.to_lowercase(),
            None => type_from_cells(input, i).into(),
        })
        .collect();
    // Every fault at once, so a long sheet is put right in one go.
    let mut faults = Vec::new();
    for (t, c) in types.iter().zip(&input.columns) {
        if ColType::parse(t).is_none() {
            faults.push(format!(
                "column type `{t}` (column \"{}\") is not one of text, int, num, bool, date, pct or a three-letter currency code",
                c.name
            ));
        }
    }
    let mut seen = std::collections::BTreeSet::new();
    for c in &input.columns {
        if !seen.insert(c.name.trim()) {
            faults.push(format!(
                "two columns are called \"{}\": give each its own name",
                c.name.trim()
            ));
        }
    }
    let width = input.columns.len();
    let uneven: Vec<String> = input
        .rows
        .iter()
        .enumerate()
        .filter(|(_, row)| row.len() != width)
        .map(|(i, row)| format!("row {} has {}", i + 1, row.len()))
        .collect();
    if !uneven.is_empty() {
        let more = uneven.len().saturating_sub(FAULTS_SHOWN);
        let shown = uneven[..uneven.len().min(FAULTS_SHOWN)].join(", ");
        let more = if more > 0 {
            format!(" and {more} more like it")
        } else {
            String::new()
        };
        faults.push(format!(
            "every row needs {width} cells, one for each column, with null for a blank one: {shown}{more}"
        ));
    }
    if !faults.is_empty() {
        bail!("sheet \"{name}\": {}", faults.join("; "));
    }
    let rows = input
        .rows
        .iter()
        .map(|row| row.iter().map(cell_text).collect::<Vec<_>>())
        .collect();
    let grid = Grid {
        header: input.columns.iter().map(|c| c.name.clone()).collect(),
        rows,
    };
    let types_joined = types.join(",");
    let block = TypedBlock::new(
        BlockType::Sheet,
        &[("name", name.as_str()), ("types", types_joined.as_str())],
        &grid.render("\n"),
    );
    Ok(block.render("\n"))
}

/// How a made note should look beyond the house default: a brand colour for every file made from
/// it, a table of contents and a page header for the Word file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NoteStyle {
    /// A colour like `#0B6E4F` (or `0B6E4F`).
    pub accent: Option<String>,
    /// The brand whose kit the files use: a slug `hq_convert::brand` finds in the vault. `none`
    /// takes a brand off the note.
    pub brand: Option<String>,
    pub toc: bool,
    pub header: Option<String>,
    /// A cover page for the Word and PDF files: the lines under the title, separated by `|`. An
    /// empty string is a cover with the title alone.
    pub cover: Option<String>,
    /// A letter or a one-pager. `None` is an ordinary document.
    pub layout: Option<hq_suite_md::meta::PageLayout>,
}

/// Refuses a style that could not be used (a bad colour, a brand with no kit that can be read)
/// with a sentence, so the model can try again. Returns the colour as six hex digits.
pub fn check_style(vault: &Path, style: &NoteStyle) -> Result<Option<String>> {
    if let Some(slug) = style.brand.as_deref().filter(|s| *s != NO_BRAND) {
        hq_convert::brand::load_brand_kit(vault, slug)?;
    }
    style
        .accent
        .as_ref()
        .map(|raw| {
            hq_export::hex6(raw)
                .with_context(|| format!("`accent` must be a colour like #0B6E4F, not `{raw}`"))
        })
        .transpose()
}

/// Writes `style` into the note's frontmatter (`suite_accent`, `suite_brand`, `suite_toc`,
/// `suite_header`, `suite_cover`, `suite_layout`), after [`check_style`].
pub fn style_note(vault: &Path, note_rel: &str, style: &NoteStyle) -> Result<()> {
    use hq_suite_md::frontmatter::{Scalar, set};
    use hq_suite_md::meta::{KEY_BRAND, KEY_LAYOUT};
    let accent = check_style(vault, style)?;
    let paths = SuitePaths::new(vault);
    let target = paths.resolve(note_rel)?;
    let text =
        std::fs::read_to_string(&target).with_context(|| format!("{note_rel} cannot be read"))?;
    let doc = Document::parse(&text);
    let mut front = doc.frontmatter().to_string();
    let eol = if front.contains("\r\n") { "\r\n" } else { "\n" };
    let fail = |e: hq_suite_md::frontmatter::FrontmatterError| anyhow::anyhow!("{e:?}");
    if let Some(hex) = accent {
        front = set(&front, "suite_accent", &Scalar::Str(format!("#{hex}")), eol).map_err(fail)?;
    }
    if let Some(slug) = &style.brand {
        front = if slug == NO_BRAND {
            hq_suite_md::frontmatter::remove(&front, KEY_BRAND).map_err(fail)?
        } else {
            set(&front, KEY_BRAND, &Scalar::Str(slug.clone()), eol).map_err(fail)?
        };
    }
    if style.toc {
        front = set(&front, "suite_toc", &Scalar::Bool(true), eol).map_err(fail)?;
    }
    if let Some(h) = style
        .header
        .as_deref()
        .map(str::trim)
        .filter(|h| !h.is_empty())
    {
        front = set(
            &front,
            "suite_header",
            &Scalar::Str(h.chars().take(200).collect()),
            eol,
        )
        .map_err(fail)?;
    }
    if let Some(cover) = &style.cover {
        let cover: String = cover
            .chars()
            .filter(|c| !c.is_control())
            .take(400)
            .collect();
        let value = if cover.trim().is_empty() {
            Scalar::Bool(true)
        } else {
            Scalar::Str(cover.trim().to_string())
        };
        front = set(&front, "suite_cover", &value, eol).map_err(fail)?;
    }
    if let Some(layout) = style.layout {
        let value = Scalar::Str(layout.as_str().to_string());
        front = set(&front, KEY_LAYOUT, &value, eol).map_err(fail)?;
    }
    let body = text.strip_prefix(doc.frontmatter()).unwrap_or(&text);
    fsx::atomic_write(&target, format!("{front}{body}").as_bytes())?;
    Ok(())
}

/// Writes a native note and returns its vault-relative path. Never replaces a note.
pub fn create_note(
    vault: &Path,
    kind: Kind,
    title: &str,
    folder: Option<&str>,
    markdown: Option<&str>,
    sheets: &[SheetInput],
) -> Result<String> {
    let title = title.trim();
    if title.is_empty() {
        bail!("a title is needed");
    }
    let body = match kind {
        Kind::Sheet => {
            if sheets.is_empty() {
                bail!("a sheet note needs `sheets`: columns and rows");
            }
            let cells: usize = sheets
                .iter()
                .map(|s| s.columns.len() * (s.rows.len() + 1))
                .sum();
            if cells > MAX_CREATE_CELLS {
                bail!("{cells} cells is more than one call may write ({MAX_CREATE_CELLS})");
            }
            let blocks: Result<Vec<String>> = sheets
                .iter()
                .enumerate()
                .map(|(i, s)| sheet_block(s, i))
                .collect();
            format!("# {title}\n\n{}\n", blocks?.join("\n\n"))
        }
        Kind::Doc | Kind::Slides => {
            let text = markdown.map(str::trim).filter(|m| !m.is_empty());
            let text = text.context("`content` (Markdown) is needed for a document or deck")?;
            if text.starts_with("# ") {
                format!("{text}\n")
            } else {
                format!("# {title}\n\n{text}\n")
            }
        }
    };
    write_note(vault, kind.name(), title, folder, &body)
}

/// Writes a note of `suite_kind` `kind` (`sheet`, `doc`, `slides` or `dashboard`) whose text after the
/// frontmatter is `body`, checks that it is valid hqmd, and never replaces a note.
pub(crate) fn write_note(
    vault: &Path,
    kind: &str,
    title: &str,
    folder: Option<&str>,
    body: &str,
) -> Result<String> {
    let note = format!(
        "---\ntitle: {}\nsuite_kind: {kind}\nsuite_fidelity: native\n---\n\n{body}",
        yaml_quoted(title),
    );
    let doc = Document::parse(&note);
    let problems = validate(&doc);
    if has_errors(&problems) {
        let first = problems.iter().find(|d| d.severity == Severity::Error);
        bail!(
            "the note would not be valid hqmd: {}",
            first.map_or("unknown", |d| d.message.as_str())
        );
    }
    let dir = folder.unwrap_or(DEFAULT_FOLDER).trim_matches('/');
    let paths = SuitePaths::new(vault);
    let stem = stem_of(title);
    let rel = (1..)
        .map(|n| match n {
            1 => format!("{dir}/{stem}.md"),
            n => format!("{dir}/{stem} {n}.md"),
        })
        .find(|r| paths.resolve(r).is_ok_and(|p| !p.exists()))
        .context("no free note name")?;
    let target = paths.resolve(&rel)?;
    fsx::atomic_write(&target, note.as_bytes())?;
    Ok(rel)
}

/// What an export made, in the words a person reads.
#[derive(Debug)]
pub struct Exported {
    pub fidelity: String,
    /// Faults a person would see in the file at once, found from the note (see `quality`). Empty
    /// when the file looks finished.
    pub warnings: Vec<String>,
}

fn sheets_of(text: &str) -> Result<Vec<SheetSpec>> {
    let doc = Document::parse(text);
    let mut out = Vec::new();
    for (_, parsed) in doc.typed_blocks() {
        let Ok(block) = parsed else { continue };
        if block.ty != BlockType::Sheet {
            continue;
        }
        if block.info.get("data").is_some() {
            bail!("a sheet that keeps its rows in a sidecar cannot be exported yet");
        }
        let grid = Grid::parse(&block.body).map_err(|e| anyhow::anyhow!("{e}"))?;
        let types = block
            .info
            .get("types")
            .map(|t| hq_suite_md::sheet::parse_types(t).unwrap_or_default())
            .unwrap_or_default();
        // `head="3"` says the table's first three rows are headings (a title above the column
        // names); the first of them is the block's own header.
        let heading_rows = block
            .info
            .get("head")
            .and_then(|h| h.trim().parse::<usize>().ok())
            .map_or(0, |h| h.saturating_sub(1));
        out.push(SheetSpec {
            heading_rows,
            name: crate::sheets::sheet_name(&block, out.len()),
            header: grid.header,
            types,
            rows: grid.rows,
        });
    }
    if out.is_empty() {
        bail!("the note has no sheet block, so there is nothing to put in a spreadsheet");
    }
    Ok(out)
}

fn csv_cell(s: &str) -> String {
    // A text that a spreadsheet program would run as a formula is kept as text. A phone number
    // (`+256 772 000 001`) is no formula, and an apostrophe in front would spoil it for whatever
    // reads the file.
    let phone = s
        .strip_prefix('+')
        .is_some_and(|d| !d.is_empty() && d.chars().all(|c| c.is_ascii_digit() || c == ' '));
    let formula = s.starts_with(['=', '+', '@'])
        || (s.starts_with('-')
            && s[1..].starts_with(|c: char| c.is_alphanumeric() || c == '(')
            && s.parse::<f64>().is_err());
    let guarded = if formula && !phone {
        format!("'{s}")
    } else {
        s.to_string()
    };
    if guarded.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", guarded.replace('"', "\"\""))
    } else {
        guarded
    }
}

/// The first sheet's cells, formulas replaced by what they calculate.
fn csv_of(spec: &SheetSpec) -> String {
    let mut book = Workbook::new();
    let si = book.add_sheet("s").unwrap_or(0);
    for (r, row) in spec.rows.iter().enumerate() {
        for (c, text) in row.iter().enumerate() {
            if !text.trim().is_empty() {
                let at = (c as u32, r as u32 + 1);
                let ty = spec.types.get(c).filter(|_| r >= spec.heading_rows);
                crate::sheets::set_typed(&mut book, si, at, text, ty);
            }
        }
    }
    let mut lines = vec![
        spec.header
            .iter()
            .map(|h| csv_cell(h))
            .collect::<Vec<_>>()
            .join(","),
    ];
    for (r, row) in spec.rows.iter().enumerate() {
        let cells: Vec<String> = (0..row.len())
            .map(|c| match book.get(si, c as u32, r as u32 + 1) {
                // A phone or account number is written as it was typed, never as an amount.
                _ if crate::sheets::is_code(&row[c]) => csv_cell(row[c].trim()),
                Value::Empty => String::new(),
                v => csv_cell(&v.to_string()),
            })
            .collect();
        lines.push(cells.join(","));
    }
    lines.join("\n") + "\n"
}

/// The note's sheet blocks as an `.xlsx` or a `.csv`, in memory, with the one-line statement of what
/// was kept. `None` when the note has no sheet block (the caller falls back to its tables).
pub fn sheet_bytes(vault: &Path, text: &str, format: &str) -> Option<Result<(Vec<u8>, String)>> {
    let specs = sheets_of(text).ok()?;
    Some(match format {
        "xlsx" => xlsx_with_charts(vault, text, "", &specs).map(|(b, line, _)| (b, line)),
        "csv" => Ok((csv_of(&specs[0]).into_bytes(), csv_fidelity(specs.len()))),
        other => Err(anyhow::anyhow!("`{other}` is not a sheet format")),
    })
}

/// The workbook with the note's plain `plot` blocks as native charts. A plot that filters or groups
/// has no range behind it and is left out, and the statement says how many.
fn xlsx_with_charts(
    vault: &Path,
    text: &str,
    note: &str,
    specs: &[SheetSpec],
) -> Result<(Vec<u8>, String, Vec<String>)> {
    let native = crate::charts::native_charts(text, note);
    let brand = hq_export::BrandLook::of_note(vault, text)?;
    let style = xlsx_style(text, brand.as_deref());
    let (bytes, report) = hq_suite_xlsx::write_xlsx_dated(
        specs,
        &native.charts,
        &style,
        Some(crate::sheets::unix_days_now()),
    )?;
    let mut line = report.fidelity_line();
    if native.left_out > 0 {
        line.push_str(&format!(
            " {} chart{} that filter or group rows {} not included.",
            native.left_out,
            if native.left_out == 1 { "" } else { "s" },
            if native.left_out == 1 { "is" } else { "are" },
        ));
    }
    Ok((bytes, line, report.warnings))
}

/// The note's own colour (`suite_accent`) for the workbook's header and total rows, else its
/// brand's, else the house blue. A workbook keeps the house font: its columns are sized for it.
fn xlsx_style(text: &str, brand: Option<&hq_export::BrandLook>) -> XlsxStyle {
    let doc = Document::parse(text);
    let (meta, _) = hq_suite_md::SuiteMeta::read(doc.frontmatter());
    match meta.accent {
        Some(accent) => {
            let tint = hq_export::tint(&accent, 0.9);
            XlsxStyle::new(&accent, &tint)
        }
        None => brand.map_or_else(XlsxStyle::default, |b| XlsxStyle::new(&b.strong, &b.band)),
    }
}

fn csv_fidelity(sheets: usize) -> String {
    let more = if sheets > 1 {
        " Only the first sheet is included."
    } else {
        ""
    };
    format!("Values only: formulas are saved as their results and formats as plain text.{more}")
}

/// Renders the note at `note_rel` as `format` (`xlsx`, `csv`, `docx` or `pptx`) at `out`, a path
/// inside the vault that does not exist yet.
pub fn export_note(vault: &Path, note_rel: &str, format: &str, out: &Path) -> Result<Exported> {
    let paths = SuitePaths::new(vault);
    let note: PathBuf = paths.resolve(note_rel)?;
    if !note_rel.ends_with(".md") {
        bail!("{note_rel} is not a note (a .md file)");
    }
    let text =
        std::fs::read_to_string(&note).with_context(|| format!("{note_rel} cannot be read"))?;
    match format {
        "xlsx" => {
            let (bytes, fidelity, mut warnings) =
                xlsx_with_charts(vault, &text, note_rel, &sheets_of(&text)?)?;
            warnings.extend(crate::quality::accent(&text));
            fsx::atomic_write(out, &bytes)?;
            Ok(Exported { fidelity, warnings })
        }
        "csv" => {
            let specs = sheets_of(&text)?;
            fsx::atomic_write(out, csv_of(&specs[0]).as_bytes())?;
            let more = if specs.len() > 1 {
                " Only the first sheet is included."
            } else {
                ""
            };
            Ok(Exported {
                fidelity: format!(
                    "Values only: formulas are saved as their results and formats as plain text.{more}"
                ),
                warnings: Vec::new(),
            })
        }
        "docx" => {
            let rel = vault_relative(vault, &note)?;
            docs::render(vault, &vault.join(rel), Some(out))?;
            let brand = hq_export::BrandLook::of_note(vault, &text)?;
            let mut warnings =
                crate::quality::doc(&note_title(&text).unwrap_or_default(), docs::body_of(&text));
            warnings.extend(crate::quality::placeholders(&text));
            warnings.extend(crate::quality::diagrams(&text));
            warnings.extend(crate::quality::accent(&text));
            warnings.extend(brand.iter().flat_map(|b| b.gaps(false)));
            let mut line = String::from(
                "Headings, text, tables, pictures and charts were kept. Sheets appear as tables of their calculated values.",
            );
            line.push_str(&font_line(brand.as_deref()));
            Ok(Exported {
                fidelity: line,
                warnings,
            })
        }
        "pptx" => {
            let made = docs::render_slides(vault, &note, Some(out))?;
            let mut line = format!(
                "{} after the title.",
                crate::edit_plan::plural(made.cards, "slide", "slides")
            );
            if made.pictures_left_out > 0 {
                line.push_str(&format!(
                    " {} could not be placed.",
                    crate::edit_plan::plural(made.pictures_left_out, "picture", "pictures")
                ));
            }
            let brand = hq_export::BrandLook::of_note(vault, &text)?;
            line.push_str(&font_line(brand.as_deref()));
            let mut warnings = made.warnings;
            warnings.extend(brand.iter().flat_map(|b| b.gaps(false)));
            warnings.extend(crate::quality::placeholders(&text));
            warnings.extend(crate::quality::diagrams(&text));
            warnings.extend(crate::quality::accent(&text));
            Ok(Exported {
                fidelity: line,
                warnings,
            })
        }
        other => bail!("format must be xlsx, csv, docx or pptx here, not `{other}`"),
    }
}

/// Word and PowerPoint files name their font and do not carry it.
fn font_line(brand: Option<&hq_export::BrandLook>) -> String {
    brand
        .and_then(|b| b.font.as_ref())
        .map(|f| {
            format!(" Set in {f}: a computer without that font shows a different one, and the PDF always looks right.")
        })
        .unwrap_or_default()
}

/// What exporting the sheet note's text as a workbook would warn about (a number column holding
/// text, a formula the file would show as an error), without writing the file.
pub fn sheet_warnings(vault: &Path, text: &str, note_rel: &str) -> Result<Vec<String>> {
    let (_, _, warnings) = xlsx_with_charts(vault, text, note_rel, &sheets_of(text)?)?;
    Ok(warnings)
}

/// The title of a note, from its frontmatter.
pub fn note_title(text: &str) -> Option<String> {
    frontmatter::get(Document::parse(text).frontmatter(), "title")
}

#[cfg(test)]
mod style_tests {
    use super::*;

    #[test]
    fn a_csv_cell_that_would_run_is_text_and_a_phone_number_is_left_alone() {
        assert_eq!(csv_cell("+256 772 000001"), "+256 772 000001");
        assert_eq!(csv_cell("+cmd|x"), "'+cmd|x");
        assert_eq!(csv_cell("=1+1"), "'=1+1");
        assert_eq!(csv_cell("-2+3+cmd"), "'-2+3+cmd");
        assert_eq!(csv_cell("-4200"), "-4200");
        assert_eq!(csv_cell("- none"), "- none");
        assert_eq!(csv_cell("-"), "-");
    }

    #[test]
    fn a_word_file_shows_a_sheet_as_values_and_a_vault_link_as_words() {
        let v = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(v.path().join("Notebooks")).unwrap();
        let note = "---\ntitle: Visit\nsuite_kind: doc\n---\n# Visit\n\nSee [[Projects/Kitende]].\n\n```sheet name=S types=\"text,ugx\"\n| item | cost |\n|---|---|\n| Sand | 1200 |\n| Total | =SUM(B2:B2) |\n```\n";
        std::fs::write(v.path().join("Notebooks/v.md"), note).unwrap();
        let out = v.path().join("Notebooks/v.docx");
        export_note(v.path(), "Notebooks/v.md", "docx", &out).unwrap();
        let mut zip = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
        let mut xml = String::new();
        std::io::Read::read_to_string(&mut zip.by_name("word/document.xml").unwrap(), &mut xml)
            .unwrap();
        assert!(xml.contains("See Kitende."), "{xml}");
        assert!(
            xml.contains("UGX\u{a0}1,200") && !xml.contains("=SUM"),
            "{xml}"
        );
    }

    #[test]
    fn a_brand_colour_toc_and_header_are_written_to_the_frontmatter_and_a_bad_colour_is_refused() {
        let v = tempfile::tempdir().unwrap();
        let rel = write_note(v.path(), "doc", "Report", None, "# Report\n\nHello.\n").unwrap();
        let style = NoteStyle {
            accent: Some("0b6e4f".into()),
            brand: None,
            toc: true,
            header: Some("Draft".into()),
            cover: Some("Prepared for X | 2026".into()),
            layout: Some(hq_suite_md::meta::PageLayout::Letter),
        };
        style_note(v.path(), &rel, &style).unwrap();
        let text = std::fs::read_to_string(v.path().join(&rel)).unwrap();
        assert!(text.contains("suite_accent: \"#0B6E4F\""), "{text}");
        assert!(text.contains("suite_toc: true") && text.contains("suite_header: \"Draft\""));
        assert!(text.contains("suite_layout: letter"), "{text}");
        assert!(
            text.contains("suite_cover: \"Prepared for X | 2026\""),
            "{text}"
        );
        assert!(
            text.contains("suite_kind: doc") && text.ends_with("Hello.\n"),
            "{text}"
        );
        let bad = NoteStyle {
            accent: Some("green".into()),
            ..NoteStyle::default()
        };
        let err = style_note(v.path(), &rel, &bad).unwrap_err().to_string();
        assert!(err.contains("#0B6E4F"), "{err}");
    }

    #[test]
    fn every_fault_in_a_sheet_is_named_in_one_refusal() {
        let input: SheetInput = serde_json::from_value(serde_json::json!({
            "name": "Stock",
            "columns": [{"name": "Item"}, {"name": "Item"}, {"name": "Qty", "type": "percent"}],
            "rows": [["a", "b", 1], ["c"], ["d", "e", 2, "f"]]
        }))
        .unwrap();
        let e = sheet_block(&input, 0).unwrap_err().to_string();
        for part in [
            "sheet \"Stock\"",
            "`percent` (column \"Qty\")",
            "two columns are called \"Item\"",
            "row 2 has 1, row 3 has 4",
        ] {
            assert!(e.contains(part), "{part}: {e}");
        }
    }

    #[test]
    fn a_column_of_numbers_with_no_type_is_a_column_of_numbers() {
        let input: SheetInput = serde_json::from_value(serde_json::json!({
            "columns": [{"name": "Item"}, {"name": "Qty"}, {"name": "Twice"}, {"name": "Code"}],
            "rows": [["a", 2, "=B2*2", "007"], ["b", 3.5, "=B3*2", null], ["Total", "=SUM(B2:B3)", null, null]]
        }))
        .unwrap();
        let block = sheet_block(&input, 0).unwrap();
        assert!(block.contains("types=\"text,num,text,text\""), "{block}");
    }
}
