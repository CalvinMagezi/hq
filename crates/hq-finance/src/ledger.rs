//! The ledger is an hqmd note: one `sheet` block of rows plus `tile` and `plot` blocks the HQ Suite
//! computes and draws. This module only writes and reads that text. It does not depend on the
//! Suite, so the Suite's extraction guard stays true; `hq-suite-adapter/tests/finance_ledger.rs`
//! proves the Suite reads what is written here.
//!
//! The owner edits the note in Sheets (category, flow, status), so import never overwrites a row
//! that is already there.

use crate::parse::{Draft, Kind, ReviewState};
use std::collections::{HashMap, HashSet};

pub const SHEET_NAME: &str = "Ledger";
pub const COLUMNS: [&str; 12] = [
    "date", "time", "provider", "kind", "txn_id", "category", "status", "flow", "amount", "fee",
    "balance", "payee",
];
const TYPES: &str = "date,text,text,text,text,text,text,text,ugx,ugx,ugx,text";
pub const STATUS_DRAFT: &str = "draft";
pub const STATUS_CONFIRMED: &str = "confirmed";
pub const CATEGORY_UNKNOWN: &str = "unknown";
const CENTS: i64 = 100;
const PAYEE: &str = "payee";
const CATEGORY_CELL: usize = 5;
const STATUS_CELL: usize = 6;
const FLOW_CELL: usize = 7;
const PAYEE_CELL: usize = 11;
/// Marks the tiles and chart this module wrote, so a re-import stretches those and no other.
const OWN_ID_PREFIX: &str = "fin_";
const FIRST_STATUS_COL: char = 'G';
const AMOUNT_COL: char = 'I';
const FEE_COL: char = 'J';
const CATEGORY_COL: char = 'F';

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub cells: [String; 12],
}

/// What a message did to the owner's money, before the owner says otherwise. Transfers between the
/// owner's own wallets are not in this list on purpose: only the owner can know them.
pub fn flow_of(kind: Kind) -> Option<&'static str> {
    match kind {
        Kind::Received => Some("inflow"),
        Kind::Sent | Kind::Paid | Kind::Utility | Kind::Purchase => Some("outflow"),
        Kind::Withdrawal => Some("cashout"),
        Kind::LoanDisbursed => Some("loan_in"),
        Kind::LoanRepayment => Some("loan_out"),
        Kind::Failed | Kind::WithdrawalRequested => None,
    }
}

/// `1234500` cents as `12345`, `5035` as `50.35`: a plain number a spreadsheet cell can hold.
fn money(cents: i64) -> String {
    let (whole, frac) = (cents / CENTS, cents % CENTS);
    match frac {
        0 => whole.to_string(),
        f if f % 10 == 0 => format!("{whole}.{}", f / 10),
        f => format!("{whole}.{f:02}"),
    }
}

fn cell_text(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('|', "\\|")
        .replace('\n', " ")
}

pub fn row_from(d: &Draft) -> Option<Row> {
    let flow = flow_of(d.kind)?;
    let (date, time) = match &d.occurred_at {
        Some(t) => (t[..10].to_string(), t[11..].to_string()),
        None => (d.received_on.clone().unwrap_or_default(), String::new()),
    };
    let status = match d.review {
        ReviewState::Confirmed => STATUS_CONFIRMED,
        _ => STATUS_DRAFT,
    };
    let opt = |c: Option<i64>| c.map(money).unwrap_or_default();
    Some(Row {
        cells: [
            date,
            time,
            format!("{:?}", d.provider).to_lowercase(),
            format!("{:?}", d.kind).to_lowercase(),
            d.txn_id.clone().unwrap_or_default(),
            CATEGORY_UNKNOWN.to_string(),
            status.to_string(),
            flow.to_string(),
            money(d.amount_cents),
            opt(d.fee_cents),
            opt(d.balance_cents),
            d.payee_code.clone().unwrap_or_default(),
        ],
    })
}

/// The same transaction by its id and kind; a message with no id by when it happened and how much.
fn key_of(r: &Row) -> String {
    let c = &r.cells;
    if c[4].is_empty() {
        format!("noid|{}|{}|{}|{}|{}", c[0], c[1], c[3], c[8], c[2])
    } else {
        format!("{}|{}|{}", c[2], c[4], c[3])
    }
}

/// The first `sheet` block of a note: where it sits and what it holds.
struct SheetBlock {
    /// The line of the closing fence.
    header_at: usize,
    close_at: usize,
    header: Vec<String>,
    rows: Vec<Row>,
    /// The line each row sits on.
    row_at: Vec<usize>,
}

fn is_rule(cells: &[String]) -> bool {
    cells
        .iter()
        .all(|c| c.chars().all(|ch| matches!(ch, '-' | ':' | ' ')))
        && cells.iter().any(|c| c.contains('-'))
}

/// Reads the sheet by its header names, so a column the owner added, moved or removed does not
/// make a row unreadable. A column the ledger does not know is left alone; a missing one reads empty.
fn find_sheet(lines: &[&str]) -> Option<SheetBlock> {
    let is_sheet = |l: &&str| l.starts_with("```sheet");
    let open = lines
        .iter()
        .position(|l| is_sheet(l) && (l.contains("id=ledger") || l.contains("name=Ledger")))
        .or_else(|| lines.iter().position(is_sheet))?;
    let close = open
        + 1
        + lines[open + 1..]
            .iter()
            .position(|l| l.starts_with("```"))?;
    let mut header: Option<Vec<String>> = None;
    let mut rows = Vec::new();
    let (mut header_at, mut row_at) = (0, Vec::new());
    for (at, line) in lines.iter().enumerate().take(close).skip(open + 1) {
        if !line.starts_with('|') {
            continue;
        }
        let cells = split_cells(line);
        match &header {
            None => {
                header = Some(cells);
                header_at = at;
            }
            Some(h) if !is_rule(&cells) => {
                rows.push(row_by_header(h, &cells));
                row_at.push(at);
            }
            Some(_) => {}
        }
    }
    Some(SheetBlock {
        header_at,
        close_at: close,
        header: header?,
        rows,
        row_at,
    })
}

fn row_by_header(header: &[String], cells: &[String]) -> Row {
    let cell = |name: &str| {
        header
            .iter()
            .position(|h| h == name)
            .and_then(|i| cells.get(i))
            .cloned()
            .unwrap_or_default()
    };
    Row {
        cells: COLUMNS.map(cell),
    }
}

/// Rows of the first `sheet` block, in order. Everything outside the table is ignored.
pub fn parse_rows(note: &str) -> Vec<Row> {
    let lines: Vec<&str> = note.lines().collect();
    find_sheet(&lines).map(|b| b.rows).unwrap_or_default()
}

fn split_cells(line: &str) -> Vec<String> {
    let inner = line.trim().trim_start_matches('|');
    let inner = inner.strip_suffix('|').unwrap_or(inner);
    let (mut cells, mut cur, mut esc) = (Vec::new(), String::new(), false);
    for ch in inner.chars() {
        match (esc, ch) {
            (true, c) => {
                cur.push(c);
                esc = false;
            }
            (false, '\\') => esc = true,
            (false, '|') => cells.push(std::mem::take(&mut cur).trim().to_string()),
            (false, c) => cur.push(c),
        }
    }
    cells.push(cur.trim().to_string());
    cells
}

/// Adds the drafts that are not in the note yet. A note that exists is edited, never rewritten: new
/// rows go in before the sheet's closing fence and the ranges of the tiles are stretched to cover
/// them. In rows already there only two cells are ever filled: a blank payee, and the category of a
/// draft still `unknown`. Returns the note and how many rows were added.
pub fn import(existing: Option<&str>, drafts: &[Draft]) -> (String, usize) {
    let fresh_rows = |seen: &mut HashSet<String>| -> Vec<Row> {
        drafts
            .iter()
            .filter_map(row_from)
            .filter(|r| seen.insert(key_of(r)))
            .collect()
    };
    let lines: Vec<&str> = existing.map(|n| n.lines().collect()).unwrap_or_default();
    let (Some(note), Some(sheet)) = (existing, find_sheet(&lines)) else {
        let rows = fresh_rows(&mut HashSet::new());
        let added = rows.len();
        return (render(&rows), added);
    };
    let mut seen: HashSet<String> = sheet.rows.iter().map(key_of).collect();
    let mut fresh = fresh_rows(&mut seen);
    let codes = codes_by_key(drafts);
    // Rows that gain their payee in this import count too, or a second import would differ.
    let coded: Vec<Row> = sheet.rows.iter().map(|r| with_code(r, &codes)).collect();
    let known = categories_by_payee(&coded);
    for r in &mut fresh {
        // The second message about a payment may be the one that names the other party.
        if r.cells[PAYEE_CELL].is_empty()
            && let Some(code) = codes.get(&key_of(r))
        {
            r.cells[PAYEE_CELL] = code.to_string();
        }
        suggest_category(r, &known);
    }
    let mut out: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
    fill_existing(&mut out, &sheet, &codes, &known);
    let last = sheet.rows.len() + fresh.len() + 1;
    let mut header = sheet.header.clone();
    if !header.iter().any(|h| h == PAYEE) {
        header.push(PAYEE.to_string());
    }
    if !fresh.is_empty() {
        let added_lines = fresh.iter().map(|r| row_line(&header, r));
        out.splice(sheet.close_at..sheet.close_at, added_lines);
        for line in &mut out {
            *line = stretch_range(line, last);
        }
    }
    for line in &mut out {
        group_spending_plot(line);
    }
    let eol = if note.contains("\r\n") { "\r\n" } else { "\n" };
    let mut text = out.join(eol);
    if note.ends_with('\n') {
        text.push_str(eol);
    }
    (text, fresh.len())
}

/// Adds the payee column to a ledger written before it, then fills the two cells import may fill.
fn fill_existing(
    out: &mut [String],
    sheet: &SheetBlock,
    codes: &HashMap<String, &str>,
    known: &HashMap<(String, String), String>,
) {
    let mut header = sheet.header.clone();
    if !header.iter().any(|h| h == PAYEE) {
        add_payee_column(out, sheet);
        header.push(PAYEE.to_string());
    }
    let column = |name: &str| header.iter().position(|h| h == name);
    for (row, &at) in sheet.rows.iter().zip(&sheet.row_at) {
        let mut row = row.clone();
        if row.cells[PAYEE_CELL].is_empty()
            && let (Some(code), Some(col)) = (codes.get(&key_of(&row)), column(PAYEE))
        {
            set_cell(&mut out[at], col, code);
            row.cells[PAYEE_CELL] = code.to_string();
        }
        let before = row.cells[CATEGORY_CELL].clone();
        suggest_category(&mut row, known);
        if row.cells[CATEGORY_CELL] != before
            && let Some(col) = column("category")
        {
            set_cell(&mut out[at], col, &row.cells[CATEGORY_CELL]);
        }
    }
}

fn codes_by_key(drafts: &[Draft]) -> HashMap<String, &str> {
    drafts
        .iter()
        .filter_map(|d| Some((key_of(&row_from(d)?), d.payee_code.as_deref()?)))
        .collect()
}

fn with_code(row: &Row, codes: &HashMap<String, &str>) -> Row {
    let mut row = row.clone();
    if row.cells[PAYEE_CELL].is_empty()
        && let Some(code) = codes.get(&key_of(&row))
    {
        row.cells[PAYEE_CELL] = code.to_string();
    }
    row
}

/// Gives the sheet its payee column, whatever shape its table is in.
fn add_payee_column(out: &mut [String], sheet: &SheetBlock) {
    let width = sheet.header.len();
    append_cell(&mut out[sheet.header_at], width, PAYEE);
    let rule_at = sheet.header_at + 1;
    let rule = split_cells(&out[rule_at]);
    if is_rule(&rule) {
        append_cell(&mut out[rule_at], width, "---");
    }
    for &at in &sheet.row_at {
        append_cell(&mut out[at], width, "");
    }
    if let Some(open) = out[..sheet.header_at]
        .iter_mut()
        .rfind(|l| l.starts_with("```sheet"))
    {
        add_type(open, width);
    }
}

/// Types are positional, so one is added only when there is one for every existing column.
fn add_type(open: &mut String, width: usize) {
    let Some(start) = open.find("types=\"").map(|i| i + "types=\"".len()) else {
        return;
    };
    if let Some(len) = open[start..].find('"')
        && open[start..start + len].split(',').count() == width
    {
        open.insert_str(start + len, ",text");
    }
}

/// The category the owner last confirmed for each payee and flow.
fn categories_by_payee(rows: &[Row]) -> HashMap<(String, String), String> {
    let mut confirmed: Vec<&Row> = rows
        .iter()
        .filter(|r| {
            r.cells[STATUS_CELL] == STATUS_CONFIRMED
                && !r.cells[PAYEE_CELL].is_empty()
                && r.cells[CATEGORY_CELL] != CATEGORY_UNKNOWN
                && !r.cells[CATEGORY_CELL].is_empty()
        })
        .collect();
    confirmed.sort_by_key(|r| (&r.cells[0], &r.cells[1]));
    confirmed
        .into_iter()
        .map(|r| (payee_and_flow(r), r.cells[CATEGORY_CELL].clone()))
        .collect()
}

fn payee_and_flow(r: &Row) -> (String, String) {
    (r.cells[PAYEE_CELL].clone(), r.cells[FLOW_CELL].clone())
}

/// A suggestion on a draft that has none. The row stays a draft for the owner to confirm.
fn suggest_category(r: &mut Row, known: &HashMap<(String, String), String>) {
    if r.cells[STATUS_CELL] == STATUS_DRAFT
        && r.cells[CATEGORY_CELL] == CATEGORY_UNKNOWN
        && let Some(category) = known.get(&payee_and_flow(r))
    {
        r.cells[CATEGORY_CELL] = category.clone();
    }
}

fn append_cell(line: &mut String, width: usize, value: &str) {
    let have = split_cells(line).len();
    line.truncate(line.trim_end().len());
    if !line.ends_with('|') || line.ends_with("\\|") {
        line.push_str(" |");
    }
    for _ in have..width {
        line.push_str("  |");
    }
    line.push_str(&format!(" {value} |"));
}

/// Replaces one cell and leaves every other byte of the line as it was.
fn set_cell(line: &mut String, col: usize, value: &str) {
    let mut pipes = Vec::new();
    let mut escaped = false;
    for (i, ch) in line.char_indices() {
        match (escaped, ch) {
            (false, '\\') => escaped = true,
            (false, '|') => pipes.push(i),
            _ => escaped = false,
        }
    }
    if let (Some(&open), Some(&close)) = (pipes.get(col), pipes.get(col + 1)) {
        line.replace_range(open + 1..close, &format!(" {} ", cell_text(value)));
    }
}

/// An ungrouped bar draws one bar per row. Grouping by flow adds up each category.
fn group_spending_plot(line: &mut String) {
    let ours = format!("```plot id={OWN_ID_PREFIX}spending ");
    if line.starts_with(&ours) && !line.contains(" group=") {
        *line = line.replacen(" x=category", " group=flow x=category", 1);
    }
}

fn row_line(header: &[String], r: &Row) -> String {
    let cells: Vec<String> = header
        .iter()
        .map(|h| {
            COLUMNS
                .iter()
                .position(|c| c == h)
                .map_or(String::new(), |i| cell_text(&r.cells[i]))
        })
        .collect();
    format!("| {} |", cells.join(" | "))
}

/// A tile or plot reads a fixed range, so one that ends above the last row is stretched down.
fn stretch_range(line: &str, last: usize) -> String {
    let ours = format!(" id={OWN_ID_PREFIX}");
    let is_block = line.starts_with("```tile") || line.starts_with("```plot");
    if !is_block || !line.contains(&ours) {
        return line.to_string();
    }
    RANGE_END
        .replace(line, |c: &regex::Captures| {
            let end: usize = c[3].parse().unwrap_or(0);
            format!("from={}1:{}{}", &c[1], &c[2], end.max(last))
        })
        .into_owned()
}

static RANGE_END: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"from=([A-Z]{1,3})1:([A-Z]{1,3})(\d+)").expect("static pattern")
});

fn last_row(n: usize) -> usize {
    n + 1
}

pub fn render(rows: &[Row]) -> String {
    let mut s = String::from("---\nsuite_kind: sheet\nfinance_ledger: true\n---\n\n# Ledger\n\n");
    s.push_str("Figures count only rows with status `confirmed`. Change `category`, `flow` or `status` here; a re-import never overwrites a row.\n\n");
    s.push_str(&format!(
        "```sheet name={SHEET_NAME} types=\"{TYPES}\" id=ledger\n"
    ));
    s.push_str(&format!("| {} |\n", COLUMNS.join(" | ")));
    s.push_str(&format!("|{}\n", "---|".repeat(COLUMNS.len())));
    for r in rows {
        let cells: Vec<String> = r.cells.iter().map(|c| cell_text(c)).collect();
        s.push_str(&format!("| {} |\n", cells.join(" | ")));
    }
    s.push_str("```\n\n");
    s.push_str(&tiles(last_row(rows.len())));
    s
}

fn tile(label: &str, func: &str, from: &str, cond: &str) -> String {
    let format = if func == "sum" { " format=ugx" } else { "" };
    let id = label.to_lowercase().replace(' ', "_");
    format!(
        "```tile id={OWN_ID_PREFIX}{id} from={from} fn={func} label=\"{label}\"{format} where=\"{cond}\"\n```\n\n"
    )
}

fn tiles(last: usize) -> String {
    let (s, a, f, c) = (FIRST_STATUS_COL, AMOUNT_COL, FEE_COL, CATEGORY_COL);
    let amounts = format!("{s}1:{a}{last}");
    let fees = format!("{s}1:{f}{last}");
    let confirmed = "status=confirmed";
    let mut out = String::new();
    for (label, flow) in [
        ("Money in", "inflow"),
        ("Money out", "outflow"),
        ("Cash withdrawn", "cashout"),
        ("Loan received", "loan_in"),
        ("Loan repaid", "loan_out"),
    ] {
        out.push_str(&tile(
            label,
            "sum",
            &amounts,
            &format!("flow={flow} and {confirmed}"),
        ));
    }
    out.push_str(&tile("Fees paid", "sum", &fees, confirmed));
    let drafts = format!("status={STATUS_DRAFT}");
    out.push_str(&tile("Waiting for review", "count", &amounts, &drafts));
    out.push_str(&format!(
        "```plot id={OWN_ID_PREFIX}spending type=bar from={c}1:{a}{last} group=flow x=category y=amount title=\"Spending by category\" where=\"flow=outflow and {confirmed}\"\n```\n"
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::drafts_with_payees;
    use crate::parse::parse_at;

    fn sent(txn: u64, body_date: &str) -> Vec<Draft> {
        let body = format!(
            "You have sent UGX 1,000 to PAT DOE, 0700000000 on {body_date} 09:00:00, fee: 0. ID :{txn}."
        );
        drafts_with_payees([("MTNMobMoney", 0, body.as_str())], &|_| "p1".to_string())
    }

    #[test]
    fn an_older_ledger_gains_the_payee_column_without_touching_the_owners_cells() {
        let (note, _) = import(None, &sent(1000000001, "2026-03-04"));
        let old = note
            .replace(" | payee |", " |")
            .replace(" | p1 |", " |")
            .replace("ugx,ugx,ugx,text\"", "ugx,ugx,ugx\"")
            .replace("---|---|\n", "---|\n")
            .replace("| unknown | draft |", "|   rent | confirmed |")
            .replace(" group=flow", "");
        assert!(!old.contains("payee") && !old.contains("p1"), "{old}");
        let (new, added) = import(Some(&old), &sent(1000000001, "2026-03-04"));
        assert_eq!(added, 0);
        assert!(new.contains("| balance | payee |"), "{new}");
        assert!(new.contains("|   rent | confirmed |"), "{new}");
        assert!(new.contains("group=flow x=category"));
        assert_eq!(parse_rows(&new)[0].cells[PAYEE_CELL], "p1");
        assert_eq!(import(Some(&new), &sent(1000000001, "2026-03-04")).0, new);
    }

    #[test]
    fn an_odd_but_valid_table_gains_the_column_in_the_right_sheet() {
        let old = "```sheet name=Notes id=notes\n| a |\n|---|\n| 1 |\n```\n\n```sheet name=Ledger id=ledger types=\"date,text,text,text,text,text,text,text,ugx,ugx,ugx,text\"\n| date | time | provider | kind | txn_id | category | status | flow | amount | fee | balance | note\n|:--|:--|:--|:--|:--|:--|:--|:--|--:|--:|--:|:--|\n| 2026-03-04 | 09:00 | MTN | sent | 1000000001 | rent | confirmed | outflow | 1000\n| | | | | | | | | | | |\n```\n";
        let (new, _) = import(Some(&old), &sent(1000000001, "2026-03-04"));
        assert!(new.contains("| note | payee |"), "{new}");
        assert!(new.contains("|:--| --- |"), "{new}");
        assert!(new.contains("ugx,ugx,ugx,text,text\""), "{new}");
        assert!(new.contains("name=Notes id=notes\n| a |\n|---|"), "{new}");
        let widths: Vec<usize> = new
            .lines()
            .skip_while(|l| !l.contains("name=Ledger"))
            .skip(1)
            .take_while(|l| l.starts_with('|'))
            .map(|l| split_cells(l).len())
            .collect();
        assert_eq!(widths, vec![13; 5], "{new}");
    }

    #[test]
    fn a_new_draft_takes_the_category_last_confirmed_for_that_payee() {
        let (note, _) = import(None, &sent(1000000001, "2026-03-04"));
        let confirmed = note.replace("| unknown | draft |", "| rent | confirmed |");
        let (next, added) = import(Some(&confirmed), &sent(1000000002, "2026-04-04"));
        assert_eq!(added, 1);
        let row = &parse_rows(&next)[1];
        assert_eq!(
            (
                row.cells[CATEGORY_CELL].as_str(),
                row.cells[STATUS_CELL].as_str()
            ),
            ("rent", STATUS_DRAFT)
        );
    }

    const SENT: &str = "You have sent UGX 32,000 to <NAME>, 0700000000 on 2026-03-04 10:11:12, fee: 218. Reason: . New balance: 80,455. ID :47152250553.";

    fn draft() -> Draft {
        parse_at("MTNMobMoney", SENT, RECEIVED_MS).unwrap()
    }

    #[test]
    fn money_cells_are_plain_numbers() {
        assert_eq!(
            (money(3_200_000), money(5035), money(21_800), money(50)),
            ("32000".into(), "50.35".into(), "218".into(), "0.5".into())
        );
    }

    #[test]
    fn rows_round_trip_through_the_note() {
        let (note, added) = import(None, &[draft()]);
        assert_eq!(added, 1);
        let rows = parse_rows(&note);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].cells[0], "2026-03-04");
        assert_eq!(rows[0].cells[7], "outflow");
        assert_eq!(rows[0].cells[8], "32000");
    }

    #[test]
    fn import_twice_adds_nothing_and_keeps_the_owners_edits() {
        let (note, _) = import(None, &[draft()]);
        let edited = note
            .replace("| unknown |", "| transport |")
            .replace("| draft |", "| confirmed |");
        let (again, added) = import(Some(&edited), &[draft()]);
        assert_eq!(added, 0);
        let row = &parse_rows(&again)[0];
        assert_eq!(
            (row.cells[5].as_str(), row.cells[6].as_str()),
            ("transport", "confirmed")
        );
    }

    #[test]
    fn a_pipe_in_a_cell_does_not_break_the_row() {
        assert_eq!(split_cells("| a \\| b | c |"), vec!["a | b", "c"]);
    }

    const RECEIVED_MS: i64 = 1_772_600_000_000;
    const SECOND: &str = "You have received UGX 5,000 from <NAME> on 2026-03-05 09:00:00. fee:0. Reason: . New balance: UGX 9,000. ID: 47152250554.";

    #[test]
    fn a_column_a_note_and_a_tile_the_owner_added_survive_an_import() {
        let (note, _) = import(None, &[draft()]);
        let edited = note
            .replacen("| date |", "| mood | date |", 1)
            .replacen("|---|", "|---|---|", 1)
            .replace("| 2026-03-04 |", "| happy | 2026-03-04 |")
            .replace("# Ledger\n", "# Ledger\n\nMy own note about March.\n")
            + "\n```tile from=A1:A2 fn=count label=\"Mine\"\n```\n";
        let second = parse_at("MTNMobMoney", SECOND, RECEIVED_MS).unwrap();
        let (after, added) = import(Some(&edited), &[draft(), second]);
        assert_eq!(added, 1);
        assert!(
            after.contains("My own note about March.") && after.contains("| happy | 2026-03-04 |")
        );
        assert!(
            after.contains("```tile from=A1:A2 fn=count label=\"Mine\""),
            "an unrelated tile is untouched"
        );
        assert_eq!(
            parse_rows(&after).len(),
            2,
            "the extra column did not hide a row"
        );
    }

    #[test]
    fn tiles_stretch_to_cover_appended_rows_and_nothing_else_moves() {
        let (note, _) = import(None, &[draft()]);
        let second = parse_at("MTNMobMoney", SECOND, RECEIVED_MS).unwrap();
        let (after, _) = import(Some(&note), &[second]);
        assert!(
            after.contains("from=G1:I3 fn=sum"),
            "range now ends at row 3"
        );
        assert!(note.contains("from=G1:I2 fn=sum"));
    }

    #[test]
    fn crlf_notes_keep_their_line_endings() {
        let (note, _) = import(None, &[draft()]);
        let crlf = note.replace('\n', "\r\n");
        let second = parse_at("MTNMobMoney", SECOND, RECEIVED_MS).unwrap();
        let (after, _) = import(Some(&crlf), &[second]);
        assert!(
            !after.replace("\r\n", "").contains('\n'),
            "no bare line feed was introduced"
        );
    }

    #[test]
    fn failed_and_requested_messages_are_not_ledger_rows() {
        assert!(flow_of(Kind::Failed).is_none() && flow_of(Kind::WithdrawalRequested).is_none());
    }
}
