//! The canvas tools. `canvas` writes and changes the markup in a vault note and exports pictures;
//! `canvas_look` shows what it looks like and what is wrong with it. The drawing is `hq-canvas`.
//! `layout_study` compares options before they are built or bought; the sums are `hq-study`.

mod look;
mod note;
mod shared;
mod study;
mod write;

use std::path::PathBuf;

use anyhow::{Context, Result};
use async_trait::async_trait;
use hq_tool_api::office::SharedSeam;
use hq_tool_api::registry::HqTool;
use serde_json::{Value, json};

pub use look::{Pages, mesh, model_pages, pages};
pub use note::is_canvas;
pub use shared::{PartRow, PartView, part_rows, read_part, write_part};

/// The markup rules and icon names, for a writer who cannot call `canvas`.
pub fn reference() -> String {
    let icons: Vec<&str> = hq_canvas::icon_names().collect();
    format!("{}\nIcons: {}\n", hq_canvas::REFERENCE, icons.join(" "))
}

/// Enough markup to draw a diagram at once, without `help`. Handed over when the tool loads, and
/// cut at 280 characters.
const QUICK_DIAGRAM: &str = r#"A diagram needs no `help`: `draw` a title and <flow><step id="a" shape="decision">Paid?</step><step id="b">Ship</step><link from="a" to="b" label="yes"/></flow>, or <mindmap><node text="Topic"><node text="Idea"/></node></mindmap>. Short words; it shows in your reply."#;

/// The category both tools are listed under.
const CATEGORY: &str = "creative";

/// The canvas tools over the vault at `vault`. With a `seam`, writes to a note are locked, keep
/// the text they replace and record who made them.
pub fn create_canvas_tools(vault: PathBuf, seam: Option<SharedSeam>) -> Vec<Box<dyn HqTool>> {
    vec![
        Box::new(CanvasTool {
            vault: vault.clone(),
            seam: seam.clone(),
        }),
        Box::new(CanvasLookTool {
            vault: vault.clone(),
        }),
        Box::new(study::StudyTool { vault, seam }),
    ]
}

fn text<'a>(args: &'a Value, name: &str) -> Result<&'a str> {
    args.get(name)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .with_context(|| format!("`{name}` is required"))
}

struct CanvasTool {
    vault: PathBuf,
    seam: Option<SharedSeam>,
}

#[async_trait]
impl HqTool for CanvasTool {
    fn name(&self) -> &str {
        "canvas"
    }

    fn search_hint(&self) -> Option<&str> {
        Some(
            "Draw a picture into your reply: flow, plan, mind map, screen mockup, diagram. Design UI/UX wireframes, bar line and donut charts, tables, timelines, roadmaps, flowcharts, sequence diagrams, posters, brainstorm boards, 3D models; export PNG JPG SVG, STL GLB for 3D printing",
        )
    }

    fn description(&self) -> &str {
        "HQ's canvas, for showing what words say badly: a branching plan or process, how parts \
         connect, a mind map, a screen to build, charts, timelines, posters, 3D models. You write \
         markup, never coordinates; kept in a vault note. `draw` and `edit` put the picture in your \
         reply. Actions: `help` (the markup, for anything past a simple diagram), `draw` (path or \
         title, markup), `read` (path, id?), `edit` (path, changes by element id; `copy` a board to \
         try a variant), `export` (only for a file to share, or stl/glb). HTML habits are read as the nearest \
         part. Findings and `left_out` say what to fix. Agents can share a canvas: `edit` by id is \
         safe, and helpers each take a board with `office_part`."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "required": ["action"],
            "properties": {
                "action": { "type": "string", "enum": ["help", "draw", "read", "edit", "export"] },
                "path": { "type": "string", "description": "The canvas note, vault-relative. draw picks Notebooks/Design/<title>.md without one." },
                "title": { "type": "string", "description": "draw: the title of a new canvas." },
                "if_hash": { "type": "string", "description": "The note's hash from your last draw, edit or look: refused if it changed since. Needed to draw over a canvas." },
                "id": { "type": "string", "description": "read: one element; without it, the whole canvas." },
                "markup": { "type": "string", "description": "draw: the whole canvas (see help). Replaces the note's canvas." },
                "changes": {
                    "type": "array",
                    "description": "edit: applied in order.",
                    "items": {
                        "type": "object",
                        "required": ["op", "id"],
                        "properties": {
                            "op": { "type": "string", "enum": ["replace", "remove", "append", "before", "after", "set", "text", "copy", "move"] },
                            "id": { "type": "string" },
                            "markup": { "type": "string" },
                            "text": { "type": "string" },
                            "attrs": { "type": "object", "description": "set: attribute values; null removes one." },
                            "into": { "type": "string", "description": "copy, move: the id to go inside." },
                            "before": { "type": "string", "description": "copy, move: the id to go before." },
                            "after": { "type": "string", "description": "copy, move: the id to go after. A copy goes after its original unless placed." }
                        }
                    }
                },
                "show": { "type": "boolean", "description": "draw, edit: put the picture in your reply. Default yes for up to four boards." },
                "format": { "type": "string", "enum": ["png", "jpg", "svg", "stl", "glb"], "description": "export: default png. stl (to print) and glb (with colours) are for a 3D model." },
                "board": { "type": "string", "description": "export: a board's name or id, `all` (default, one file each) or `sheet` (the whole canvas in one)." },
                "scale": { "type": "number", "description": "export: pixels per unit; default is sharp." }
            }
        })
    }

    fn category(&self) -> &str {
        CATEGORY
    }

    fn behavioral_prompt(&self) -> Option<&str> {
        Some(QUICK_DIAGRAM)
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let (vault, seam) = (self.vault.clone(), self.seam.clone());
        tokio::task::spawn_blocking(move || write::run(&vault, seam.as_ref(), &args)).await?
    }
}

struct CanvasLookTool {
    vault: PathBuf,
}

#[async_trait]
impl HqTool for CanvasLookTool {
    fn name(&self) -> &str {
        "canvas_look"
    }

    fn search_hint(&self) -> Option<&str> {
        Some("See a canvas design, mockup, mind map or flowchart: pictures, element ids, problems")
    }

    fn description(&self) -> &str {
        "Look at a canvas note made with `canvas`: the elements with their ids and sizes, the \
         problems found (text cut off, things off the board, low contrast, targets too small to \
         tap) and pictures of up to four boards. Give `board` to see one board closely."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "required": ["path"],
            "properties": {
                "path": { "type": "string", "description": "The canvas note, vault-relative." },
                "board": { "type": "string", "description": "One board, by name or id." }
            }
        })
    }

    fn category(&self) -> &str {
        CATEGORY
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let vault = self.vault.clone();
        tokio::task::spawn_blocking(move || look::run(&vault, &args)).await?
    }
}

#[cfg(test)]
mod study_tests;
#[cfg(test)]
mod tests;
