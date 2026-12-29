//! A note as it should read in a shared snapshot (a PDF or a PNG): the suite's typed blocks
//! written out in words and tables, because the document exporter knows nothing of hqmd and would
//! draw a `tile` or a `plot` as a code block.
//!
//! - a `tile` becomes a labelled number (`**Stock value:** UGX 213,000`);
//! - a `plot` or a `chart` becomes a fenced `chart` block, which the exporter draws as a picture
//!   (bar, line, pie, donut) or, for any chart it cannot draw, writes as a table of the values;
//! - a `sheet` becomes a table of its calculated values;
//! - a `comment` is left out, so a shared file carries no review notes.
//!
//! Everything else in the note is returned as written, so the exporter's own preparation
//! (wiki links, callouts, pictures) still applies to the result.

use std::path::Path;

use anyhow::{Context, Result};
use hq_suite_md::{BlockType, Document, NodeKind};
use hq_suite_store::SuitePaths;

/// Most blocks of one kind that are calculated for a snapshot, so a hostile note cannot make a
/// share do unbounded work.
const MAX_BLOCKS_PER_KIND: usize = 100;
/// Most rows and columns of a sheet written into a snapshot.
const MAX_SHEET_ROWS: u32 = 200;
const MAX_SHEET_COLS: u32 = 20;

/// The note's text for a snapshot, and one line saying what the snapshot kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    /// The whole note, frontmatter included, with its typed blocks written out.
    pub text: String,
    pub fidelity: String,
    /// The note has a sheet, so a PDF of it is printed on pages on their side.
    pub landscape: bool,
}

/// Escapes one table cell: no pipes, no line breaks.
fn cell(s: &str) -> String {
    s.replace('|', "\\|").replace(['\n', '\r'], " ")
}

/// A table with the columns in `right` lined up on their last digit.
fn table(header: &[String], rows: &[Vec<String>], right: &[bool]) -> String {
    let width = header.len().max(1);
    let mut out = format!(
        "| {} |\n|{}\n",
        header
            .iter()
            .map(|h| cell(h))
            .collect::<Vec<_>>()
            .join(" | "),
        (0..width)
            .map(|c| {
                if right.get(c) == Some(&true) {
                    "---:|"
                } else {
                    "---|"
                }
            })
            .collect::<String>()
    );
    for r in rows {
        let mut cells: Vec<String> = r.iter().map(|c| cell(c)).collect();
        cells.resize(width, String::new());
        out.push_str(&format!("| {} |\n", cells.join(" | ")));
    }
    out.trim_end().to_string()
}

/// A chart in the format of `docs/CHART_BLOCKS.md` as a fenced `chart` block on one line, and
/// whether the exporter will draw it (otherwise it writes the table). `None` when the data is not
/// a chart at all.
fn chart_fence(chart: &serde_json::Value) -> Option<(String, bool)> {
    let one_line = serde_json::to_string(chart).ok()?;
    let parsed = hq_export::chart::Chart::parse(&one_line)?;
    Some((format!("```chart\n{one_line}\n```"), parsed.drawable()))
}

fn count(drawn: &mut usize, tabled: &mut usize, is_drawn: bool) {
    if is_drawn {
        *drawn += 1;
    } else {
        *tabled += 1;
    }
}

/// A note that could not be drawn says why, in one sentence, instead of failing the share.
fn unavailable(what: &str, e: &anyhow::Error) -> String {
    format!("*{what} could not be shown: {e}*")
}

/// The sheet at `index` as a table of calculated values, in windows of the sheet view.
fn sheet_table(vault: &Path, note: &str, index: usize) -> Result<String> {
    let first = crate::sheets::view_for_print(vault, note, index, 0, 0)?;
    let rows_wanted = first.row_count.min(MAX_SHEET_ROWS);
    let cols_wanted = first.col_count.min(MAX_SHEET_COLS);
    let mut grid: Vec<Vec<String>> = vec![Vec::new(); rows_wanted as usize];
    // Per column: has it a figure under the header, and has it any words there.
    let mut figures = vec![(false, false); cols_wanted as usize];
    let mut col0 = 0;
    while col0 < cols_wanted {
        let mut row0 = 0;
        while row0 < rows_wanted {
            let w = crate::sheets::view_for_print(vault, note, index, row0, col0)?;
            for (r, row) in w.rows.iter().enumerate() {
                let at = row0 as usize + r;
                if at < grid.len() {
                    for (c, cell) in row.iter().enumerate().filter(|_| at > 0) {
                        let date = w.columns.get(c).is_some_and(|k| k.kind == "date");
                        if let Some(seen) = figures.get_mut(col0 as usize + c) {
                            seen.0 |= cell.number && !date;
                            seen.1 |= !cell.number && !cell.text.trim().is_empty() && !cell.formula;
                        }
                    }
                    // A figure stays on one line: "UGX 12,100,000" must not break after "UGX".
                    grid[at].extend(row.iter().map(|c| {
                        if c.number {
                            c.text.replace(' ', "\u{a0}")
                        } else {
                            c.text.clone()
                        }
                    }));
                }
            }
            row0 += crate::sheets::MAX_ROWS;
        }
        col0 += crate::sheets::MAX_COLS;
    }
    let mut rows = grid.into_iter();
    let header = rows.next().unwrap_or_default();
    let mut body: Vec<Vec<String>> = rows.collect();
    // The closing line of a ledger reads as one, as it does in the workbook.
    for row in body
        .iter_mut()
        .filter(|r| hq_suite_xlsx::is_total_row(r.as_slice()))
    {
        for c in row
            .iter_mut()
            .filter(|c| !c.trim().is_empty() && !c.contains('*'))
        {
            *c = format!("**{}**", c.trim());
        }
    }
    let right: Vec<bool> = figures.iter().map(|(n, words)| *n && !words).collect();
    let mut out = format!(
        "**{}**\n\n{}",
        first.name.replace('*', ""),
        table(&header, &body, &right)
    );
    if first.row_count > MAX_SHEET_ROWS || first.col_count > MAX_SHEET_COLS {
        out.push_str(&format!(
            "\n\n*Showing the first {rows_wanted} rows and {cols_wanted} columns of {} by {}.*",
            first.row_count, first.col_count
        ));
    }
    Ok(out)
}

/// Writes the note at `note` (vault-relative) as snapshot text. See the module comment.
pub fn prepare(vault: &Path, note: &str) -> Result<Prepared> {
    let file = SuitePaths::new(vault).resolve(note)?;
    let text = std::fs::read_to_string(&file).with_context(|| format!("{note} cannot be read"))?;
    let doc = Document::parse(&text);
    let (mut tiles, mut plots, mut sheets, mut comments) = (0, 0, 0, 0);
    let (mut drawn, mut tabled) = (0usize, 0usize);
    let (mut missing, mut capped) = (0usize, false);
    let mut out = String::from(doc.frontmatter());
    let mut wrote = false;
    let mut first_lead: Option<&str> = None;
    for (idx, node) in doc.nodes().iter().enumerate() {
        first_lead.get_or_insert(node.lead());
        let replacement: Option<String> = match node.kind() {
            NodeKind::Typed(BlockType::Comment) => {
                comments += 1;
                continue;
            }
            NodeKind::Typed(BlockType::Tile) => {
                let i = tiles;
                tiles += 1;
                if i >= MAX_BLOCKS_PER_KIND {
                    capped = true;
                    continue;
                }
                Some(match crate::sheets::tile(vault, note, i) {
                    Ok(t) => format!("**{}:** {}", t.label.replace('*', ""), t.text),
                    Err(e) => {
                        missing += 1;
                        unavailable("A number", &e)
                    }
                })
            }
            NodeKind::Typed(BlockType::Plot) => {
                let i = plots;
                plots += 1;
                if i >= MAX_BLOCKS_PER_KIND {
                    capped = true;
                    continue;
                }
                Some(
                    match crate::sheets::plot(vault, note, i).and_then(|j| {
                        let v: serde_json::Value = serde_json::from_str(&j)?;
                        chart_fence(&v).context("the chart has no data")
                    }) {
                        Ok((t, is_drawn)) => {
                            count(&mut drawn, &mut tabled, is_drawn);
                            t
                        }
                        Err(e) => {
                            missing += 1;
                            unavailable("A chart", &e)
                        }
                    },
                )
            }
            NodeKind::Typed(BlockType::Chart) => {
                let body = doc
                    .typed(idx)
                    .and_then(Result::ok)
                    .map(|b| b.body)
                    .unwrap_or_default();
                Some(
                    match serde_json::from_str::<serde_json::Value>(&body)
                        .ok()
                        .and_then(|v| chart_fence(&v))
                    {
                        Some((t, is_drawn)) => {
                            count(&mut drawn, &mut tabled, is_drawn);
                            t
                        }
                        None => {
                            missing += 1;
                            "*A chart could not be shown: its data is not readable.*".to_string()
                        }
                    },
                )
            }
            NodeKind::Typed(BlockType::Sheet) => {
                let i = sheets;
                sheets += 1;
                if i >= MAX_BLOCKS_PER_KIND {
                    capped = true;
                    continue;
                }
                Some(match sheet_table(vault, note, i) {
                    Ok(t) => t,
                    Err(e) => {
                        missing += 1;
                        unavailable("A sheet", &e)
                    }
                })
            }
            _ => None,
        };
        out.push_str(if wrote {
            node.lead()
        } else {
            first_lead.unwrap_or("")
        });
        out.push_str(replacement.as_deref().unwrap_or(node.src()));
        wrote = true;
    }
    // The exporter ignores trailing blank space, so one newline is enough.
    out.push('\n');

    let mut kept = Vec::new();
    if tiles > 0 {
        kept.push("numbers are shown with their labels".to_string());
    }
    if drawn > 0 {
        kept.push("charts are drawn".to_string());
    }
    if tabled > 0 {
        kept.push(format!(
            "{} too large or of a kind that is not drawn (area, stacked, scatter) shown as a table of values",
            crate::edit_plan::plural(tabled, "chart", "charts")
        ));
    }
    if sheets > 0 {
        kept.push("sheets are shown as tables of calculated values".to_string());
    }
    let mut fidelity = String::from("A fixed-layout copy of the note's text, tables and pictures.");
    if !kept.is_empty() {
        let joined = kept.join("; ");
        let mut chars = joined.chars();
        let head: String = chars
            .next()
            .map(|c| c.to_uppercase().collect())
            .unwrap_or_default();
        fidelity.push_str(&format!(" {head}{}.", chars.as_str()));
    }
    if comments > 0 {
        fidelity.push_str(" Review comments are left out.");
    }
    if missing > 0 {
        fidelity.push_str(&format!(
            " {} could not be calculated, and the file says so.",
            crate::edit_plan::plural(missing, "item", "items")
        ));
    }
    if capped {
        fidelity.push_str(&format!(
            " Only the first {MAX_BLOCKS_PER_KIND} blocks of each kind are included."
        ));
    }
    Ok(Prepared {
        text: out,
        fidelity,
        landscape: sheets > 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTE: &str = "---\ntitle: Shop dashboard\nsuite_kind: dashboard\n---\n# Shop dashboard\n\n```sheet name=Stock types=\"text,int,ugx,ugx\"\n| item | qty | price | total |\n|---|---|---|---|\n| Sugar | 40 | 4200 | =B2*C2 |\n| Salt | 25 | 1800 | =B3*C3 |\n```\n\n```tile from=\"D2:D3\" fn=sum label=\"Stock value\" format=ugx\n```\n\n```plot type=bar from=\"A1:D3\" x=item y=total title=\"Value by item\"\n```\n\n```comment on=0123456789ab by=Sam\nPrivate review note.\n```\n\n```tile from=\"Z1:Z2\" fn=sum label=\"Broken\"\n```\n";

    fn vault() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("Notebooks")).unwrap();
        std::fs::write(d.path().join("Notebooks/shop.md"), NOTE).unwrap();
        d
    }

    #[test]
    fn tiles_become_labelled_numbers_plots_and_sheets_become_tables_and_comments_go() {
        let d = vault();
        let p = prepare(d.path(), "Notebooks/shop.md").unwrap();
        assert!(
            p.text.starts_with("---\ntitle: Shop dashboard"),
            "{}",
            p.text
        );
        assert!(
            p.text.contains("**Stock value:** UGX 213,000"),
            "{}",
            p.text
        );
        assert!(p.text.contains("```chart\n{"), "{}", p.text);
        assert!(p.text.contains("\"title\":\"Value by item\""), "{}", p.text);
        assert!(
            p.text
                .contains("| Sugar | 40 | UGX\u{a0}4,200 | UGX\u{a0}168,000 |"),
            // A figure keeps its currency on its own line, and the sheet prints on its side.
            "{}",
            p.text
        );
        assert!(!p.text.contains("Private review note"));
        assert!(
            !p.text.contains("```plot")
                && !p.text.contains("```tile")
                && !p.text.contains("```sheet"),
            "no typed block is left as code: {}",
            p.text
        );
        assert!(p.text.contains("A number could not be shown"), "{}", p.text);
        assert!(p.fidelity.contains("harts are drawn") && p.fidelity.contains("comments"));
        assert!(p.fidelity.contains("1 item could not be calculated"));
        assert!(p.landscape);
    }

    #[test]
    fn phone_numbers_keep_their_zero_figures_line_up_and_a_total_stands_out() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("Notebooks")).unwrap();
        let note = "# Ledger\n\n```sheet name=L types=\"date,text,,ugx\"\n| on | phone | ref | amount |\n|---|---|---|---|\n| 2026-12-01 | 0772000001 | 0012 | -4200 |\n| 2026-12-02 | +256772000002 | 1 | 900 |\n| Total |  |  | =SUM(D2:D3) |\n```\n";
        std::fs::write(d.path().join("Notebooks/l.md"), note).unwrap();
        let p = prepare(d.path(), "Notebooks/l.md").unwrap();
        assert!(p.text.contains("|---|---|---|---:|"), "{}", p.text);
        assert!(
            p.text
                .contains("| 2026-12-01 | 0772000001 | 0012 | UGX\u{a0}-4,200 |"),
            "{}",
            p.text
        );
        assert!(p.text.contains("| +256772000002 |"), "{}", p.text);
        assert!(
            p.text.contains("| **Total** |  |  | **UGX\u{a0}-3,300** |"),
            "{}",
            p.text
        );
        let (csv, _) = crate::author::sheet_bytes(std::path::Path::new("."), note, "csv")
            .unwrap()
            .unwrap();
        let csv = String::from_utf8(csv).unwrap();
        assert!(csv.contains("2026-12-01,0772000001,0012,-4200\n"), "{csv}");
        assert!(csv.contains(",+256772000002,1,900\n"), "{csv}");
    }

    #[test]
    fn a_note_with_no_typed_blocks_is_returned_as_written() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("Notebooks")).unwrap();
        let plain =
            "---\ntitle: Letter\n---\n\n# Letter\n\nDear Sam,\n\n```rust\nfn main() {}\n```\n";
        std::fs::write(d.path().join("Notebooks/l.md"), plain).unwrap();
        let p = prepare(d.path(), "Notebooks/l.md").unwrap();
        assert_eq!(p.text.trim_end(), plain.trim_end());
        assert!(!p.fidelity.contains("comments"));
    }

    /// Pixels of the exporter's first chart colour, which only a drawn bar, line or slice has.
    fn chart_pixels(png: &[u8]) -> usize {
        image::load_from_memory(png)
            .unwrap()
            .to_rgb8()
            .pixels()
            .filter(|p| {
                let [r, g, b] = p.0;
                r.abs_diff(0x1f) < 6 && g.abs_diff(0x77) < 6 && b.abs_diff(0xb4) < 6
            })
            .count()
    }

    fn png_of(vault: &Path, note: &str, text: &str) -> Vec<u8> {
        let abs = hq_convert::note_pdf::resolve_note(vault, note).unwrap();
        hq_export::export_note_text(vault, &abs, text, hq_export::Format::Png, None, &[])
            .unwrap()
            .output
            .bytes
    }

    #[test]
    fn a_dashboard_snapshot_png_draws_its_plot_instead_of_listing_it() {
        let d = vault();
        let p = prepare(d.path(), "Notebooks/shop.md").unwrap();
        let png = png_of(d.path(), "Notebooks/shop.md", &p.text);
        assert!(
            chart_pixels(&png) > 5_000,
            "the bar chart is a filled picture, not a table"
        );
        assert!(p.fidelity.contains("harts are drawn"), "{}", p.fidelity);
        assert!(!p.fidelity.contains("not drawn"), "{}", p.fidelity);
    }

    #[test]
    fn a_chart_block_with_inline_data_is_drawn_and_one_that_cannot_be_drawn_is_a_table() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("Notebooks")).unwrap();
        let line = "{\"type\":\"line\",\"labels\":[\"Mon\",\"Tue\"],\"series\":[{\"name\":\"Sales\",\"values\":[12,18.5]}]}";
        let scatter = "{\"type\":\"scatter\",\"labels\":[\"1\",\"2\"],\"xValues\":[1,2],\"series\":[{\"name\":\"Y\",\"values\":[3,4]}]}";
        let note = format!(
            "# T\n\n```chart\n{line}\n```\n\n```chart\n{scatter}\n```\n\n```chart\n{{broken\n```\n"
        );
        std::fs::write(d.path().join("Notebooks/c.md"), &note).unwrap();
        let p = prepare(d.path(), "Notebooks/c.md").unwrap();
        assert!(p.text.contains("```chart\n{\"labels\""), "{}", p.text);
        assert!(p.text.contains("A chart could not be shown"), "{}", p.text);
        assert!(p.fidelity.contains("harts are drawn"), "{}", p.fidelity);
        assert!(
            p.fidelity
                .contains("1 chart too large or of a kind that is not drawn"),
            "{}",
            p.fidelity
        );
        // The scatter is a table in the file: with it alone there is no drawn colour at all.
        let only_scatter = format!("# T\n\n```chart\n{scatter}\n```\n");
        std::fs::write(d.path().join("Notebooks/s.md"), &only_scatter).unwrap();
        let s = prepare(d.path(), "Notebooks/s.md").unwrap();
        assert_eq!(
            chart_pixels(&png_of(d.path(), "Notebooks/s.md", &s.text)),
            0
        );
        assert!(chart_pixels(&png_of(d.path(), "Notebooks/c.md", &p.text)) > 1_000);
    }
}
