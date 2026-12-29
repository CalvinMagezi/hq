//! The check an office note gets before it is called finished: every formula calculated and looked
//! at, the layout faults a person would see, and the pages drawn so they can be looked at.
//!
//! `office_export` already lists warnings, but a model may export once and move on. This is the
//! step that cannot be skipped by exiting cleanly: it reads the whole note (not the first few
//! cells), it draws every page (up to a limit) and hands the pictures back, and it ends in one
//! verdict the handover can ask about. Nothing here calls a model or leaves the device, and a
//! clean note passes.
//!
//! Not checked, on purpose: that a total equals the sum of its parts or that two sheets reconcile
//! (the engine would have to know what the owner meant). A formula that errors, a cell the engine
//! cannot work out, text where a number belongs, a crowded slide, a leftover placeholder and a
//! blank page are what it finds.

use std::path::Path;

use anyhow::{Context, Result};
use hq_suite_calc::{Value, column_name};
use hq_suite_md::{Document, TypedBlock};
use hq_suite_store::SuitePaths;

/// Most formula errors listed by cell; the rest are counted.
const MAX_LISTED_ERRORS: usize = 8;
/// A page with a share of marked pixels below this is blank.
const BLANK_INK_SHARE: f64 = 0.0003;

/// One formula that does not give an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CellError {
    pub sheet: String,
    /// `D2`.
    pub cell: String,
    /// `#DIV/0!`.
    pub error: String,
    /// What was typed in the cell.
    pub formula: String,
}

/// What a check found.
#[derive(Debug)]
pub struct Qa {
    /// `slides`, `doc` or `sheet`.
    pub kind: String,
    /// Pages in all (slides, printed pages), 0 when they could not be drawn.
    pub pages: usize,
    /// The drawn pages as PNG bytes, from the first.
    pub images: Vec<Vec<u8>>,
    /// Pages with nothing on them, counted from 1.
    pub blank_pages: Vec<usize>,
    /// The first formula errors, by cell.
    pub formula_errors: Vec<CellError>,
    /// All formula errors, listed or not.
    pub formula_error_total: usize,
    /// Faults of every other kind, each a sentence (a crowded slide, a leftover placeholder).
    pub warnings: Vec<String>,
    /// Things worth knowing that are not faults (only some pages drawn).
    pub notes: Vec<String>,
    /// Why the pages could not be drawn, when they could not. The rest of the check still ran.
    pub render_error: Option<String>,
}

impl Qa {
    /// How many faults the author should fix.
    pub fn issue_count(&self) -> usize {
        self.formula_error_total + self.warnings.len() + self.blank_pages.len()
    }

    /// The faults as sentences, formula errors first.
    pub fn issues(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .formula_errors
            .iter()
            .map(|e| format!("{}!{} shows {} ({})", e.sheet, e.cell, e.error, e.formula))
            .collect();
        let more = self
            .formula_error_total
            .saturating_sub(self.formula_errors.len());
        if more > 0 {
            out.push(format!("{more} more formulas show an error."));
        }
        out.extend(self.blank_pages.iter().map(|p| {
            format!("Page {p} is blank: remove the page break or the empty section that causes it.")
        }));
        out.extend(self.warnings.iter().cloned());
        out
    }
}

/// Checks the note at `note_rel`, drawing at most `max_pages` pages.
pub fn check(vault: &Path, note_rel: &str, max_pages: usize) -> Result<Qa> {
    let paths = SuitePaths::new(vault);
    let abs = paths.resolve(note_rel)?;
    let text =
        std::fs::read_to_string(&abs).with_context(|| format!("{note_rel} cannot be read"))?;
    let kind = crate::look::kind_of(&text);
    let mut qa = Qa {
        kind: kind.clone(),
        pages: 0,
        images: Vec::new(),
        blank_pages: Vec::new(),
        formula_errors: Vec::new(),
        formula_error_total: 0,
        warnings: Vec::new(),
        notes: Vec::new(),
        render_error: None,
    };

    if kind == "sheet" {
        let (listed, total) = formula_errors(&text);
        qa.formula_errors = listed;
        qa.formula_error_total = total;
        // The workbook writer's own list repeats the error cells; keep what it adds (text in a
        // number column) and drop what the full scan already said.
        if let Ok(found) = crate::author::sheet_warnings(vault, &text, note_rel) {
            qa.warnings.extend(
                found
                    .into_iter()
                    .filter(|w| !w.contains('#') && !w.contains("more like these")),
            );
        }
        qa.warnings.extend(sheet_totals(&text));
    } else if kind == "doc" {
        let title = crate::author::note_title(&text).unwrap_or_default();
        qa.warnings
            .extend(crate::quality::doc(&title, crate::docs::body_of(&text)));
    } else if let Ok(found) = crate::docs::deck_warnings(vault, &abs) {
        qa.warnings.extend(found);
    }
    qa.warnings
        .extend(crate::slots::lint(vault, note_rel, &Document::parse(&text)));
    qa.warnings.extend(crate::quality::placeholders(&text));
    qa.warnings.extend(crate::quality::diagrams(&text));
    qa.warnings.extend(crate::quality::accent(&text));

    match crate::look::render(vault, note_rel, max_pages) {
        Ok(looked) => {
            qa.pages = looked.pages;
            if looked.pages > 1 && kind == "doc" && is_one_pager(&text) {
                qa.warnings.push(format!(
                    "This is a one-pager and it takes {} pages. Cut words (not type size) until it fits one.",
                    looked.pages
                ));
            }
            let letterhead = kind != "slides"
                && hq_export::BrandLook::of_note(vault, &text)
                    .is_ok_and(|b| b.is_some_and(|b| b.logo.is_some()));
            for w in looked.warnings {
                if w.starts_with("Only the first") {
                    qa.notes.push(w);
                } else if !qa.warnings.contains(&w) {
                    qa.warnings.push(w);
                }
            }
            qa.blank_pages = looked
                .images
                .iter()
                .enumerate()
                .filter(|(_, png)| is_blank(png, letterhead))
                .map(|(i, _)| i + 1)
                .collect();
            qa.images = looked.images;
        }
        Err(e) => qa.render_error = Some(format!("{e:#}")),
    }
    Ok(qa)
}

fn is_one_pager(text: &str) -> bool {
    let (meta, _) = hq_suite_md::SuiteMeta::read(Document::parse(text).frontmatter());
    meta.layout == Some(hq_suite_md::meta::PageLayout::OnePager)
}

/// Every formula of every sheet block that gives an error, the first few by cell and the total.
pub fn formula_errors(text: &str) -> (Vec<CellError>, usize) {
    let doc = Document::parse(text);
    let blocks: Vec<TypedBlock> = doc.typed_blocks().filter_map(|(_, b)| b.ok()).collect();
    let note = crate::sheets::NoteBook::new(&blocks);
    let (mut listed, mut total) = (Vec::new(), 0usize);
    for (sheet, table) in note.tables.iter().enumerate() {
        for (r, row) in table.iter().enumerate() {
            for (c, cell) in row.iter().enumerate() {
                if !cell.trim_start().starts_with('=') {
                    continue;
                }
                let Value::Err(e) = note.book.get(sheet, c as u32, r as u32) else {
                    continue;
                };
                total += 1;
                if listed.len() < MAX_LISTED_ERRORS {
                    listed.push(CellError {
                        sheet: note.names.get(sheet).cloned().unwrap_or_default(),
                        cell: format!("{}{}", column_name(c as u32), r + 1),
                        error: e.to_string(),
                        formula: cell.trim().to_string(),
                    });
                }
            }
        }
    }
    (listed, total)
}

/// Totals that do not add up, or sums that stop short, in every sheet of the note.
fn sheet_totals(text: &str) -> Vec<String> {
    let doc = Document::parse(text);
    let blocks: Vec<TypedBlock> = doc.typed_blocks().filter_map(|(_, b)| b.ok()).collect();
    let note = crate::sheets::NoteBook::new(&blocks);
    note.tables
        .iter()
        .zip(&note.names)
        .filter_map(|(table, name)| Some((table.split_first()?, name)))
        .flat_map(|((header, rows), name)| crate::totals::sheet(name, header, rows))
        .collect()
}

/// Whether a drawn page has next to nothing on it.
/// `letterhead` leaves the top tenth out, where a brand's logo is on every page.
fn is_blank(png: &[u8], letterhead: bool) -> bool {
    let Ok(img) = image::load_from_memory(png) else {
        return false;
    };
    let gray = img.to_luma8();
    let Some(&ground) = gray.as_raw().first() else {
        return false;
    };
    let skip = if letterhead {
        (gray.height() / 10 * gray.width()) as usize
    } else {
        0
    };
    let marked = gray
        .as_raw()
        .iter()
        .skip(skip)
        .filter(|p| p.abs_diff(ground) > 24)
        .count();
    (marked as f64) / (gray.as_raw().len() as f64) < BLANK_INK_SHARE
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vault_with(rel: &str, text: &str) -> tempfile::TempDir {
        let v = tempfile::tempdir().unwrap();
        let path = v.path().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
        v
    }

    const SHEET: &str = "---\ntitle: Sales\nsuite_kind: sheet\n---\n\n```sheet name=Sales types=\"text,ugx,ugx,pct\"\n| Month | Revenue | Costs | Margin |\n|---|---|---|---|\n| Sep | 0 | 100 | =(B2-C2)/B2 |\n| Oct | 500 | 100 | =(B3-C3)/B3 |\n| Total | =SUM(B2:B3) | =SUM(C2:C3) | =Nope(B4) |\n```\n";

    #[test]
    fn a_sheet_is_called_the_same_by_the_check_the_formulas_and_the_file() {
        let block = |head: &str| {
            format!(
                "```sheet{head} types=\"int,int\"\n| A | B |\n|---|---|\n| 0 | =1/A2 |\n```\n\n"
            )
        };
        let text = [
            block(""),
            block(" name=Plan"),
            block(" name=Plan"),
            block(""),
        ]
        .concat();
        let (listed, _) = formula_errors(&text);
        let names: Vec<&str> = listed.iter().map(|e| e.sheet.as_str()).collect();
        assert_eq!(names, ["Sheet1", "Plan", "Plan 2", "Sheet4"]);
        let warned = crate::author::sheet_warnings(std::path::Path::new("."), &text, "a.md")
            .unwrap()
            .join("\n");
        for name in names {
            assert!(
                warned.contains(&format!("Sheet \"{name}\"")),
                "{name}: {warned}"
            );
        }
    }

    #[test]
    fn every_formula_that_errors_is_found_by_cell_not_only_the_first_few() {
        let (listed, total) = formula_errors(SHEET);
        assert_eq!(total, 2, "{listed:?}");
        assert_eq!(
            (
                listed[0].sheet.as_str(),
                listed[0].cell.as_str(),
                listed[0].error.as_str()
            ),
            ("Sales", "D2", "#DIV/0!")
        );
        assert_eq!(listed[1].cell, "D4");
        assert!(listed[1].formula.contains("Nope"));

        // A flood is counted, with only the first few named.
        let rows: String = (0..30).map(|i| format!("| r{i} | =1/0 |\n")).collect();
        let flood = format!(
            "---\nsuite_kind: sheet\n---\n\n```sheet name=F types=\"text,int\"\n| a | b |\n|---|---|\n{rows}```\n"
        );
        let (listed, total) = formula_errors(&flood);
        assert_eq!((listed.len(), total), (MAX_LISTED_ERRORS, 30));
    }

    #[test]
    fn a_sheet_with_a_broken_formula_does_not_pass_and_says_where() {
        let v = vault_with("Notebooks/Office/Sales.md", SHEET);
        let qa = check(v.path(), "Notebooks/Office/Sales.md", 4).unwrap();
        assert_eq!(qa.kind, "sheet");
        assert_eq!(qa.formula_error_total, 2);
        assert!(qa.issue_count() >= 2);
        let issues = qa.issues();
        assert!(
            issues[0].contains("Sales!D2") && issues[0].contains("#DIV/0!"),
            "{issues:?}"
        );
        assert!(
            qa.pages >= 1 && !qa.images.is_empty(),
            "the page is drawn too"
        );
    }

    #[test]
    fn a_clean_sheet_passes_with_its_page_drawn() {
        let clean = "---\ntitle: Stock\nsuite_kind: sheet\n---\n\n```sheet name=Stock types=\"text,int,int\"\n| Item | Qty | Twice |\n|---|---|---|\n| Sugar | 4 | =B2*2 |\n| Salt | 6 | =B3*2 |\n```\n";
        let v = vault_with("Notebooks/Office/Stock.md", clean);
        let qa = check(v.path(), "Notebooks/Office/Stock.md", 4).unwrap();
        assert_eq!(qa.issue_count(), 0, "{:?}", qa.issues());
        assert!(qa.render_error.is_none() && !qa.images.is_empty());
        assert!(qa.blank_pages.is_empty());
    }

    #[test]
    fn a_leftover_placeholder_in_a_document_is_a_fault() {
        let doc = "---\ntitle: Letter\nsuite_kind: doc\n---\n\n## Hello\n\nDear [insert name], the figures are TBD.\n";
        let v = vault_with("Notebooks/Office/Letter.md", doc);
        let qa = check(v.path(), "Notebooks/Office/Letter.md", 4).unwrap();
        assert!(
            qa.issues().iter().any(|i| i.contains("placeholder")),
            "{:?}",
            qa.issues()
        );
    }

    #[test]
    fn a_crowded_deck_is_a_fault_and_a_plain_one_is_not() {
        let bullets: String = (0..10)
            .map(|i| format!("- point number {i} here\n"))
            .collect();
        let crowded =
            format!("---\ntitle: D\nsuite_kind: slides\n---\n\n## Everything\n\n{bullets}");
        let v = vault_with("Notebooks/Office/D.md", &crowded);
        let qa = check(v.path(), "Notebooks/Office/D.md", 4).unwrap();
        assert!(qa.issue_count() >= 1, "{:?}", qa.issues());

        let fine = "---\ntitle: D\nsuite_kind: slides\n---\n\n## Rent is 40% of costs\n\n- Up 5% since June\n- Renegotiate in March\n";
        let v = vault_with("Notebooks/Office/E.md", fine);
        let qa = check(v.path(), "Notebooks/Office/E.md", 4).unwrap();
        assert_eq!(qa.issue_count(), 0, "{:?}", qa.issues());
    }

    #[test]
    fn a_page_with_nothing_on_it_is_blank_and_one_with_text_is_not() {
        let white = image::RgbImage::from_pixel(200, 300, image::Rgb([255; 3]));
        let mut inked = white.clone();
        for x in 20..180 {
            for y in 40..60 {
                inked.put_pixel(x, y, image::Rgb([20; 3]));
            }
        }
        let png = |i: &image::RgbImage| {
            let mut b = Vec::new();
            image::DynamicImage::ImageRgb8(i.clone())
                .write_to(&mut std::io::Cursor::new(&mut b), image::ImageFormat::Png)
                .unwrap();
            b
        };
        assert!(is_blank(&png(&white), false));
        assert!(!is_blank(&png(&inked), false));
        assert!(
            !is_blank(b"not a picture", false),
            "what cannot be read is not called blank"
        );
    }
}
