//! One table cell of text, in and out of a note. Anything a person typed is data: it must not end a
//! cell, start a formula or open a block, and a read must give back what was written.

use crate::error::Error;

const MAX_TEXT_CHARS: usize = 200;

/// A spreadsheet reads a leading `=`, `+`, `-` or `@` as a formula. `'` is on the list so the
/// marker itself round-trips.
fn is_trigger(c: char) -> bool {
    matches!(c, '=' | '+' | '-' | '@' | '\'')
}

/// Trims, turns every control or line-separator character into a space, and refuses empty or long
/// text. A newline therefore becomes a space: a row is one line.
pub fn clean_text(text: &str, what: &'static str) -> Result<String, Error> {
    let flat: String = text
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') {
                ' '
            } else {
                c
            }
        })
        .collect();
    let flat = flat.trim();
    if flat.is_empty() || flat.chars().count() > MAX_TEXT_CHARS {
        return Err(Error::BadInput(what));
    }
    Ok(flat.to_string())
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('|', "\\|")
}

/// Text a person typed, ready to sit in a cell: formula-safe, pipe-safe, one line.
pub fn write_text(s: &str) -> String {
    let guarded = if s.starts_with(is_trigger) {
        format!("'{s}")
    } else {
        s.to_string()
    };
    escape(&guarded)
}

/// A value the crate generated itself (an id, a date, an amount). Only the table syntax is escaped.
pub fn write_raw(s: &str) -> String {
    escape(s)
}

/// Undoes [`write_text`] after the cell was split and unescaped.
pub fn read_text(s: &str) -> String {
    match s.strip_prefix('\'') {
        Some(rest) if rest.starts_with(is_trigger) => rest.to_string(),
        _ => s.to_string(),
    }
}

/// Splits a table line into cells, keeping escapes as written. The outer pipes are optional.
pub fn split_raw(line: &str) -> Vec<String> {
    let line = line.trim();
    let line = line.strip_prefix('|').unwrap_or(line);
    let (mut cells, mut cur) = (Vec::new(), String::new());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                cur.push(c);
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            }
            '|' => cells.push(std::mem::take(&mut cur).trim().to_string()),
            c => cur.push(c),
        }
    }
    if !cur.trim().is_empty() {
        cells.push(cur.trim().to_string());
    }
    cells
}

/// `\|` is a pipe and `\\` a backslash; any other backslash stays, as in the Suite.
pub fn unescape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, chars.peek()) {
            ('\\', Some('|' | '\\')) => out.extend(chars.next()),
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const NASTY: &[&str] = &[
        "a | b",
        "=1+1",
        "+cmd",
        "-5",
        "@SUM(A1)",
        "'=x",
        "'",
        "back\\slash\\",
        "ends with pipe |",
        "```tile\nfn=sum",
        "~~~",
        "| id | name |",
        "plain",
    ];

    #[test]
    fn text_survives_a_round_trip_through_a_cell() {
        for t in NASTY {
            let t = clean_text(t, "name").unwrap();
            let line = format!("| {} | next |", write_text(&t));
            let cells = split_raw(&line);
            assert_eq!(cells.len(), 2, "{t}");
            assert_eq!(read_text(&unescape(&cells[0])), t);
        }
    }

    #[test]
    fn written_text_never_starts_a_formula_or_a_block() {
        for t in NASTY {
            let t = clean_text(t, "name").unwrap();
            let w = write_text(&t);
            assert!(!w.starts_with(['=', '+', '-', '@']), "{w}");
            assert!(!w.contains('\n'));
        }
    }

    #[test]
    fn controls_collapse_and_empty_or_long_text_is_refused() {
        assert_eq!(
            clean_text("a\r\nb\tc\u{2028}d", "name").unwrap(),
            "a  b c d"
        );
        assert!(clean_text("  \n ", "name").is_err());
        assert!(clean_text(&"x".repeat(201), "name").is_err());
    }
}
