//! What a made file would still need fixed by hand, found from the note before the file is written.
//!
//! The chat has no way to look at a deck or a page, so `office_export` hands the model a short list
//! of the faults a person would see at once: a slide with a wall of bullets, a table too wide to
//! read, a chart that could only be written as a table, text left as a placeholder. The model
//! fixes the note and exports again. Nothing here looks at the file, calls a model or leaves the
//! device, and a clean note returns an empty list.

use hq_export::doc::{Block, Document, plain_text};
use hq_suite_slides::{Deck, Item, Run};

/// Most warnings one export lists.
const MAX: usize = 6;
/// More bullets than this on a slide, or more words, and it is a page of text.
const MAX_BULLETS: usize = 7;
const MAX_WORDS: usize = 80;
/// A table with more columns or rows than this is too small to read on a slide.
const MAX_SLIDE_COLUMNS: usize = 7;
const MAX_SLIDE_ROWS: usize = 9;
/// A table with more columns than this prints at a size nobody reads on a page or a phone.
const MAX_PAGE_COLUMNS: usize = 8;
/// A document this long with no headings is one block of text.
const HEADINGLESS_WORDS: usize = 350;

fn words(runs: &[Run]) -> usize {
    runs.iter().map(|r| r.text.split_whitespace().count()).sum()
}

fn push(out: &mut Vec<String>, more: &mut usize, line: String) {
    if out.len() < MAX {
        out.push(line);
    } else {
        *more += 1;
    }
}

fn finish(mut out: Vec<String>, more: usize) -> Vec<String> {
    if more > 0 {
        out.push(format!("{more} more like these."));
    }
    out
}

/// The one word a section holds while it is still being written. A note is built in front of the
/// owner (`office_create` with the outline, then one `office_edit` per section), and each section
/// not yet written says `_drafting_`; the check then refuses a note that still has one.
pub const DRAFTING: &str = "drafting";

/// Whether any line, or any table cell, of the note is only the drafting word (`_drafting_`,
/// `*Drafting...*`, `drafting`).
pub(crate) fn has_drafting_mark(text: &str) -> bool {
    text.lines().any(|line| {
        line.split('|').any(|piece| {
            piece
                .trim()
                .trim_matches(|c: char| {
                    matches!(c, '_' | '*' | '.' | '\u{2026}' | '(' | ')') || c.is_whitespace()
                })
                .eq_ignore_ascii_case(DRAFTING)
        })
    })
}

/// Placeholder text still in a note: a template's `TBD`, `Lorem ipsum`, `[insert ...]`, a section
/// still marked `_drafting_`.
pub fn placeholders(text: &str) -> Option<String> {
    if has_drafting_mark(text) {
        return Some(
            "A section is still marked `_drafting_`: write it, or remove the section.".into(),
        );
    }
    let lower = text.to_lowercase();
    if lower.contains("lorem ipsum") {
        return Some("Placeholder text (\"Lorem ipsum\") is still in the note.".into());
    }
    if lower.contains("[insert") || lower.contains("[your ") || lower.contains("[name]") {
        return Some("A bracketed placeholder (\"[insert ...]\") is still in the note.".into());
    }
    for token in ["tbd", "todo", "xxx"] {
        let found = lower
            .split(|c: char| !c.is_alphanumeric())
            .any(|w| w == token);
        if found {
            return Some(format!(
                "\"{}\" is still in the note: fill it in or say it is not known yet.",
                token.to_uppercase()
            ));
        }
    }
    None
}

/// A diagram written as code (a `mermaid` block and its kind), which no exporter draws: the file
/// would show the source to whoever opens it.
pub fn diagrams(text: &str) -> Option<String> {
    let kind = text.lines().find_map(|line| {
        let lang = line.trim_start().strip_prefix("```")?.trim();
        let lang = lang.split_whitespace().next()?;
        ["mermaid", "plantuml", "graphviz", "dot"]
            .into_iter()
            .find(|k| lang.eq_ignore_ascii_case(k))
    })?;
    Some(format!(
        "A `{kind}` diagram is not drawn: the file shows its code. Replace it with a `chart` block, a table, a list of steps or a picture."
    ))
}

/// The note's brand colour when white text would be hard to read on it: headings, table headers
/// and the title slide all put white on the accent.
pub fn accent(text: &str) -> Option<String> {
    let doc = hq_suite_md::Document::parse(text);
    let (meta, _) = hq_suite_md::SuiteMeta::read(doc.frontmatter());
    let hex = meta.accent?;
    (hq_export::contrast_with_white(&hex) < 3.0).then(|| {
        format!("The brand colour #{hex} is too light for white text on it (table headers, the title slide). Pick a darker colour.")
    })
}

/// Faults in a deck, slide by slide (the title card is slide 1).
pub fn deck(deck: &Deck) -> Vec<String> {
    let (mut out, mut more) = (Vec::new(), 0);
    for name in &deck.unknown_layouts {
        push(
            &mut out,
            &mut more,
            format!("The layout \"{name}\" does not exist, so that slide uses the plain one."),
        );
    }
    for problem in &deck.look_problems {
        push(&mut out, &mut more, problem.clone());
    }
    if deck.cards.is_empty() {
        push(
            &mut out,
            &mut more,
            "The deck has no slides after the title: start each slide with a `## ` heading.".into(),
        );
    }
    for (i, card) in deck.cards.iter().enumerate() {
        let n = i + 2;
        let title = if card.title.chars().count() > 30 {
            format!("{}...", card.title.chars().take(30).collect::<String>())
        } else {
            card.title.clone()
        };
        let items: Vec<&Item> = card.columns.iter().flatten().collect();
        let bullets = items
            .iter()
            .filter(|it| matches!(it, Item::Bullet { .. } | Item::Number { .. }))
            .count();
        let total_words: usize = items
            .iter()
            .map(|it| match it {
                Item::Bullet { runs, .. } | Item::Number { runs, .. } => words(runs),
                Item::Paragraph(runs) => words(runs),
                _ => 0,
            })
            .sum();
        if items.is_empty() {
            push(
                &mut out,
                &mut more,
                format!("Slide {n} (\"{title}\") has a title and nothing under it."),
            );
        }
        if bullets > MAX_BULLETS {
            push(
                &mut out,
                &mut more,
                format!(
                    "Slide {n} (\"{title}\") has {bullets} bullets. Cut it to {MAX_BULLETS} or split it in two."
                ),
            );
        } else if total_words > MAX_WORDS {
            push(
                &mut out,
                &mut more,
                format!(
                    "Slide {n} (\"{title}\") has about {total_words} words. A slide is read in seconds: keep it under {MAX_WORDS}."
                ),
            );
        }
        for it in &items {
            if let Item::Table(rows) = it {
                if let Some((header, body)) = rows.split_first() {
                    for line in crate::totals::table(header, body, &format!("Slide {n}")) {
                        push(&mut out, &mut more, line);
                    }
                }
                let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
                if cols > MAX_SLIDE_COLUMNS || rows.len() > MAX_SLIDE_ROWS {
                    push(
                        &mut out,
                        &mut more,
                        format!(
                            "Slide {n} (\"{title}\") has a table of {cols} columns and {} rows, which is small to read on a slide. Keep the columns that matter or split it.",
                            rows.len()
                        ),
                    );
                }
            }
        }
    }
    finish(out, more)
}

/// Faults in a document from its markdown body.
pub fn doc(title: &str, body: &str) -> Vec<String> {
    let (mut out, mut more) = (Vec::new(), 0);
    let parsed = Document::from_markdown(title, body);
    let mut headings = 0;
    let mut total_words = 0;
    let mut under = String::new();
    for block in &parsed.blocks {
        if let Block::Table(t) = block {
            let text = |cells: &[Vec<hq_export::doc::Inline>]| -> Vec<String> {
                cells.iter().map(|c| plain_text(c)).collect()
            };
            let rows: Vec<Vec<String>> = t.rows.iter().map(|r| text(r)).collect();
            let place = match under.as_str() {
                "" => "A table".to_string(),
                h => format!("The table under \"{h}\""),
            };
            for line in crate::totals::table(&text(&t.header), &rows, &place) {
                push(&mut out, &mut more, line);
            }
        }
        match block {
            Block::Heading { level, content } if *level > 1 => {
                headings += 1;
                under = plain_text(content);
            }
            Block::Paragraph(inlines) => {
                let words = plain_text(inlines);
                if words.trim_start().starts_with('|') && words.matches('|').count() >= 3 {
                    push(
                        &mut out,
                        &mut more,
                        "A table did not come out as a table: it needs a `|---|---|` line under its header row.".into(),
                    );
                }
                total_words += words.split_whitespace().count();
            }
            Block::Table(t) if t.columns() > MAX_PAGE_COLUMNS => push(
                &mut out,
                &mut more,
                format!(
                    "A table has {} columns, too many to read on a page or a phone. Keep the columns that matter or split it.",
                    t.columns()
                ),
            ),
            Block::Chart(c) if !c.drawable() => push(
                &mut out,
                &mut more,
                format!(
                    "The chart \"{}\" cannot be drawn (area, stacked, scatter or too many points), so it is written as a table. Use a bar, line, pie or donut chart.",
                    c.title.as_deref().unwrap_or("untitled")
                ),
            ),
            _ => {}
        }
    }
    if headings == 0 && total_words > HEADINGLESS_WORDS {
        push(
            &mut out,
            &mut more,
            format!(
                "The document is about {total_words} words with no headings. Add `##` sections so it can be skimmed."
            ),
        );
    }
    finish(out, more)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_section_still_marked_drafting_is_a_placeholder_in_prose_a_slide_or_a_cell() {
        for text in [
            "## Costs\n\n_drafting_\n",
            "## Costs\n\n*Drafting...*\n",
            "## Costs\n\nDrafting\n",
            "| Item | Note |\n|---|---|\n| Sugar | _drafting_ |\n",
        ] {
            let found = placeholders(text).unwrap_or_default();
            assert!(found.contains("drafting"), "{text:?}: {found}");
        }
        // A sentence that merely uses the word is not a marker.
        assert_eq!(
            placeholders("## Plan\n\nThe drafting of the lease took a week.\n"),
            None
        );
    }

    use super::*;

    fn d(md: &str) -> Deck {
        Deck::from_markdown("Deck", md)
    }

    #[test]
    fn a_clean_deck_and_a_clean_document_have_no_warnings() {
        assert!(deck(&d("## One\n\n- a\n- b\n\n## Two\n\nA short line.\n")).is_empty());
        assert!(
            doc(
                "T",
                "## Intro\n\nHello there.\n\n| a | b |\n|---|---|\n| 1 | 2 |\n"
            )
            .is_empty()
        );
    }

    #[test]
    fn a_wall_of_bullets_words_an_empty_slide_and_a_wide_table_are_named_by_slide() {
        let bullets: String = (0..9).map(|i| format!("- point {i}\n")).collect();
        let wall = "word ".repeat(90);
        let wide = "| a | b | c | d | e | f | g | h |\n|---|---|---|---|---|---|---|---|\n| 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 |\n";
        let md =
            format!("## Many\n\n{bullets}\n## Wall\n\n{wall}\n\n## Empty\n\n## Wide\n\n{wide}");
        let w = deck(&d(&md));
        assert_eq!(w.len(), 4, "{w:?}");
        assert!(w[0].contains("Slide 2") && w[0].contains("9 bullets"));
        assert!(w[1].contains("Slide 3") && w[1].contains("words"));
        assert!(w[2].contains("Slide 4") && w[2].contains("nothing under it"));
        assert!(w[3].contains("Slide 5") && w[3].contains("8 columns"));
    }

    #[test]
    fn a_flood_of_warnings_is_capped_with_a_count() {
        let md: String = (0..12).map(|i| format!("## Empty {i}\n\n")).collect();
        let w = deck(&d(&md));
        assert_eq!(w.len(), MAX + 1);
        assert!(w[MAX].contains("6 more"));
    }

    #[test]
    fn an_undrawable_chart_a_wide_table_and_a_headingless_wall_are_named() {
        let area = "```chart\n{\"type\":\"area\",\"title\":\"Sales\",\"labels\":[\"a\",\"b\"],\"series\":[{\"name\":\"T\",\"values\":[1,2]}]}\n```\n";
        let w = doc("T", area);
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(w[0].contains("\"Sales\"") && w[0].contains("table"));
        let wide = "| a | b | c | d | e | f | g | h | i |\n|---|---|---|---|---|---|---|---|---|\n| 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 |\n";
        assert!(doc("T", wide)[0].contains("9 columns"));
        let long = format!("{}\n", "word ".repeat(400));
        assert!(doc("T", &long)[0].contains("no headings"));
    }

    #[test]
    fn a_diagram_written_as_code_is_named_and_ordinary_code_is_not() {
        let found = diagrams("## Flow\n\n```mermaid\ngraph TD; A-->B\n```\n").unwrap();
        assert!(found.contains("`mermaid` diagram"), "{found}");
        assert!(diagrams("```rust\nlet dot = 1;\n```\n").is_none());
        assert!(diagrams("Mermaid is a tool.\n").is_none());
    }

    #[test]
    fn placeholder_text_is_found_as_a_word_and_not_inside_another() {
        assert!(placeholders("Price: TBD").is_some());
        assert!(placeholders("Lorem ipsum dolor").is_some());
        assert!(placeholders("[insert client name]").is_some());
        assert!(placeholders("The tbdx and mastodon notes").is_none());
        assert!(placeholders("A normal note.").is_none());
    }
}
