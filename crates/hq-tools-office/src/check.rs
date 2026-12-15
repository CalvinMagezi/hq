//! `office_check`: look at a sheet, document or deck before calling it finished.
//!
//! Exporting only proves a file could be written. This tool reads every formula of the note,
//! lists what a person would see wrong (a crowded slide, a leftover placeholder, a blank page),
//! draws the pages and hands the first few back as pictures (`hq_tool_api::pictures`) so the model
//! can look, and keeps one receipt (`hq_tool_api::office_qa`) that says whether the note passed
//! as it stands. Handing a task over for review asks for that receipt, so the check is not a
//! courtesy: a note that was never checked, or was changed after, or still has faults, is not
//! ready.
//!
//! The pages are also saved under `Exports/Checks/<name>/page-N.png`, so a helper that reads
//! files (and the owner's apps) can open every one, not only the ones shown here. They are
//! overwritten by the next check of the same note, so they never pile up.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use serde_json::{Value, json};

use hq_tool_api::office_qa::{self, FIX_FIRST, PASS, Receipt, UNAVAILABLE};
use hq_tool_api::registry::HqTool;

/// Pages drawn and saved by one check.
const MAX_PAGES: usize = 12;
/// Pictures handed to the model by one check (a request carries at most this many).
const SHOWN: usize = 4;
/// Where a note's pages are saved, relative to the vault.
const CHECKS_DIR: &str = "Exports/Checks";

pub struct OfficeCheckTool {
    pub(crate) vault: PathBuf,
}

/// Which of `n` pages to show when only `k` can be shown: the first, the last and the ones
/// between, spread evenly.
fn spread(n: usize, k: usize) -> Vec<usize> {
    if n <= k {
        return (0..n).collect();
    }
    let mut out: Vec<usize> = (0..k).map(|i| i * (n - 1) / (k - 1)).collect();
    out.dedup();
    out
}

fn save_pages(vault: &Path, note: &str, images: &[Vec<u8>]) -> Result<Vec<String>> {
    let stem = Path::new(note)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("note");
    let rel_dir = format!("{CHECKS_DIR}/{}", hq_tool_api::files::clean_stem(stem));
    let dir = vault.join(&rel_dir);
    if dir.is_dir() {
        for e in std::fs::read_dir(&dir)?.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with("page-") && name.ends_with(".png") {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    std::fs::create_dir_all(&dir)?;
    let mut rels = Vec::new();
    for (i, png) in images.iter().enumerate() {
        let rel = format!("{rel_dir}/page-{}.png", i + 1);
        std::fs::write(vault.join(&rel), png)?;
        rels.push(rel);
    }
    Ok(rels)
}

/// The check, start to finish, as the tool's answer. Separate from the tool so the tests (and a
/// caller that is not a chat) can run it on a vault.
pub async fn run(vault: &Path, note: &str) -> Result<Value> {
    let private = hq_vault::rel_path::protected_folder(note, hq_vault::rel_path::PRIVATE_FOLDERS);
    if private.map_or(true, |hit| hit.is_some()) {
        bail!("'{note}' is in a folder HQ keeps private; open it in the app to check it");
    }
    let text = std::fs::read_to_string(vault.join(note))
        .with_context(|| format!("note not found in the vault: {note}"))?;
    if office_qa::office_kind(&text).is_none() {
        bail!("{note} is not a sheet, document or deck made with office_create");
    }
    let hash = office_qa::content_hash(&text);
    let (v, n) = (vault.to_path_buf(), note.to_string());
    let qa = tokio::task::spawn_blocking(move || hq_suite_adapter::qa::check(&v, &n, MAX_PAGES))
        .await??;

    let pages = save_pages(vault, note, &qa.images)?;
    let shown: Vec<usize> = spread(qa.images.len(), SHOWN);
    let canonical = vault.canonicalize().unwrap_or_else(|_| vault.to_path_buf());
    let pictures: Vec<String> = shown
        .iter()
        .map(|i| canonical.join(&pages[*i]).to_string_lossy().into_owned())
        .collect();

    let issues = qa.issues();
    let verdict = if !issues.is_empty() {
        FIX_FIRST
    } else if qa.render_error.is_some() {
        UNAVAILABLE
    } else {
        PASS
    };
    // A receipt that cannot be kept must not turn a check into an error: the answer still helps.
    let receipt_kept = office_qa::write(
        vault,
        &Receipt {
            note: note.to_string(),
            hash,
            verdict: verdict.into(),
            issues: issues.len(),
            pictures_shown: pictures.len(),
            checked_at: chrono::Utc::now().to_rfc3339(),
        },
    )
    .is_ok();

    let next = match verdict {
        FIX_FIRST => {
            "Fix each issue in the note (office_edit or vault_patch_section), then call office_check again. Do not tell the owner it is ready until it passes."
        }
        UNAVAILABLE => {
            "The pages could not be drawn, so only the formulas and wording were checked. Say so to the owner; do not describe how it looks."
        }
        _ if pictures.is_empty() => {
            "It passed, but no page was drawn. Do not describe how it looks."
        }
        _ => {
            "No faults found. Look at the pictures that came with this result (title page, the busiest page, any table or chart) before you say it is ready; if one looks wrong, fix the note and check again."
        }
    };
    let mut out = json!({
        "note": note,
        "verdict": verdict,
        "issues": issues,
        "pages": qa.pages,
        "pictures_shown": pictures.len(),
        "page_files": pages,
        "next": next,
    });
    if !qa.notes.is_empty() {
        out["notes"] = json!(qa.notes);
    }
    if let Some(why) = &qa.render_error {
        out["render_error"] = json!(why);
    }
    if !receipt_kept {
        out["receipt"] = json!("not kept: the check will be asked for again at handover");
    }
    if !pictures.is_empty() {
        out[hq_tool_api::pictures::KEY] = json!(pictures);
    }
    Ok(out)
}

#[async_trait]
impl HqTool for OfficeCheckTool {
    fn name(&self) -> &str {
        "office_check"
    }

    fn search_hint(&self) -> Option<&str> {
        Some(
            "Check a spreadsheet, Word document or deck before it goes out: formulas, layout, blank pages, placeholders, look at the pages. Review QA verify proofread xlsx docx pptx",
        )
    }

    fn description(&self) -> &str {
        "Check an office note (from `office_create`) before you call it finished or hand the task \
         over: every formula is calculated and any #REF!, #DIV/0!, #VALUE! or #NAME? is listed by \
         cell; crowded slides, wide tables, leftover placeholders and blank pages are listed; the \
         pages are drawn and the first, last and middle ones come back as pictures for you to \
         look at. `verdict` is `pass`, `fix_first` (fix every issue, then check again) or \
         `unavailable` (the pages could not be drawn). A note that was never checked, was changed \
         after its check, or still has issues cannot be handed over for review. Run it after the \
         last edit and before you tell the owner the file is ready."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "required": ["path"],
            "properties": {
                "path": { "type": "string", "description": "The note, vault-relative." }
            }
        })
    }

    fn category(&self) -> &str {
        "office"
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let path = super::text(&args, "path")?.to_string();
        run(&self.vault, &path).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_tool_api::office_qa::{Hold, unchecked};

    fn vault_with(rel: &str, text: &str) -> tempfile::TempDir {
        let v = tempfile::tempdir().unwrap();
        let path = v.path().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
        v
    }

    const BROKEN: &str = "---\ntitle: Sales\nsuite_kind: sheet\n---\n\n```sheet name=Sales types=\"text,ugx,pct\"\n| Month | Revenue | Margin |\n|---|---|---|\n| Sep | 0 | =(B2-100)/B2 |\n```\n";
    const CLEAN: &str = "---\ntitle: Stock\nsuite_kind: sheet\n---\n\n```sheet name=Stock types=\"text,int,int\"\n| Item | Qty | Twice |\n|---|---|---|\n| Sugar | 4 | =B2*2 |\n```\n";

    #[test]
    fn the_pictures_shown_are_spread_from_first_to_last() {
        assert_eq!(spread(3, 4), vec![0, 1, 2]);
        assert_eq!(spread(12, 4), vec![0, 3, 7, 11]);
        assert_eq!(spread(5, 2), vec![0, 4]);
        assert!(spread(0, 4).is_empty());
    }

    #[tokio::test]
    async fn a_broken_sheet_fails_the_check_and_keeps_the_note_from_being_handed_over() {
        let v = vault_with("Notebooks/Office/Sales.md", BROKEN);
        let out = run(v.path(), "Notebooks/Office/Sales.md").await.unwrap();
        assert_eq!(out["verdict"], FIX_FIRST);
        assert!(
            out["issues"][0].as_str().unwrap().contains("#DIV/0!"),
            "{out}"
        );
        let held = unchecked(v.path(), ["Notebooks/Office/Sales.md"]);
        assert_eq!(held[0].hold, Hold::Faults(1));

        // The pictures leave the text as files the session adapter can attach.
        let pics = out[hq_tool_api::pictures::KEY].as_array().unwrap();
        assert!(!pics.is_empty());
        let first = Path::new(pics[0].as_str().unwrap());
        assert!(first.is_absolute() && first.exists(), "{first:?}");
        assert!(v.path().join("Exports/Checks/Sales/page-1.png").exists());
    }

    #[tokio::test]
    async fn fixing_the_note_and_checking_again_clears_it_until_it_is_changed() {
        let v = vault_with("Notebooks/Office/Stock.md", CLEAN);
        let out = run(v.path(), "Notebooks/Office/Stock.md").await.unwrap();
        assert_eq!(out["verdict"], PASS, "{out}");
        assert!(unchecked(v.path(), ["Notebooks/Office/Stock.md"]).is_empty());

        std::fs::write(
            v.path().join("Notebooks/Office/Stock.md"),
            CLEAN.replace("Sugar", "Salt"),
        )
        .unwrap();
        let held = unchecked(v.path(), ["Notebooks/Office/Stock.md"]);
        assert_eq!(held[0].hold, Hold::Changed);
    }

    #[tokio::test]
    async fn a_note_built_section_by_section_fails_the_check_until_no_section_says_drafting() {
        use hq_suite_adapter::author::{Kind, create_note};
        let v = tempfile::tempdir().unwrap();
        let rel = create_note(
            v.path(),
            Kind::Doc,
            "Supplier plan",
            None,
            Some("## Summary\n\n_drafting_\n\n## Costs\n\n_drafting_\n"),
            &[],
        )
        .unwrap();
        let out = run(v.path(), &rel).await.unwrap();
        assert_eq!(out["verdict"], FIX_FIRST, "{out}");
        assert!(
            out["issues"][0].as_str().unwrap().contains("drafting"),
            "{out}"
        );

        // Sections land one at a time, at the end, with nothing read first.
        let edit = crate::create_office_tools(v.path().to_path_buf(), None)
            .into_iter()
            .find(|t| t.name() == "office_edit")
            .unwrap();
        edit.execute(json!({"action": "append_block", "note": rel, "markdown": "## Next steps\n\nCall the three suppliers."}))
            .await
            .unwrap();
        let text = std::fs::read_to_string(v.path().join(&rel)).unwrap();
        assert!(
            text.trim_end().ends_with("Call the three suppliers."),
            "{text}"
        );
        assert!(
            text.contains("_drafting_"),
            "the sections before it are untouched"
        );

        // Writing the unfinished sections is what clears the check.
        std::fs::write(
            v.path().join(&rel),
            text.replace("_drafting_", "Three quotes were asked for."),
        )
        .unwrap();
        let done = run(v.path(), &rel).await.unwrap();
        assert_eq!(done["verdict"], PASS, "{done}");
    }

    #[tokio::test]
    async fn only_office_notes_in_the_owners_folders_are_checked() {
        let v = vault_with("Notebooks/plain.md", "# plain\n");
        assert!(run(v.path(), "Notebooks/plain.md").await.is_err());
        assert!(run(v.path(), "_data/x.md").await.is_err());
        assert!(run(v.path(), "Notebooks/gone.md").await.is_err());
    }

    #[tokio::test]
    async fn pages_from_an_earlier_check_do_not_pile_up() {
        let v = vault_with("Notebooks/Office/Stock.md", CLEAN);
        let stale = v.path().join("Exports/Checks/Stock/page-7.png");
        std::fs::create_dir_all(stale.parent().unwrap()).unwrap();
        std::fs::write(&stale, b"old").unwrap();
        run(v.path(), "Notebooks/Office/Stock.md").await.unwrap();
        assert!(!stale.exists());
    }
}
