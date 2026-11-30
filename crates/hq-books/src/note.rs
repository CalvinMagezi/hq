//! The ledger and the customer list are hqmd notes: front matter, a `sheet` block, and `tile`
//! blocks the HQ Suite computes. This module reads and edits that text. A note that exists is
//! edited line by line, never rewritten, so whatever the owner added comes back byte for byte.

use crate::cell::{split_raw, unescape};
use crate::error::Error;
use crate::model::Status;
use crate::money::Currency;

pub const LEDGER_COLS: [&str; 10] = [
    "id", "status", "kind", "customer", "date", "source", "against", "corrects", "review", "amount",
];
pub const CUSTOMER_COLS: [&str; 2] = ["id", "name"];
/// Marks the tiles this crate wrote.
const OWN_ID_PREFIX: &str = "bk_";
/// `amount` is last: a tile with a `where` sums the last column of its range.
const LAST_COL: char = 'J';
/// Past any table the Suite can read, so a tile never needs moving. Rows past the table read as
/// empty and match no `where`. Owner tiles should use it too.
pub const TILE_LAST_ROW: usize = 100_000;
/// The Suite refuses a whole table above this many cells, header included.
const SUITE_MAX_CELLS: usize = 100_000;

/// Most data rows a table with `columns` columns may hold and still be readable by the Suite.
pub fn max_rows(columns: usize) -> usize {
    (SUITE_MAX_CELLS / columns.max(1)).saturating_sub(1)
}

pub struct Table {
    /// Zero-based line of the header row.
    pub header_at: usize,
    pub header: Vec<String>,
    /// Zero-based line of each data row, with its cells unescaped, in header order.
    pub rows: Vec<(usize, Vec<String>)>,
    pub close_at: usize,
}

impl Table {
    pub fn col(&self, name: &str) -> Option<usize> {
        self.header.iter().position(|h| h == name)
    }

    /// The canonical columns must come first and in order; extra columns may follow.
    pub fn require_columns(&self, canonical: &[&str]) -> Result<(), Error> {
        let ok = self.header.len() >= canonical.len()
            && self.header.iter().zip(canonical).all(|(h, c)| h == c);
        if ok {
            Ok(())
        } else {
            Err(Error::BadNote {
                line: self.header_at + 1,
                reason: "the columns are not in their original order",
            })
        }
    }
}

fn is_rule(cells: &[String]) -> bool {
    !cells.is_empty()
        && cells
            .iter()
            .all(|c| !c.is_empty() && c.chars().all(|ch| matches!(ch, '-' | ':' | ' ')))
}

/// The first `sheet` block of a note.
pub fn parse_table(lines: &[String]) -> Option<Table> {
    let open = lines.iter().position(|l| l.starts_with("```sheet"))?;
    let close = open
        + 1
        + lines[open + 1..]
            .iter()
            .position(|l| l.starts_with("```"))?;
    let mut header: Option<(usize, Vec<String>)> = None;
    let mut rows = Vec::new();
    for (i, line) in lines.iter().enumerate().take(close).skip(open + 1) {
        // Trim first, exactly as the Suite does, so both see the same rows.
        if !line.trim_start().starts_with('|') {
            continue;
        }
        let cells: Vec<String> = split_raw(line).iter().map(|c| unescape(c)).collect();
        match &header {
            None => header = Some((i, cells)),
            Some(_) if is_rule(&cells) => {}
            Some(_) => rows.push((i, cells)),
        }
    }
    let (header_at, header) = header?;
    Some(Table {
        header_at,
        header,
        rows,
        close_at: close,
    })
}

pub fn split_lines(note: &str) -> (Vec<String>, &'static str, bool) {
    let eol = if note.contains("\r\n") { "\r\n" } else { "\n" };
    (
        note.lines().map(str::to_string).collect(),
        eol,
        note.ends_with('\n'),
    )
}

pub fn join_lines(lines: &[String], eol: &str, trailing: bool) -> String {
    let mut text = lines.join(eol);
    if trailing {
        text.push_str(eol);
    }
    text
}

/// Replaces the text of cell `index` (zero-based) and touches nothing else on the line: padding,
/// indent and every other cell stay as written. `None` when the line has no such cell.
pub fn replace_cell(line: &str, index: usize, new: &str) -> Option<String> {
    let mut start = line.len() - line.trim_start().len();
    if line[start..].starts_with('|') {
        start += 1;
    }
    let base = start;
    let mut cell = 0;
    let mut chars = line[base..].char_indices();
    while let Some((off, c)) = chars.next() {
        match c {
            '\\' => {
                chars.next();
            }
            '|' => {
                let at = base + off;
                if cell == index {
                    return Some(splice(line, start, at, new));
                }
                cell += 1;
                start = at + 1;
            }
            _ => {}
        }
    }
    let last_is_cell = !line[start..].trim().is_empty();
    (cell == index && last_is_cell).then(|| splice(line, start, line.len(), new))
}

fn splice(line: &str, start: usize, end: usize, new: &str) -> String {
    let seg = &line[start..end];
    let text = seg.trim();
    if text.is_empty() {
        return format!("{} {new} {}", &line[..start], &line[end..]);
    }
    let lead = seg.len() - seg.trim_start().len();
    format!(
        "{}{new}{}",
        &line[..start + lead],
        &line[start + lead + text.len()..]
    )
}

/// A data row as a line, one cell per header name; a column the crate does not know stays empty.
pub fn row_line(header: &[String], cell_of: impl Fn(&str) -> String) -> String {
    let cells: Vec<String> = header.iter().map(|h| cell_of(h)).collect();
    format!("| {} |", cells.join(" | "))
}

/// The front matter value for `key`, if the note has one.
pub fn front_value(lines: &[String], key: &str) -> Option<String> {
    let end = front_end(lines)?;
    let prefix = format!("{key}:");
    lines[1..end]
        .iter()
        .find_map(|l| l.strip_prefix(&prefix))
        .map(|v| v.trim().to_string())
}

fn front_end(lines: &[String]) -> Option<usize> {
    if lines.first().map(String::as_str) != Some("---") {
        return None;
    }
    lines[1..].iter().position(|l| l == "---").map(|p| p + 1)
}

/// Sets one front matter key, adding it when absent. A note with no front matter is left alone.
pub fn set_front_value(lines: &mut Vec<String>, key: &str, value: &str) {
    let Some(end) = front_end(lines) else { return };
    let prefix = format!("{key}:");
    let new = format!("{key}: {value}");
    match lines[1..end].iter().position(|l| l.starts_with(&prefix)) {
        Some(p) => lines[p + 1] = new,
        None => lines.insert(end, new),
    }
}

pub fn render_ledger(c: &Currency, next_row: u64) -> String {
    let mut s = format!(
        "---\nsuite_kind: sheet\nbooks_ledger: true\nbooks_currency: {}\nbooks_minor_digits: {}\nbooks_next_row: {next_row}\n---\n\n# Ledger\n\n",
        c.code(),
        c.digits()
    );
    s.push_str("Figures count only rows with status `confirmed`. A confirmed row is never edited: add a correction row that points at it in `corrects`, with the change as a signed amount.\n\n");
    s.push_str(&format!(
        "```sheet name=Ledger types=\"text,text,text,text,date,text,text,text,text,{}\" id=ledger\n",
        c.code()
    ));
    s.push_str(&format!("| {} |\n", LEDGER_COLS.join(" | ")));
    s.push_str(&format!("|{}\n", "---|".repeat(LEDGER_COLS.len())));
    s.push_str("```\n\n");
    s.push_str(&tiles(c));
    s
}

pub fn render_customers(next_customer: u64) -> String {
    let mut s = format!(
        "---\nsuite_kind: sheet\nbooks_customers: true\nbooks_next_customer: {next_customer}\n---\n\n# Customers\n\n"
    );
    s.push_str("```sheet name=Customers types=\"text,text\" id=customers\n");
    s.push_str(&format!("| {} |\n", CUSTOMER_COLS.join(" | ")));
    s.push_str(&format!("|{}\n", "---|".repeat(CUSTOMER_COLS.len())));
    s.push_str("```\n");
    s
}

fn tile(label: &str, func: &str, cond: &str, c: &Currency) -> String {
    let format = if func == "sum" {
        format!(" format={}", c.code())
    } else {
        String::new()
    };
    let id = label.to_lowercase().replace(' ', "_");
    format!(
        "```tile id={OWN_ID_PREFIX}{id} from=A1:{LAST_COL}{TILE_LAST_ROW} fn={func} label=\"{label}\"{format} where=\"{cond}\"\n```\n\n"
    )
}

fn tiles(c: &Currency) -> String {
    let confirmed = Status::Confirmed.as_str();
    let mut out = String::new();
    for (label, kind) in [("Agreed", "agreed"), ("Received", "payment")] {
        let cond = format!("kind={kind} and status={confirmed}");
        out.push_str(&tile(label, "sum", &cond, c));
    }
    let drafts = format!("status={}", Status::Draft.as_str());
    out.push_str(&tile("Waiting for review", "count", &drafts, c));
    let unsure = format!("{drafts} and review=unsure");
    out.push_str(&tile("Unsure", "count", &unsure, c));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fresh_ledger_has_a_header_and_no_rows() {
        let (lines, _, _) = split_lines(&render_ledger(&Currency::default(), 1));
        let t = parse_table(&lines).unwrap();
        assert_eq!(t.header, LEDGER_COLS);
        assert!(t.rows.is_empty());
        assert_eq!(front_value(&lines, "books_next_row").as_deref(), Some("1"));
    }

    #[test]
    fn every_tile_covers_the_suites_whole_table() {
        let note = render_ledger(&Currency::default(), 1);
        assert_eq!(note.matches("from=A1:J100000 ").count(), 4);
    }

    #[test]
    fn an_indented_row_is_a_row_like_the_suite_reads_it() {
        let (mut lines, _, _) = split_lines(&render_ledger(&Currency::default(), 1));
        let at = lines
            .iter()
            .position(|l| l.starts_with("```sheet"))
            .unwrap()
            + 3;
        lines.insert(at, "  | r1 | draft |".into());
        let t = parse_table(&lines).unwrap();
        assert_eq!(t.rows.len(), 1);
        assert_eq!(t.rows[0].1[0], "r1");
    }

    #[test]
    fn a_header_that_moved_or_lost_a_column_is_refused_even_without_rows() {
        let (lines, _, _) = split_lines(&render_ledger(&Currency::default(), 1));
        let ok = parse_table(&lines).unwrap();
        assert!(ok.require_columns(&LEDGER_COLS).is_ok());
        let mut extra = parse_table(&lines).unwrap();
        extra.header.push("note".into());
        assert!(extra.require_columns(&LEDGER_COLS).is_ok());
        let mut moved = parse_table(&lines).unwrap();
        moved.header.swap(0, 1);
        assert!(moved.require_columns(&LEDGER_COLS).is_err());
        let mut lost = parse_table(&lines).unwrap();
        lost.header.remove(7);
        assert!(lost.require_columns(&LEDGER_COLS).is_err());
    }

    #[test]
    fn replacing_a_cell_keeps_everything_else_on_the_line() {
        let line = "|  r1   | draft     | a \\| b | x |";
        assert_eq!(
            replace_cell(line, 1, "confirmed").unwrap(),
            "|  r1   | confirmed     | a \\| b | x |"
        );
        assert_eq!(
            replace_cell("  | r1 | draft | z", 2, "q").unwrap(),
            "  | r1 | draft | q"
        );
        assert_eq!(
            replace_cell("| a |  | c |", 1, "b").unwrap(),
            "| a | b | c |"
        );
        assert_eq!(
            replace_cell(line, 2, "n").unwrap(),
            "|  r1   | draft     | n | x |"
        );
        assert_eq!(replace_cell("| a | b |", 5, "n"), None);
    }

    #[test]
    fn front_matter_values_are_set_in_place() {
        let (mut lines, _, _) = split_lines(&render_customers(1));
        set_front_value(&mut lines, "books_next_customer", "7");
        assert_eq!(
            front_value(&lines, "books_next_customer").as_deref(),
            Some("7")
        );
        set_front_value(&mut lines, "books_extra", "x");
        assert_eq!(front_value(&lines, "books_extra").as_deref(), Some("x"));
    }
}
