//! `office_open`: take an Excel, Word or PowerPoint file HQ did not make and turn it into a note
//! the agent can change with `office_edit` and send back out with `office_export`.
//!
//! Until now a file that came from somewhere else (an upload, a mail attachment, a file a
//! colleague sent) could only be read as text with `vault_import`, which keeps no formula, or be
//! rebuilt by hand from that text. This opens it as a native note instead: a workbook keeps every
//! formula the engine can calculate (`hq-suite-adapter::import`), a Word file keeps its headings,
//! lists, tables, bold and italic, and a deck keeps its cards and speaker notes. What the note
//! cannot hold (pictures, charts, hidden tabs, formulas the engine does not know) is said in
//! `warnings`, so the agent tells the owner before the file goes back out. The original is never
//! changed.
//!
//! A workbook, document or deck can also be changed where it is (`look`, then `set`): no note is
//! made, and only the named cells or words differ in the copy, so the look of the file stays
//! (`hq-suite-adapter::in_place`).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use hq_convert::ingest::{ConvertOptions, convert_file};
use hq_suite_adapter::author::{Kind, create_note};
use hq_suite_adapter::import::{self, ImportOptions};
use hq_suite_adapter::in_place;
use serde_json::{Value, json};

use hq_tool_api::registry::HqTool;

const DEFAULT_FOLDER: &str = "Notebooks/Office";
/// Pictures named in a warning before the rest are only counted.
const MAX_NAMED: usize = 5;

pub struct OfficeOpenTool {
    pub(crate) vault: PathBuf,
}

/// What opening a file made.
#[derive(Debug)]
pub struct Opened {
    pub note: String,
    pub kind: &'static str,
    pub summary: String,
    pub warnings: Vec<String>,
}

/// Which kind of note a file becomes, from its extension.
fn kind_of(file: &Path) -> Result<&'static str> {
    match file
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("xlsx") | Some("xlsm") | Some("csv") | Some("tsv") => Ok("sheet"),
        Some("docx") => Ok("doc"),
        Some("pptx") => Ok("slides"),
        _ => bail!(
            "office_open reads .xlsx, .csv, .tsv, .docx and .pptx files; for anything else use vault_import"
        ),
    }
}

/// The file's real path, inside the vault and not through a link.
fn resolve(vault: &Path, rel: &str) -> Result<PathBuf> {
    let rel = rel.trim().trim_start_matches("./");
    if rel.is_empty()
        || rel.starts_with('/')
        || rel.contains('\\')
        || hq_vault::rel_path::climbs(rel)
    {
        bail!("`file` must be a path inside the vault, such as `_media/budget.xlsx`");
    }
    hq_tool_api::util::assert_within_vault(vault, rel)?;
    let mut cur = vault.to_path_buf();
    for part in rel.split('/') {
        cur.push(part);
        if std::fs::symlink_metadata(&cur).is_ok_and(|m| m.file_type().is_symlink()) {
            bail!("`{rel}` goes through a link, which office_open does not follow");
        }
    }
    if !cur.is_file() {
        bail!("no file at `{rel}` in the vault");
    }
    Ok(cur)
}

fn stem_title(file: &Path) -> String {
    file.file_stem()
        .map(|s| s.to_string_lossy().replace(['_', '-'], " "))
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Opened file".into())
}

/// `*[image: Field photo]*`, the line the importer leaves where a picture sat.
fn picture_alt(line: &str) -> Option<&str> {
    let t = line.trim();
    let inner = t.strip_prefix("*[image")?.strip_suffix("]*")?;
    Some(inner.trim_start_matches(':').trim())
}

/// Takes the picture placeholders out of imported Markdown and says what was left behind.
fn drop_pictures(md: &str) -> (String, Vec<String>) {
    let mut kept = Vec::new();
    let mut alts = Vec::new();
    for line in md.lines() {
        match picture_alt(line) {
            Some(alt) => alts.push(alt.to_string()),
            None => kept.push(line),
        }
    }
    let mut out = kept.join("\n");
    out.push('\n');
    let mut warnings = Vec::new();
    if !alts.is_empty() {
        let named: Vec<&str> = alts
            .iter()
            .map(String::as_str)
            .filter(|a| !a.is_empty())
            .take(MAX_NAMED)
            .collect();
        let mut w = format!(
            "{} picture{} in the original {} not carried into the note",
            alts.len(),
            if alts.len() == 1 { "" } else { "s" },
            if alts.len() == 1 { "is" } else { "are" },
        );
        if !named.is_empty() {
            w.push_str(&format!(" ({})", named.join(", ")));
        }
        w.push_str("; a file exported from this note will not have them");
        warnings.push(w);
    }
    (out, warnings)
}

/// A deck whose first card is a title slide (a title and a line or two of plain text, no notes)
/// opens with that card as the deck's own title block: `# Title` and its subtitle, which the
/// deck writer draws as the title slide. Without this the file is named by its file name and the
/// real title appears again as a slide of its own.
fn title_slide_first(cards: &str) -> String {
    let lines: Vec<&str> = cards.lines().collect();
    let Some(head) = lines.first().and_then(|l| l.strip_prefix("## ")) else {
        return cards.to_string();
    };
    let end = lines
        .iter()
        .skip(1)
        .position(|l| l.starts_with("## "))
        .map_or(lines.len(), |i| i + 1);
    let body: Vec<&str> = lines[1..end]
        .iter()
        .copied()
        .filter(|l| !l.trim().is_empty())
        .collect();
    let plain = |l: &&str| {
        let t = l.trim_start();
        !(t.starts_with(['-', '*', '|', '>', '#', '<', '`', '!'])
            || t.chars().next().is_some_and(|c| c.is_ascii_digit()))
    };
    if body.len() > 2 || !body.iter().all(plain) || head.trim().is_empty() {
        return cards.to_string();
    }
    let mut out = vec![format!("# {}", head.trim())];
    out.extend(lines[1..].iter().map(|l| l.to_string()));
    let mut text = out.join("\n");
    text.push('\n');
    text
}

/// The headline a line of a slide reads as, its bold marks taken off: a short line of words, not
/// a list item, a table row, a picture or a block of code.
fn headline(line: &str) -> Option<&str> {
    let t = line.trim();
    let t = t
        .strip_prefix("**")
        .and_then(|t| t.strip_suffix("**"))
        .unwrap_or(t)
        .trim();
    let numbered = t
        .split_once(['.', ')'])
        .is_some_and(|(n, _)| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
    (t.chars().count() <= 80
        && t.chars().any(char::is_alphabetic)
        && !numbered
        && !t.starts_with(['-', '*', '+', '|', '!', '#', '`', '>', '<', '[']))
    .then_some(t)
}

/// A converted deck as hqmd cards: `## Slide 2: Title` becomes `## Title`, and the `### Notes`
/// section becomes the card's `<!-- notes: -->` comment. Returns the text and how many slides
/// were hidden in the original (a card has no hidden state, so they are shown).
fn deck_cards(md: &str) -> (String, usize) {
    let mut hidden = 0;
    let mut cards: Vec<Vec<&str>> = vec![Vec::new()];
    for line in md.lines() {
        if line.starts_with("## ") {
            cards.push(Vec::new());
        }
        cards.last_mut().expect("one card exists").push(line);
    }
    let mut out = Vec::new();
    for card in cards {
        let Some((head, rest)) = card.split_first() else {
            continue;
        };
        if !head.starts_with("## ") {
            out.extend(card.iter().map(|l| l.to_string()));
            continue;
        }
        let mut title = head[3..].trim().to_string();
        let mut unnamed = false;
        if let Some(t) = title.strip_suffix(" (hidden)") {
            hidden += 1;
            title = t.to_string();
        }
        if let Some(after) = title.strip_prefix("Slide ") {
            let digits = after.chars().take_while(char::is_ascii_digit).count();
            if digits > 0 {
                let rest_title = after[digits..].trim_start_matches(':').trim();
                // A slide with no title keeps a number so the card is not empty.
                title = if rest_title.is_empty() {
                    unnamed = true;
                    format!("Slide {}", &after[..digits])
                } else {
                    rest_title.to_string()
                };
            }
        }
        let notes_at = rest.iter().position(|l| l.trim() == "### Notes");
        let (body, notes) = match notes_at {
            Some(i) => (&rest[..i], rest[i + 1..].join("\n").trim().to_string()),
            None => (rest, String::new()),
        };
        // A designed slide often has no title placeholder, only text boxes: its first short line
        // is the headline the person sees.
        let mut body: Vec<&str> = body.to_vec();
        if unnamed
            && let Some(i) = body.iter().position(|l| !l.trim().is_empty())
            && let Some(headline) = headline(body[i])
        {
            title = headline.to_string();
            body.remove(i);
        }
        out.push(format!("## {title}"));
        if !notes.is_empty() {
            // A comment cannot hold its own closer.
            out.push(format!("<!-- notes: {} -->", notes.replace("-->", "->")));
        }
        out.extend(body.iter().map(|l| l.to_string()));
    }
    let mut text = out.join("\n");
    text.push('\n');
    (text, hidden)
}

/// Opens `rel` (a file in the vault) as a note in `folder`.
pub async fn open_file(
    vault: &Path,
    rel: &str,
    folder: Option<&str>,
    title: Option<&str>,
) -> Result<Opened> {
    let file = resolve(vault, rel)?;
    let kind = kind_of(&file)?;
    let folder = folder
        .map(str::trim)
        .filter(|f| !f.is_empty())
        .unwrap_or(DEFAULT_FOLDER);
    let title = title
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string);
    if kind == "sheet" {
        let (v, f, fo, t) = (
            vault.to_path_buf(),
            file.clone(),
            folder.to_string(),
            title.clone(),
        );
        let report = tokio::task::spawn_blocking(move || {
            import::import_workbook(
                &v,
                &f,
                &ImportOptions {
                    title: t,
                    folder: Some(fo),
                },
            )
        })
        .await??;
        let mut warnings = Vec::new();
        let frozen: usize = report.sheets.iter().map(|s| s.frozen).sum();
        if frozen > 0 {
            let why: Vec<String> = report
                .frozen_by
                .iter()
                .map(|(k, n)| format!("{k} ({n})"))
                .collect();
            warnings.push(format!(
                "{frozen} formula{} kept as the value the file last saved, not as a formula: {}",
                if frozen == 1 { " is" } else { "s are" },
                why.join(", ")
            ));
        }
        let differs: usize = report.sheets.iter().map(|s| s.differs_total).sum();
        if differs > 0 {
            let at: Vec<String> = report
                .sheets
                .iter()
                .flat_map(|s| s.differs.iter().map(|c| format!("{}!{c}", s.name)))
                .take(MAX_NAMED * 2)
                .collect();
            warnings.push(format!(
                "{differs} calculated cell{} differ from the value the file saved (check {})",
                if differs == 1 { "" } else { "s" },
                at.join(", ")
            ));
        }
        if !report.hidden_skipped.is_empty() {
            warnings.push(format!(
                "hidden tabs left out: {}",
                report.hidden_skipped.join(", ")
            ));
        }
        if report.charts_found > 0 {
            warnings.push(format!(
                "{} of {} chart{} in the workbook came across as `plot` blocks over the cells{}",
                report.charts_kept,
                report.charts_found,
                if report.charts_found == 1 { "" } else { "s" },
                if report.charts_kept < report.charts_found {
                    "; the rest are left out"
                } else {
                    ""
                }
            ));
        }
        let is_csv = file
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("csv") || e.eq_ignore_ascii_case("tsv"));
        if is_csv {
            warnings.push(
                "a CSV holds text only: column types (date, int, num, text) were chosen from the values, and a column with a leading zero stays text. Check them before sending the sheet on"
                    .into(),
            );
        } else {
            if let Ok(bytes) = std::fs::read(&file) {
                warnings.extend(
                    hq_convert::ingest::workbook_losses(
                        &bytes,
                        &hq_convert::ingest::Limits::default(),
                    )
                    .into_iter()
                    .map(|w| w.detail),
                );
            }
            warnings.push(
                "cell colours, fonts, column widths and pictures in the workbook are not carried (percent and currency formats are kept as column types); the note holds the cells and the charts named above"
                    .into(),
            );
        }
        return Ok(Opened {
            note: report.path.clone(),
            kind,
            summary: import::report_text(&report),
            warnings,
        });
    }

    // Pictures are named where they sat, so they can be stored and linked in the same place.
    let opts = ConvertOptions {
        image_markers: true,
        ..ConvertOptions::default()
    };
    let converted = convert_file(&file, &opts)
        .await
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let mut warnings: Vec<String> = converted
        .report
        .warnings
        .iter()
        // Pictures are counted below, from what is really left out after they are carried.
        .filter(|w| w.kind != hq_convert::ingest::LossKind::ImagesOmitted)
        .map(|w| w.detail.clone())
        .collect();
    let package = std::fs::read(&file).with_context(|| format!("`{rel}` cannot be read"))?;
    let carried = hq_suite_adapter::pictures::carry(
        vault,
        &package,
        if kind == "slides" {
            hq_convert::ingest::sniff::Kind::Pptx
        } else {
            hq_convert::ingest::sniff::Kind::Docx
        },
        &converted.markdown,
        folder,
    )?;
    let (text, pic_warnings) = drop_pictures(&carried.markdown);
    warnings.extend(pic_warnings);
    warnings.extend(hq_convert::ingest::look_losses(
        &package,
        if kind == "slides" {
            hq_convert::ingest::sniff::Kind::Pptx
        } else {
            hq_convert::ingest::sniff::Kind::Docx
        },
        &hq_convert::ingest::Limits::default(),
    ));
    let (kind_enum, text) = if kind == "slides" {
        let (cards, hidden) = deck_cards(&text);
        if hidden > 0 {
            warnings.push(format!(
                "{hidden} hidden slide{} will show in the deck made from this note",
                if hidden == 1 { "" } else { "s" }
            ));
        }
        (Kind::Slides, title_slide_first(&cards))
    } else {
        (Kind::Doc, text)
    };
    if text.trim().is_empty() {
        bail!("that file has no text to open");
    }
    // The file's own title wins over its name: a document that opens with a heading is named by it.
    let first_heading = text
        .lines()
        .next()
        .and_then(|l| l.strip_prefix("# "))
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty());
    let title = title
        .or_else(|| converted.title.clone().filter(|t| !t.trim().is_empty()))
        .or(first_heading)
        .unwrap_or_else(|| stem_title(&file));
    let note = create_note(vault, kind_enum, &title, Some(folder), Some(&text), &[])
        .context("the opened file would not make a valid note")?;
    if kind != "slides" {
        let parts = hq_convert::ingest::read_header_footer(
            &package,
            &hq_convert::ingest::Limits::default(),
        );
        if let Some(header) = parts.header {
            let style = hq_suite_adapter::author::NoteStyle {
                accent: None,
                toc: false,
                header: Some(header.clone()),
                cover: None,
            };
            match hq_suite_adapter::author::style_note(vault, &note, &style) {
                Ok(()) => warnings.push(format!(
                    "the page header (\"{header}\") is kept as the running header; other header and footer layout is not"
                )),
                Err(e) => warnings.push(format!("the page header was not kept: {e}")),
            }
        }
        if let Some(footer) = parts.footer {
            let short: String = footer.chars().take(60).collect();
            warnings.push(format!(
                "the page footer (\"{short}\") is not carried; the Word file made from this note has its own footer"
            ));
        }
    }
    let stats = &converted.report.stats;
    let plural = |n: usize, one: &str, many: &str| {
        if n == 1 {
            one.to_string()
        } else {
            many.to_string()
        }
    };
    let mut summary = if kind == "slides" {
        format!(
            "Opened as a deck note, one card per slide ({} words).",
            stats.words
        )
    } else {
        format!(
            "Opened as a document note: {} {}, {} {}, {} {}, {} words.",
            stats.headings,
            plural(stats.headings, "heading", "headings"),
            stats.tables,
            plural(stats.tables, "table", "tables"),
            stats.list_items,
            plural(stats.list_items, "list item", "list items"),
            stats.words
        )
    };
    if carried.placed > 0 {
        summary.push_str(&format!(
            " {} picture{} kept where {} sat.",
            carried.placed,
            if carried.placed == 1 { "" } else { "s" },
            if carried.placed == 1 { "it" } else { "they" }
        ));
    }
    Ok(Opened {
        note,
        kind,
        summary,
        warnings,
    })
}

/// Writes a copy of the file at `rel` with the cells or words of `set` changed, into Exports.
pub async fn change_in_place(vault: &Path, rel: &str, set: Vec<Value>) -> Result<Value> {
    let file = resolve(vault, rel)?;
    let done = tokio::task::spawn_blocking({
        let file = file.clone();
        move || in_place::set(&file, &set)
    })
    .await??;
    let dir = vault.join(hq_tool_api::files::exports_month_dir());
    std::fs::create_dir_all(&dir)?;
    let stem = hq_tool_api::files::clean_stem(
        file.file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("changed"),
    );
    let ext = file
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let out = hq_tool_api::files::unique_path(&dir, &stem, &ext);
    std::fs::write(&out, &done.bytes)?;
    let out_rel = out
        .strip_prefix(vault)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    Ok(json!({
        "files": [hq_tool_api::files::file_entry(vault, &out_rel)],
        "web_path": out_rel,
        "source": rel,
        "changed": done.changed,
        "warnings": done.warnings,
    }))
}

#[async_trait]
impl HqTool for OfficeOpenTool {
    fn name(&self) -> &str {
        "office_open"
    }

    fn search_hint(&self) -> Option<&str> {
        Some(
            "Open an Excel, Word or PowerPoint file you were sent or uploaded, so you can change it and send it back. Edit an existing xlsx docx pptx someone else made, or turn a csv statement into a sheet",
        )
    }

    fn description(&self) -> &str {
        "Open an .xlsx, .csv, .docx or .pptx that HQ did not make (an upload, an attachment). `file` is its vault path. \
         To change one and keep how it looks: `look: true` shows its cells or numbered paragraphs, then `set` writes a \
         changed copy to Exports (no note is made). Use that for edits to a form, quote, tracker or deck someone made. \
         Without them it becomes a note you rework with `office_edit` and send back with `office_export`, in HQ's own \
         look: formulas, tabs, headings, lists, tables, one card per slide with notes and pictures; optional `folder` \
         and `title`. `warnings` says what was left out or may not hold: tell the owner. The original is never changed."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "required": ["file"],
            "properties": {
                "file": {"type": "string", "description": "Vault-relative path of the .xlsx, .csv, .docx or .pptx file, such as `_media/budget.xlsx`."},
                "look": {"type": "boolean", "description": ".xlsx: tabs and filled cells as [cell, value, formula]. .docx/.pptx: paragraphs as [n, text, style or place]. No note is made."},
                "tab": {"type": "string", "description": "With `look` on .xlsx: the tab, default the first."},
                "from": {"type": "integer", "description": "With `look`: start at this row or paragraph (see `more_from`)."},
                "set": {
                    "type": "array",
                    "description": "All or nothing. .xlsx: {sheet?, cell, value}, value a number, text, true/false, a formula starting with =, or null to empty. .docx/.pptx: {paragraph, text} rewrites one (only what differs loses nothing), {find, replace, paragraph?, all?}, {after, text} adds paragraphs looking like that one, {paragraph, delete: true}. `expected` (what `look` showed) stops the change if it differs.",
                    "items": {
                        "type": "object",
                        "properties": {
                            "sheet": {"type": "string"},
                            "cell": {"type": "string"},
                            "value": {},
                            "paragraph": {"type": "integer"},
                            "text": {"type": "string"},
                            "find": {"type": "string"},
                            "replace": {"type": "string"},
                            "all": {"type": "boolean"},
                            "after": {"type": "integer"},
                            "delete": {"type": "boolean"},
                            "expected": {}
                        }
                    }
                },
                "folder": {"type": "string", "description": "Vault-relative folder for the note, default Notebooks/Office."},
                "title": {"type": "string", "description": "The note's title, default the file's own title or its name."}
            }
        })
    }

    fn category(&self) -> &str {
        "office"
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let file = hq_tool_api::util::arg_str(&args, "file");
        match args.get("set") {
            None | Some(Value::Null) => {}
            Some(Value::Array(set)) if !set.is_empty() => {
                return change_in_place(&self.vault, &file, set.clone()).await;
            }
            Some(_) => {
                bail!("`set` is a list of changes, such as [{{\"cell\": \"B7\", \"value\": 12}}]")
            }
        }
        if args.get("look").and_then(Value::as_bool) == Some(true) {
            let path = resolve(&self.vault, &file)?;
            let tab = hq_tool_api::util::arg_str(&args, "tab");
            let from = args
                .get("from")
                .and_then(Value::as_u64)
                .map_or(1, |n| u32::try_from(n).unwrap_or(u32::MAX));
            return tokio::task::spawn_blocking(move || in_place::look(&path, &tab, from)).await?;
        }
        let folder = hq_tool_api::util::arg_str(&args, "folder");
        let title = hq_tool_api::util::arg_str(&args, "title");
        let opened = open_file(
            &self.vault,
            &file,
            Some(folder.as_str()),
            Some(title.as_str()),
        )
        .await?;
        let next = match opened.kind {
            "sheet" => {
                "Read it with office_edit (action `blocks`), change cells, then office_export xlsx."
            }
            "slides" => {
                "Read the cards with office_edit (action `cards`), change them, then office_export pptx."
            }
            _ => {
                "Read it with office_edit (action `blocks`), change blocks, then office_export docx."
            }
        };
        Ok(json!({
            "note": opened.note,
            "kind": opened.kind,
            "source": file,
            "summary": opened.summary,
            "warnings": opened.warnings,
            "next": next,
        }))
    }
}

#[cfg(test)]
#[path = "open_tests.rs"]
mod tests;
