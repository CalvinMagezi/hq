//! Cutting a note into the sections search answers with.

/// A piece longer than this is cut again, at a blank line where there is one.
const MAX_CHARS: usize = 1500;
/// The heading whose lines, and the property whose entries, are questions a note answers.
const ANSWERS_HEADING: &str = "answers these questions";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Body,
    /// A question the note says it answers: searched like a title.
    Answers,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Body => "body",
            Kind::Answers => "answers",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    /// The headings above and at this section, outermost first, joined with ` > `.
    pub heading: String,
    /// Lines this section covers, counted as `vault_read` counts them: from the first line of the
    /// note's body, after its properties. 0 for a question listed in the properties.
    pub start_line: usize,
    pub end_line: usize,
    pub text: String,
    pub kind: Kind,
}

fn heading_of(line: &str) -> Option<(usize, &str)> {
    let level = line.chars().take_while(|c| *c == '#').count();
    if level == 0 || level > 6 {
        return None;
    }
    line[level..]
        .strip_prefix(' ')
        .map(|title| (level, title.trim().trim_end_matches('#').trim()))
}

/// Lines of front matter at the top of `raw`, fences included.
fn front_lines(raw: &str) -> usize {
    let mut lines = raw.lines();
    if lines.next().map(str::trim_end) != Some("---") {
        return 0;
    }
    lines
        .position(|l| l.trim_end() == "---")
        .map_or(0, |at| at + 2)
}

struct Open {
    heading: String,
    start: usize,
    lines: Vec<String>,
}

impl Open {
    /// Push the lines gathered so far as one section or, when long, several.
    fn close(&mut self, out: &mut Vec<Section>) {
        let lines = std::mem::take(&mut self.lines);
        let mut from = 0;
        while from < lines.len() {
            let mut size = 0;
            let mut to = from;
            let mut blank = None;
            while to < lines.len() && (size == 0 || size + lines[to].len() < MAX_CHARS) {
                size += lines[to].len() + 1;
                if lines[to].trim().is_empty() {
                    blank = Some(to);
                }
                to += 1;
            }
            if to < lines.len()
                && let Some(at) = blank.filter(|at| *at > from)
            {
                to = at + 1;
            }
            let piece = &lines[from..to];
            // Blank edges are not part of what the section says or where it is.
            let first = piece.iter().position(|l| !l.trim().is_empty());
            if let Some(first) = first {
                let last = piece
                    .iter()
                    .rposition(|l| !l.trim().is_empty())
                    .unwrap_or(first);
                out.push(Section {
                    heading: self.heading.clone(),
                    start_line: self.start + from + first,
                    end_line: self.start + from + last,
                    text: piece[first..=last].join("\n"),
                    kind: Kind::Body,
                });
            }
            from = to;
        }
    }
}

fn question(line: &str) -> Option<&str> {
    let text = line
        .trim_start()
        .trim_start_matches(|c: char| c == '-' || c == '*' || c == '+' || c.is_ascii_digit())
        .trim_start_matches(['.', ')'])
        .trim();
    (!text.is_empty()).then_some(text)
}

/// The sections of `raw`, a whole note file, with `answers` (its `answers:` property) first.
pub fn split(raw: &str, answers: &[String]) -> Vec<Section> {
    let front = front_lines(raw);
    // The body a reader sees starts at the first line with something on it.
    let skip = front + raw.lines().skip(front).take_while(|l| l.is_empty()).count();
    let mut out: Vec<Section> = answers
        .iter()
        .filter(|a| !a.trim().is_empty())
        .map(|a| Section {
            heading: String::new(),
            start_line: 0,
            end_line: 0,
            text: a.trim().to_string(),
            kind: Kind::Answers,
        })
        .collect();

    let mut path: Vec<(usize, String)> = Vec::new();
    let mut open = Open {
        heading: String::new(),
        start: 1,
        lines: Vec::new(),
    };
    let mut fenced = false;
    let mut in_answers = false;
    for (at, line) in raw.lines().enumerate().skip(skip) {
        let number = at + 1 - skip;
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        let found = if fenced { None } else { heading_of(line) };
        if let Some((level, title)) = found {
            open.close(&mut out);
            path.retain(|(l, _)| *l < level);
            path.push((level, title.to_string()));
            in_answers = title.eq_ignore_ascii_case(ANSWERS_HEADING);
            open.heading = path
                .iter()
                .map(|(_, t)| t.as_str())
                .collect::<Vec<_>>()
                .join(" > ");
            open.start = number;
        } else if in_answers && let Some(asked) = question(line) {
            out.push(Section {
                heading: open.heading.clone(),
                start_line: number,
                end_line: number,
                text: asked.to_string(),
                kind: Kind::Answers,
            });
        }
        open.lines.push(line.to_string());
    }
    open.close(&mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sections_follow_headings_and_keep_the_lines_of_the_body() {
        let raw =
            "---\ntitle: T\n---\nIntro.\n\n# Roof\n\nTiles.\n\n## Cost\n\nTen.\n\n# Fence\nWire.\n";
        let got: Vec<(String, usize, usize)> = split(raw, &[])
            .into_iter()
            .map(|s| (s.heading, s.start_line, s.end_line))
            .collect();
        assert_eq!(
            got,
            [
                (String::new(), 1, 1),
                ("Roof".into(), 3, 5),
                ("Roof > Cost".into(), 7, 9),
                ("Fence".into(), 11, 12),
            ]
        );
    }

    #[test]
    fn a_long_section_is_cut_at_a_blank_line_and_a_fenced_hash_is_not_a_heading() {
        let para = "word ".repeat(200);
        let raw = format!("# A\n{para}\n\n{para}\n\n```\n# not a heading\n```\n");
        let got = split(&raw, &[]);
        assert!(got.len() >= 2, "{}", got.len());
        assert!(got.iter().all(|s| s.heading == "A"));
        assert!(got.iter().all(|s| s.text.len() <= MAX_CHARS + 100));
        assert_eq!(got[1].start_line, 4);
    }

    #[test]
    fn the_questions_a_note_answers_are_rows_of_their_own() {
        let raw = "---\nx: 1\n---\n## Answers these questions\n- Who mends the roof?\n2. When?\n";
        let got = split(raw, &["What does it cost?".into()]);
        let asked: Vec<&str> = got
            .iter()
            .filter(|s| s.kind == Kind::Answers)
            .map(|s| s.text.as_str())
            .collect();
        assert_eq!(
            asked,
            ["What does it cost?", "Who mends the roof?", "When?"]
        );
    }
}
