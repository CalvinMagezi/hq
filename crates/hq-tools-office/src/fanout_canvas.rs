//! `office_part` on a canvas note: each board, mind map or flowchart is a part. A helper gets its
//! board's markup, the markup rules, what is wrong on it and a picture of it, and writes the board
//! back whole. `hq-tools-canvas` does the reading, writing and drawing.

use std::path::Path;

use anyhow::Result;
use hq_tool_api::office::SharedSeam;
use hq_tools_canvas::PartView;
use serde_json::{Value, json};

/// Whether `note` is a canvas in one of the owner's folders.
pub(crate) fn is_canvas(vault: &Path, note: &str) -> bool {
    !note
        .split('/')
        .any(|p| p == ".." || p.starts_with(['_', '.']))
        && std::fs::read_to_string(vault.join(note)).is_ok_and(|t| hq_tools_canvas::is_canvas(&t))
}

/// `(key, state, hash)` of each board, as the planner lists parts.
pub(crate) fn listing(vault: &Path, note: &str) -> Result<Vec<(String, String, String)>> {
    Ok(hq_tools_canvas::part_rows(vault, note)?
        .into_iter()
        .map(|r| (r.key, r.state, r.hash))
        .collect())
}

pub(crate) fn brief(note: &str) -> String {
    format!(
        "You are one of several designers on the canvas `{note}`. Call office_part with action claim and note `{note}` (through hq_call): it gives you one board, the markup rules and a short style brief. Write your whole board with action write (markup in `markdown`), look at the picture that comes back, fix what is wrong and write again, then action done. Claim again only if you have time left; when claim says nothing is left, call report_done."
    )
}

fn shown(view: &PartView, mut out: Value) -> Value {
    out["findings"] = json!(view.findings);
    if !view.left_out.is_empty() {
        out["left_out"] = json!(view.left_out);
    }
    if let Some(picture) = &view.picture {
        out[hq_tool_api::pictures::KEY] = json!([picture]);
    }
    out
}

/// The answer to `claim` and `read`.
pub(crate) fn read(vault: &Path, note: &str, key: &str, style: Value) -> Result<(String, Value)> {
    let view = hq_tools_canvas::read_part(vault, note, key)?;
    let out = json!({
        "part": key,
        "style": style,
        "markup": view.markup,
        "state": view.row.state,
        "theme": view.theme,
        "accent": view.accent,
    });
    Ok((view.row.hash.clone(), shown(&view, out)))
}

/// What a helper needs once to write markup, added to `claim`.
pub(crate) fn rules(out: &mut Value) {
    out["reference"] = json!(hq_tools_canvas::reference());
    out["next"] = json!(
        "Write your whole board with office_part write (the element in `markdown`, same kind of element, keep its name), then look at the picture, then done."
    );
}

/// The answer to `write`, with the board's new hash.
pub(crate) fn write(
    vault: &Path,
    seam: Option<&SharedSeam>,
    note: &str,
    key: &str,
    markup: &str,
    seen: &str,
    args: &Value,
) -> Result<(String, Value)> {
    let view = hq_tools_canvas::write_part(vault, seam, note, key, markup, seen, args)?;
    let mut out = json!({
        "written": key,
        "next": if view.findings.is_empty() {
            "Look at the picture. Call done when the board is right, or write again."
        } else {
            "Fix the findings and write again, then call done."
        },
    });
    if !view.renamed.is_empty() {
        out["renamed_ids"] = json!(view.renamed);
    }
    Ok((view.row.hash.clone(), shown(&view, out)))
}

#[cfg(test)]
#[path = "fanout_canvas_tests.rs"]
mod tests;
