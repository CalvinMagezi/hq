//! A note's headings and the text under each: the outline, reading one section, adding to it and
//! replacing it.
//!
//! One reading of what a heading is serves all of them and the health check: one to six `#` and a
//! space, outside code. A `# comment` in a code block or a `#tag` on its own line is text, so
//! replacing a section never stops half way through a block of commands.

use crate::links::{is_closing_fence, opening_fence};

/// A heading as it stands in the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Heading<'a> {
    pub level: usize,
    pub title: &'a str,
    /// Its line, counted from 0.
    pub line: usize,
}

/// The headings of a note body, in order.
pub(crate) fn headings(content: &str) -> impl Iterator<Item = Heading<'_>> {
    let mut fence: Option<(u8, usize)> = None;
    content.lines().enumerate().filter_map(move |(line, text)| {
        if let Some((ch, len)) = fence {
            if is_closing_fence(text, ch, len) {
                fence = None;
            }
            return None;
        }
        fence = opening_fence(text);
        if fence.is_some() {
            return None;
        }
        let (level, title) = heading_of(text)?;
        Some(Heading { level, title, line })
    })
}

/// The level and title of a heading line. A closing run of `#` is not part of the title.
fn heading_of(line: &str) -> Option<(usize, &str)> {
    let text = line.trim_start();
    let level = text.bytes().take_while(|b| *b == b'#').count();
    let rest = &text[level..];
    if !(1..=6).contains(&level) || !rest.starts_with([' ', '\t']) {
        return None;
    }
    let title = rest.trim();
    let title = match title.trim_end_matches('#') {
        open if open.is_empty() || open.ends_with([' ', '\t']) => open.trim_end(),
        _ => title,
    };
    (!title.is_empty()).then_some((level, title))
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct NoteHeading {
    pub level: usize,
    pub title: String,
    pub start_line: usize,
    pub end_line: usize,
    pub line_count: usize,
    pub char_count: usize,
    pub snippet: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct NoteSection {
    pub heading: String,
    pub level: usize,
    pub start_line: usize,
    pub end_line: usize,
    pub content: String,
    /// Titles of the headings below this one, whose text is not in `content`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub subsections: Vec<String>,
}

/// Every heading with its own text: from the heading to the next one of any level.
pub(crate) fn extract_outline(content: &str) -> Vec<NoteHeading> {
    let lines: Vec<&str> = content.lines().collect();
    let found: Vec<Heading<'_>> = headings(content).collect();
    found
        .iter()
        .enumerate()
        .map(|(i, h)| {
            let end_line = found.get(i + 1).map_or(lines.len(), |next| next.line);
            let own = &lines[h.line..end_line];
            NoteHeading {
                level: h.level,
                title: h.title.to_string(),
                start_line: h.line + 1,
                end_line,
                line_count: own.len(),
                char_count: own.iter().map(|l| l.len() + 1).sum(),
                snippet: own
                    .iter()
                    .skip(1)
                    .map(|l| l.trim())
                    .find(|l| !l.is_empty())
                    .unwrap_or_default()
                    .to_string(),
            }
        })
        .collect()
}

/// A heading's title as a caller names it, with or without its `#` marks.
fn title_key(asked: &str) -> String {
    asked.trim().trim_start_matches('#').trim().to_lowercase()
}

/// Where the first heading called `target` is in the outline, any case.
fn find_heading(outline: &[NoteHeading], target: &str) -> Option<usize> {
    let key = title_key(target);
    outline.iter().position(|h| h.title.to_lowercase() == key)
}

/// Read a specific section by heading title: its own text, and the names of the headings below it.
pub(crate) fn read_section(content: &str, target_heading: &str) -> Option<NoteSection> {
    let outline = extract_outline(content);
    let at = find_heading(&outline, target_heading)?;
    let target = &outline[at];
    let lines: Vec<&str> = content.lines().collect();
    Some(NoteSection {
        heading: target.title.clone(),
        level: target.level,
        start_line: target.start_line,
        end_line: target.end_line,
        content: lines[(target.start_line - 1)..target.end_line].join("\n"),
        subsections: outline[at + 1..]
            .iter()
            .take_while(|h| h.level > target.level)
            .map(|h| h.title.clone())
            .collect(),
    })
}

/// The byte offset at which line `n` (counted from 0) starts, or the end of the text.
fn line_offset(content: &str, n: usize) -> usize {
    content.split_inclusive('\n').take(n).map(str::len).sum()
}

/// `text` without the blank lines before and after it. The first line keeps its indent, so a
/// nested list item stays nested.
fn without_blank_edges(text: &str) -> &str {
    let mut rest = text;
    while let Some((line, after)) = rest.split_once('\n') {
        if !line.trim().is_empty() {
            break;
        }
        rest = after;
    }
    rest.trim_end()
}

/// `head`, `block` and `tail` as one text, `block` on lines of its own.
fn splice(head: &str, block: &str, tail: &str) -> String {
    let mut out = String::with_capacity(head.len() + block.len() + tail.len() + 2);
    out.push_str(head);
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(block);
    out.push('\n');
    out.push_str(tail);
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

/// What [`append_to_note`] made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Appended {
    pub content: String,
    /// The note had no such heading, so it was added at the end with the text under it.
    pub heading_added: bool,
}

/// Append to a note body: at the end, or at the end of the text under `heading`.
///
/// A heading the note does not have is added at the end. Dropping the text at the end without it
/// would leave the words under whatever section happens to be last.
pub(crate) fn append_to_note(content: &str, extra: &str, heading: Option<&str>) -> Appended {
    let extra = without_blank_edges(extra);
    let kept = |content: String| Appended {
        content,
        heading_added: false,
    };
    if extra.is_empty() {
        return kept(content.to_string());
    }
    let at_end = |block: &str| {
        let body = content.trim_end();
        if body.is_empty() {
            format!("{block}\n")
        } else {
            format!("{body}\n\n{block}\n")
        }
    };
    let Some(asked) = heading.filter(|h| !title_key(h).is_empty()) else {
        return kept(at_end(extra));
    };
    let outline = extract_outline(content);
    let Some(at) = find_heading(&outline, asked) else {
        let asked = asked.trim();
        let line = match heading_of(asked) {
            Some(_) => asked.to_string(),
            None => format!("## {}", asked.trim_start_matches('#').trim()),
        };
        return Appended {
            content: at_end(&format!("{line}\n{extra}")),
            heading_added: true,
        };
    };
    let section = &outline[at];
    let lines: Vec<&str> = content.lines().collect();
    let after = (section.start_line..section.end_line)
        .rev()
        .find(|i| !lines[*i].trim().is_empty())
        .map_or(section.start_line, |i| i + 1);
    let cut = line_offset(content, after);
    kept(splice(&content[..cut], extra, &content[cut..]))
}

/// Replace the text under a heading. The heading, the blank lines around the text and everything
/// outside the section stay byte for byte. New text that repeats the heading as its first line
/// does not leave the note with two of it.
pub(crate) fn patch_section(
    content: &str,
    target_heading: &str,
    new_body: &str,
) -> anyhow::Result<String> {
    let outline = extract_outline(content);
    let at = find_heading(&outline, target_heading)
        .ok_or_else(|| anyhow::anyhow!("Heading '{}' not found in note", target_heading))?;
    let section = &outline[at];

    let start = line_offset(content, section.start_line);
    let end = line_offset(content, section.end_line);
    let (own, tail) = (&content[start..end], &content[end..]);
    let blank = |l: &&str| l.trim().is_empty();
    let lead: usize = own
        .split_inclusive('\n')
        .take_while(blank)
        .map(str::len)
        .sum();
    let gap: usize = own[lead..]
        .split_inclusive('\n')
        .rev()
        .take_while(blank)
        .map(str::len)
        .sum();

    let mut body = without_blank_edges(new_body);
    let (first, rest) = body.split_once('\n').unwrap_or((body, ""));
    if heading_of(first)
        .is_some_and(|(level, t)| level == section.level && t.eq_ignore_ascii_case(&section.title))
    {
        body = without_blank_edges(rest);
    }
    if body.is_empty() {
        // Only the heading is left, with the space that was around the text.
        let space = if lead > 0 {
            &own[..lead]
        } else {
            &own[own.len() - gap..]
        };
        return Ok(format!("{}{space}{tail}", &content[..start]));
    }
    // A section that held nothing but blank lines still needs one before the next heading.
    let gap = match &own[own.len() - gap..] {
        "" if !tail.is_empty() && lead > 0 => "\n",
        gap => gap,
    };
    Ok(splice(
        &content[..start + lead],
        body,
        &format!("{gap}{tail}"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const COMMANDS: &str = "# Setup\n\n## Install\n\nRun this:\n\n```bash\n# get the parts\nmake parts\n# build\nmake\n```\n\nThen rest.\n\n## Next\n\nDone.\n";

    #[test]
    fn the_outline_lists_headings_with_their_own_lines() {
        let content = "# Title\nFirst paragraph.\n\n## Section 1\nSection 1 text.\n\n### Subsection A\nSub text.\n\n## Section 2\nSection 2 text.";
        let outline = extract_outline(content);
        let seen: Vec<(usize, &str, usize, usize)> = outline
            .iter()
            .map(|h| (h.level, h.title.as_str(), h.start_line, h.end_line))
            .collect();
        assert_eq!(
            seen,
            [
                (1, "Title", 1, 3),
                (2, "Section 1", 4, 6),
                (3, "Subsection A", 7, 9),
                (2, "Section 2", 10, 11),
            ]
        );
        assert_eq!(outline[1].snippet, "Section 1 text.");
    }

    #[test]
    fn comments_in_code_and_tags_are_not_headings() {
        let content = "#idea on its own line\n\n~~~\n# no\n```\n# no\n~~~\n\n    ## in a list\n\n## Yes ##\n\n## C#\n\n#######  seven\n";
        let titles: Vec<&str> = headings(content).map(|h| h.title).collect();
        assert_eq!(titles, ["in a list", "Yes", "C#"]);
    }

    #[test]
    fn a_section_is_read_past_a_comment_in_its_code() {
        let section = read_section(COMMANDS, "Install").unwrap();
        assert!(section.content.contains("make parts"));
        assert!(section.content.contains("Then rest."));
        assert!(!section.content.contains("Next"));
        assert!(section.subsections.is_empty());
    }

    #[test]
    fn a_section_names_the_headings_below_it() {
        let content =
            "# T\n\n## Plan\nIntro.\n\n### One\na\n\n#### Deep\nb\n\n### Two\nc\n\n## Other\n";
        let section = read_section(content, "## plan").unwrap();
        assert_eq!(section.content.trim(), "## Plan\nIntro.");
        assert_eq!(section.subsections, ["One", "Deep", "Two"]);
    }

    #[test]
    fn replacing_a_section_takes_all_its_code_and_nothing_else() {
        let patched = patch_section(COMMANDS, "Install", "Use the package.").unwrap();
        assert_eq!(
            patched,
            "# Setup\n\n## Install\n\nUse the package.\n\n## Next\n\nDone.\n"
        );
    }

    #[test]
    fn replacing_a_section_keeps_the_spacing_the_note_had() {
        let tight = "# Note\n\n## Status\nDrafting.\n\n## Content\nHello.";
        assert_eq!(
            patch_section(tight, "Status", "\nComplete.\n\n").unwrap(),
            "# Note\n\n## Status\nComplete.\n\n## Content\nHello.\n"
        );
        let no_gap = "## A\none\n## B\ntwo\n";
        assert_eq!(
            patch_section(no_gap, "A", "1").unwrap(),
            "## A\n1\n## B\ntwo\n"
        );
        let empty = "## A\n\n## B\ntwo\n";
        assert_eq!(
            patch_section(empty, "A", "1").unwrap(),
            "## A\n\n1\n\n## B\ntwo\n"
        );
        assert_eq!(patch_section("## A", "A", "1").unwrap(), "## A\n1\n");
        assert_eq!(
            patch_section("## A\n\n- x\n\n## B\n", "A", "  ").unwrap(),
            "## A\n\n## B\n"
        );
        assert_eq!(
            patch_section("## A\nx\n\n## B\n", "A", "").unwrap(),
            "## A\n\n## B\n"
        );
        let crlf = "## A\r\none\r\n\r\n## B\r\ntwo\r\n";
        assert_eq!(
            patch_section(crlf, "A", "1").unwrap(),
            "## A\r\n1\n\r\n## B\r\ntwo\r\n"
        );
        assert!(patch_section(tight, "Nowhere", "x").is_err());
    }

    #[test]
    fn new_text_that_repeats_the_heading_does_not_double_it() {
        let note = "## Status\n\nDrafting.\n\n## Next\n";
        assert_eq!(
            patch_section(note, "Status", "## Status\n\nDone.").unwrap(),
            "## Status\n\nDone.\n\n## Next\n"
        );
        // A deeper heading of the same name is the writer's own.
        assert!(
            patch_section(note, "Status", "### Status\nDone.")
                .unwrap()
                .contains("## Status\n\n### Status\nDone.")
        );
    }

    #[test]
    fn text_is_added_at_the_end_of_its_section() {
        let content = "# Daily Log\n\n## Tasks\n- Task 1\n\n## Notes\nSome note.";
        let added = append_to_note(content, "- Task 2", Some("Tasks"));
        assert_eq!(
            added.content,
            "# Daily Log\n\n## Tasks\n- Task 1\n- Task 2\n\n## Notes\nSome note.\n"
        );
        assert!(!added.heading_added);
        // The indent of the first line is part of the text.
        let nested = append_to_note(content, "\n  - part\n", Some("tasks"));
        assert!(nested.content.contains("- Task 1\n  - part\n\n## Notes"));
        let code = append_to_note(COMMANDS, "And more.", Some("Install"));
        assert!(code.content.contains("Then rest.\nAnd more.\n\n## Next"));
    }

    #[test]
    fn text_without_a_heading_goes_to_the_end() {
        let end = append_to_note("# Log\n\nOne.\n\n\n", "Two.", None);
        assert_eq!(end.content, "# Log\n\nOne.\n\nTwo.\n");
        assert_eq!(append_to_note("", "One.", None).content, "One.\n");
        assert_eq!(append_to_note("same\n", " \n", None).content, "same\n");
    }

    #[test]
    fn a_heading_the_note_lacks_is_added_with_the_text_under_it() {
        let added = append_to_note("# Log\n\n## Done\nAll.\n", "- call", Some("Next steps"));
        assert!(added.heading_added);
        assert_eq!(
            added.content,
            "# Log\n\n## Done\nAll.\n\n## Next steps\n- call\n"
        );
        let level = append_to_note("# Log\n", "- call", Some("### Later"));
        assert_eq!(level.content, "# Log\n\n### Later\n- call\n");
    }
}
