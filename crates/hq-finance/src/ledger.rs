//! The ledger is an hqmd note: one `sheet` block of rows plus `tile` and `plot` blocks the HQ Suite
//! computes and draws. This module only writes and reads that text. It does not depend on the
//! Suite, so the Suite's extraction guard stays true; `hq-suite-adapter/tests/finance_ledger.rs`
//! proves the Suite reads what is written here.
//!
//! The owner edits the note in Sheets (category, flow, status), so import never overwrites a row
//! that is already there.

use crate::parse::{Draft, Kind, ReviewState, preferred_balance};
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
/// The fixed word callers return when a ledger exists but has no readable sheet.
pub const LEDGER_UNREADABLE: &str = "ledger_unreadable";
/// Flows the owner may set in a review edit. Transfers between own wallets are not in the ledger
/// yet, so they are not accepted here.
pub const EDIT_FLOWS: [&str; 5] = ["inflow", "outflow", "cashout", "loan_in", "loan_out"];
pub const MAX_CATEGORY_CHARS: usize = 40;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LedgerError {
    Unreadable,
    Invalid(&'static str),
}

impl std::fmt::Display for LedgerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unreadable => f.write_str(LEDGER_UNREADABLE),
            Self::Invalid(reason) => f.write_str(reason),
        }
    }
}

impl std::error::Error for LedgerError {}

/// One owner review edit: the row's current key, the revision of the row the owner saw, and which
/// cells to change.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
pub struct Edit {
    pub key: String,
    pub rev: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EditOutcome {
    Applied,
    Stale,
    Missing,
    Ambiguous,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct EditResult {
    pub key: String,
    pub result: EditOutcome,
}

/// One draft row as the owner's review screen reads it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ReviewRow {
    pub key: String,
    /// Changes when any cell of the row does.
    pub rev: String,
    pub date: String,
    pub time: String,
    pub provider: String,
    pub kind: String,
    pub txn_id: String,
    pub category: String,
    pub flow: String,
    pub status: String,
    pub amount: String,
    pub fee: String,
    pub balance: String,
    pub payee: String,
}
const CENTS: i64 = 100;
const PAYEE: &str = "payee";
const CATEGORY_CELL: usize = 5;
const STATUS_CELL: usize = 6;
const FLOW_CELL: usize = 7;
const FEE_CELL: usize = 9;
const BALANCE_CELL: usize = 10;
const PAYEE_CELL: usize = 11;
const AMOUNT_DETAIL_CELLS: [usize; 2] = [FEE_CELL, BALANCE_CELL];
type AmountDetails = HashMap<String, [Option<i64>; 2]>;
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
pub fn key_of(r: &Row) -> String {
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
    // Another table, or a damaged one, is not the ledger and is never written to.
    let has = |name: &&str| header.as_ref().is_some_and(|h| h.iter().any(|c| c == name));
    if !["date", "txn_id", "category", "status", "flow", "amount"]
        .iter()
        .all(has)
    {
        return None;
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

fn rev_of(r: &Row) -> String {
    let mut hasher = std::hash::DefaultHasher::new();
    std::hash::Hash::hash(&r.cells, &mut hasher);
    format!("{:016x}", std::hash::Hasher::finish(&hasher))
}

fn review_row(r: &Row) -> ReviewRow {
    ReviewRow {
        key: key_of(r),
        rev: rev_of(r),
        date: r.cells[0].clone(),
        time: r.cells[1].clone(),
        provider: r.cells[2].clone(),
        kind: r.cells[3].clone(),
        txn_id: r.cells[4].clone(),
        category: r.cells[CATEGORY_CELL].clone(),
        flow: r.cells[FLOW_CELL].clone(),
        status: r.cells[STATUS_CELL].clone(),
        amount: r.cells[8].clone(),
        fee: r.cells[FEE_CELL].clone(),
        balance: r.cells[BALANCE_CELL].clone(),
        payee: r.cells[PAYEE_CELL].clone(),
    }
}

/// Draft rows of the ledger, or `Unreadable` when a non-blank note has no readable sheet.
pub fn draft_rows(note: &str) -> Result<Vec<ReviewRow>, LedgerError> {
    if note.trim().is_empty() {
        return Ok(Vec::new());
    }
    let lines: Vec<&str> = note.lines().collect();
    let sheet = find_sheet(&lines).ok_or(LedgerError::Unreadable)?;
    Ok(sheet
        .rows
        .iter()
        .filter(|r| r.cells[STATUS_CELL] == STATUS_DRAFT)
        .map(review_row)
        .collect())
}

fn valid_status(status: &str) -> bool {
    matches!(status, STATUS_DRAFT | STATUS_CONFIRMED)
}

fn valid_flow(flow: &str) -> bool {
    EDIT_FLOWS.contains(&flow)
}

fn valid_category(category: &str) -> bool {
    let len = category.chars().count();
    (1..=MAX_CATEGORY_CHARS).contains(&len)
        && !category.chars().any(char::is_control)
        && category == category.trim()
        && !category.starts_with('=')
}

/// Rejects an edit whose key or new cells break the review rules.
pub fn validate_edits(edits: &[Edit]) -> Result<(), LedgerError> {
    for edit in edits {
        if edit.key.is_empty() || edit.key.chars().any(char::is_control) {
            return Err(LedgerError::Invalid("edit key is invalid"));
        }
        if let Some(status) = &edit.status
            && !valid_status(status)
        {
            return Err(LedgerError::Invalid("status must be draft or confirmed"));
        }
        if let Some(flow) = &edit.flow
            && !valid_flow(flow)
        {
            return Err(LedgerError::Invalid("flow is not a known flow"));
        }
        if let Some(category) = &edit.category
            && !valid_category(category)
        {
            return Err(LedgerError::Invalid(
                "category must be 1 to 40 characters without control characters or a leading =",
            ));
        }
    }
    Ok(())
}

/// Every line with its own ending, so only an edited cell's bytes change.
fn split_lines_keep_ends(note: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut start = 0;
    for (at, ch) in note.char_indices() {
        if ch != '\n' {
            continue;
        }
        let end = if at > start && note.as_bytes()[at - 1] == b'\r' {
            at - 1
        } else {
            at
        };
        out.push((note[start..end].to_string(), note[end..=at].to_string()));
        start = at + 1;
    }
    if start < note.len() {
        out.push((note[start..].to_string(), String::new()));
    }
    out
}

/// Applies review edits to the note's sheet without touching any other byte. Each edit changes
/// only category, flow and status, and only when the row still holds what the edit expected.
/// Invalid edits fail the whole call; a row that is stale, missing or ambiguous is only reported.
pub fn apply_edits(note: &str, edits: &[Edit]) -> Result<(String, Vec<EditResult>), LedgerError> {
    validate_edits(edits)?;
    if edits.is_empty() {
        return Ok((note.to_string(), Vec::new()));
    }
    if note.trim().is_empty() {
        let missing = edits
            .iter()
            .map(|e| EditResult {
                key: e.key.clone(),
                result: EditOutcome::Missing,
            })
            .collect();
        return Ok((note.to_string(), missing));
    }
    let mut lines = split_lines_keep_ends(note);
    let contents: Vec<&str> = lines.iter().map(|(content, _)| content.as_str()).collect();
    let mut sheet = find_sheet(&contents).ok_or(LedgerError::Unreadable)?;
    let category_col = sheet.header.iter().position(|h| h == "category");
    let status_col = sheet.header.iter().position(|h| h == "status");
    let flow_col = sheet.header.iter().position(|h| h == "flow");
    let mut results = Vec::with_capacity(edits.len());
    let mut changed = false;
    for edit in edits {
        let matches: Vec<usize> = sheet
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| key_of(row) == edit.key)
            .map(|(at, _)| at)
            .collect();
        let result = match matches.as_slice() {
            [] => EditOutcome::Missing,
            [_, _, ..] => EditOutcome::Ambiguous,
            [at] => {
                let at = *at;
                let line_index = sheet.row_at[at];
                let row = &mut sheet.rows[at];
                if rev_of(row) != edit.rev {
                    EditOutcome::Stale
                } else {
                    if let Some(status) = &edit.status {
                        row.cells[STATUS_CELL] = status.clone();
                        if let Some(col) = status_col {
                            set_cell(&mut lines[line_index].0, col, status);
                            changed = true;
                        }
                    }
                    if let Some(category) = &edit.category {
                        row.cells[CATEGORY_CELL] = category.clone();
                        if let Some(col) = category_col {
                            set_cell(&mut lines[line_index].0, col, category);
                            changed = true;
                        }
                    }
                    if let Some(flow) = &edit.flow {
                        row.cells[FLOW_CELL] = flow.clone();
                        if let Some(col) = flow_col {
                            set_cell(&mut lines[line_index].0, col, flow);
                            changed = true;
                        }
                    }
                    EditOutcome::Applied
                }
            }
        };
        results.push(EditResult {
            key: edit.key.clone(),
            result,
        });
    }
    if !changed {
        return Ok((note.to_string(), results));
    }
    let mut out = String::with_capacity(note.len());
    for (content, ending) in lines {
        out.push_str(&content);
        out.push_str(&ending);
    }
    Ok((out, results))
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
/// them. Existing rows can gain a blank payee. Drafts can also gain an unknown category or missing
/// fee and balance amounts. Returns the note and how many rows were added. A non-blank note with no
/// readable sheet is an error, so an unreadable file is never replaced by a fresh note.
pub fn import(existing: Option<&str>, drafts: &[Draft]) -> Result<(String, usize), LedgerError> {
    let details = amount_details_by_key(drafts);
    let fresh_rows = |seen: &mut HashSet<String>| -> Vec<Row> {
        drafts
            .iter()
            .filter_map(row_from)
            .filter(|r| seen.insert(key_of(r)))
            .map(|mut row| {
                fill_amount_details(&mut row, &details);
                row
            })
            .collect()
    };
    let lines: Vec<&str> = existing.map(|n| n.lines().collect()).unwrap_or_default();
    let sheet = find_sheet(&lines);
    if let (Some(note), None) = (existing, &sheet)
        && !note.trim().is_empty()
    {
        return Err(LedgerError::Unreadable);
    }
    let (Some(note), Some(sheet)) = (existing, sheet) else {
        let rows = fresh_rows(&mut HashSet::new());
        let added = rows.len();
        return Ok((render(&rows), added));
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
    fill_existing(&mut out, &sheet, &codes, &known, &details);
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
    Ok((text, fresh.len()))
}

/// Migrates the payee column and fills only the cells import can update.
fn fill_existing(
    out: &mut [String],
    sheet: &SheetBlock,
    codes: &HashMap<String, &str>,
    known: &HashMap<(String, String), String>,
    details: &AmountDetails,
) {
    let mut header = sheet.header.clone();
    if !header.iter().any(|h| h == PAYEE) {
        add_payee_column(out, sheet);
        header.push(PAYEE.to_string());
    }
    let column = |name: &str| header.iter().position(|h| h == name);
    for (original, &at) in sheet.rows.iter().zip(&sheet.row_at) {
        let mut row = original.clone();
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
        fill_amount_details(&mut row, details);
        for cell in AMOUNT_DETAIL_CELLS {
            if row.cells[cell] != original.cells[cell]
                && let Some(col) = column(COLUMNS[cell])
            {
                set_cell(&mut out[at], col, &row.cells[cell]);
            }
        }
    }
}

fn amount_details_by_key(drafts: &[Draft]) -> AmountDetails {
    let mut details = AmountDetails::new();
    for draft in drafts {
        if draft.fee_cents.is_none() && draft.balance_cents.is_none() {
            continue;
        }
        let Some(row) = row_from(draft) else {
            continue;
        };
        let [fee, balance] = details.entry(key_of(&row)).or_default();
        *fee = fee.or(draft.fee_cents);
        *balance = preferred_balance(*balance, draft.balance_cents);
    }
    details
}

fn fill_amount_details(row: &mut Row, details: &AmountDetails) {
    if row.cells[STATUS_CELL] != STATUS_DRAFT {
        return;
    }
    let Some(amounts) = details.get(&key_of(row)) else {
        return;
    };
    for (cell, cents) in AMOUNT_DETAIL_CELLS.into_iter().zip(amounts) {
        if row.cells[cell].is_empty()
            && let Some(cents) = cents
        {
            row.cells[cell] = money(*cents);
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
    let Some(&open) = pipes.get(col) else {
        append_cell(line, col, &cell_text(value));
        return;
    };
    let close = pipes.get(col + 1).copied().unwrap_or(line.len());
    if open + 1 >= line.len() {
        append_cell(line, col, &cell_text(value));
        return;
    }
    line.replace_range(open + 1..close, &format!(" {} ", cell_text(value)));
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
        let (note, _) = import(None, &sent(1000000001, "2026-03-04")).unwrap();
        let old = note
            .replace(" | payee |", " |")
            .replace(" | p1 |", " |")
            .replace("ugx,ugx,ugx,text\"", "ugx,ugx,ugx\"")
            .replace("---|---|\n", "---|\n")
            .replace("| unknown | draft |", "|   rent | confirmed |")
            .replace(" group=flow", "");
        assert!(!old.contains("payee") && !old.contains("p1"), "{old}");
        let (new, added) = import(Some(&old), &sent(1000000001, "2026-03-04")).unwrap();
        assert_eq!(added, 0);
        assert!(new.contains("| balance | payee |"), "{new}");
        assert!(new.contains("|   rent | confirmed |"), "{new}");
        assert!(new.contains("group=flow x=category"));
        assert_eq!(parse_rows(&new)[0].cells[PAYEE_CELL], "p1");
        assert_eq!(
            import(Some(&new), &sent(1000000001, "2026-03-04"))
                .unwrap()
                .0,
            new
        );
    }

    #[test]
    fn an_odd_but_valid_table_gains_the_column_in_the_right_sheet() {
        let old = "```sheet name=Notes id=notes\n| a |\n|---|\n| 1 |\n```\n\n```sheet name=Ledger id=ledger types=\"date,text,text,text,text,text,text,text,ugx,ugx,ugx,text\"\n| date | time | provider | kind | txn_id | category | status | flow | amount | fee | balance | note\n|:--|:--|:--|:--|:--|:--|:--|:--|--:|--:|--:|:--|\n| 2026-03-04 | 09:00 | MTN | sent | 1000000001 | rent | confirmed | outflow | 1000\n| | | | | | | | | | | |\n```\n";
        let (new, _) = import(Some(old), &sent(1000000001, "2026-03-04")).unwrap();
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
        let (note, _) = import(None, &sent(1000000001, "2026-03-04")).unwrap();
        let confirmed = note.replace("| unknown | draft |", "| rent | confirmed |");
        let (next, added) = import(Some(&confirmed), &sent(1000000002, "2026-04-04")).unwrap();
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
        let (note, added) = import(None, &[draft()]).unwrap();
        assert_eq!(added, 1);
        let rows = parse_rows(&note);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].cells[0], "2026-03-04");
        assert_eq!(rows[0].cells[7], "outflow");
        assert_eq!(rows[0].cells[8], "32000");
    }

    #[test]
    fn import_twice_adds_nothing_and_keeps_the_owners_edits() {
        let (note, _) = import(None, &[draft()]).unwrap();
        let edited = note
            .replace("| unknown |", "| transport |")
            .replace("| draft |", "| confirmed |");
        let (again, added) = import(Some(&edited), &[draft()]).unwrap();
        assert_eq!(added, 0);
        let row = &parse_rows(&again)[0];
        assert_eq!(
            (row.cells[5].as_str(), row.cells[6].as_str()),
            ("transport", "confirmed")
        );
    }

    #[test]
    fn later_messages_fill_only_missing_draft_amounts_and_reimport_is_idempotent() {
        let mut receipt = draft();
        receipt.fee_cents = None;
        receipt.balance_cents = None;
        let mut fee_statement = draft();
        fee_statement.balance_cents = None;
        let mut balance_statement = draft();
        balance_statement.fee_cents = None;
        let batch = [receipt.clone(), fee_statement, balance_statement];

        let (note, _) = import(None, &[receipt]).unwrap();
        let (updated, added) = import(Some(&note), &batch).unwrap();
        assert_eq!(added, 0);
        let row = &draft_rows(&updated).unwrap()[0];
        assert_eq!((row.fee.as_str(), row.balance.as_str()), ("218", "80455"));
        assert_eq!(
            import(Some(&updated), &batch).unwrap(),
            (updated.clone(), 0)
        );

        let (fresh, _) = import(None, &batch).unwrap();
        assert_eq!(fresh, updated);

        let mut owner_draft = parse_rows(&note).remove(0);
        owner_draft.cells[FEE_CELL] = "0".into();
        let with_fee = render(&[owner_draft.clone()]);
        let (backfilled, _) = import(Some(&with_fee), &batch).unwrap();
        let row = &draft_rows(&backfilled).unwrap()[0];
        assert_eq!((row.fee.as_str(), row.balance.as_str()), ("0", "80455"));

        owner_draft.cells[STATUS_CELL] = STATUS_CONFIRMED.into();
        let confirmed = render(&[owner_draft]);
        assert_eq!(import(Some(&confirmed), &batch).unwrap(), (confirmed, 0));
    }

    #[test]
    fn balance_backfill_prefers_cents_in_either_message_order() {
        let mut rounded = draft();
        rounded.balance_cents = Some(8_045_500);
        let mut precise = rounded.clone();
        precise.balance_cents = Some(8_045_543);
        let mut receipt = rounded.clone();
        receipt.balance_cents = None;
        let (note, _) = import(None, &[receipt]).unwrap();

        for batch in [[rounded.clone(), precise.clone()], [precise, rounded]] {
            let (updated, added) = import(Some(&note), &batch).unwrap();
            assert_eq!(added, 0);
            assert_eq!(draft_rows(&updated).unwrap()[0].balance, "80455.43");
        }
    }

    #[test]
    fn a_pipe_in_a_cell_does_not_break_the_row() {
        assert_eq!(split_cells("| a \\| b | c |"), vec!["a | b", "c"]);
    }

    const RECEIVED_MS: i64 = 1_772_600_000_000;
    const SECOND: &str = "You have received UGX 5,000 from <NAME> on 2026-03-05 09:00:00. fee:0. Reason: . New balance: UGX 9,000. ID: 47152250554.";

    #[test]
    fn a_column_a_note_and_a_tile_the_owner_added_survive_an_import() {
        let (note, _) = import(None, &[draft()]).unwrap();
        let edited = note
            .replacen("| date |", "| mood | date |", 1)
            .replacen("|---|", "|---|---|", 1)
            .replace("| 2026-03-04 |", "| happy | 2026-03-04 |")
            .replace("# Ledger\n", "# Ledger\n\nMy own note about March.\n")
            + "\n```tile from=A1:A2 fn=count label=\"Mine\"\n```\n";
        let second = parse_at("MTNMobMoney", SECOND, RECEIVED_MS).unwrap();
        let (after, added) = import(Some(&edited), &[draft(), second]).unwrap();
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
        let (note, _) = import(None, &[draft()]).unwrap();
        let second = parse_at("MTNMobMoney", SECOND, RECEIVED_MS).unwrap();
        let (after, _) = import(Some(&note), &[second]).unwrap();
        assert!(
            after.contains("from=G1:I3 fn=sum"),
            "range now ends at row 3"
        );
        assert!(note.contains("from=G1:I2 fn=sum"));
    }

    #[test]
    fn crlf_notes_keep_their_line_endings() {
        let (note, _) = import(None, &[draft()]).unwrap();
        let crlf = note.replace('\n', "\r\n");
        let second = parse_at("MTNMobMoney", SECOND, RECEIVED_MS).unwrap();
        let (after, _) = import(Some(&crlf), &[second]).unwrap();
        assert!(
            !after.replace("\r\n", "").contains('\n'),
            "no bare line feed was introduced"
        );
    }

    #[test]
    fn failed_and_requested_messages_are_not_ledger_rows() {
        assert!(flow_of(Kind::Failed).is_none() && flow_of(Kind::WithdrawalRequested).is_none());
    }

    fn edit_for(r: &Row) -> Edit {
        Edit {
            key: key_of(r),
            rev: rev_of(r),
            category: None,
            flow: None,
            status: None,
        }
    }

    #[test]
    fn a_non_blank_unreadable_note_is_never_replaced() {
        assert_eq!(
            import(Some("# Notes\n\nNot a ledger.\n"), &[draft()]),
            Err(LedgerError::Unreadable)
        );
        assert!(import(Some("  \n"), &[draft()]).is_ok());
    }

    #[test]
    fn an_edit_changes_only_its_cells_and_keeps_crlf() {
        let (note, _) = import(None, &[draft()]).unwrap();
        let row = parse_rows(&note)[0].clone();
        let mut edit = edit_for(&row);
        edit.category = Some("Food | Drink".into());
        edit.status = Some(STATUS_CONFIRMED.into());
        let (edited, results) = apply_edits(&note, &[edit.clone()]).unwrap();
        assert_eq!(
            results,
            vec![EditResult {
                key: key_of(&row),
                result: EditOutcome::Applied,
            }]
        );
        let after = &parse_rows(&edited)[0];
        assert_eq!(
            (
                after.cells[CATEGORY_CELL].as_str(),
                after.cells[STATUS_CELL].as_str()
            ),
            ("Food | Drink", STATUS_CONFIRMED)
        );
        assert!(edited.contains("Food \\| Drink"));

        let crlf = note.replace('\n', "\r\n");
        let row = parse_rows(&crlf)[0].clone();
        let mut edit = edit_for(&row);
        edit.category = Some("Food | Drink".into());
        edit.status = Some(STATUS_CONFIRMED.into());
        let (edited_crlf, _) = apply_edits(&crlf, &[edit]).unwrap();
        assert_eq!(edited_crlf, edited.replace('\n', "\r\n"));
        assert!(!edited_crlf.replace("\r\n", "").contains('\n'));
    }

    #[test]
    fn stale_missing_and_ambiguous_rows_are_reported_without_failing_the_batch() {
        let (note, _) = import(None, &[draft()]).unwrap();
        let row = parse_rows(&note)[0].clone();
        let mut stale = edit_for(&row);
        stale.rev = "0".into();
        stale.category = Some("rent".into());
        let mut good = edit_for(&row);
        good.category = Some("rent".into());
        let missing = Edit {
            key: "missing|key".into(),
            ..edit_for(&row)
        };
        let (out, results) = apply_edits(&note, &[stale, good, missing]).unwrap();
        let outcomes: Vec<EditOutcome> = results.iter().map(|r| r.result).collect();
        assert_eq!(
            outcomes,
            vec![
                EditOutcome::Stale,
                EditOutcome::Applied,
                EditOutcome::Missing
            ]
        );
        assert_eq!(parse_rows(&out)[0].cells[CATEGORY_CELL], "rent");

        let doubled = render(&[row.clone(), row.clone()]);
        let edit = edit_for(&row);
        let (same, results) = apply_edits(&doubled, &[edit]).unwrap();
        assert_eq!(same, doubled);
        assert_eq!(results[0].result, EditOutcome::Ambiguous);
    }

    #[test]
    fn invalid_edits_reject_the_whole_request() {
        let (note, _) = import(None, &[draft()]).unwrap();
        let row = parse_rows(&note)[0].clone();
        let good = edit_for(&row);
        let mut bad_category = edit_for(&row);
        bad_category.category = Some("x".repeat(MAX_CATEGORY_CHARS + 1));
        let mut empty_category = edit_for(&row);
        empty_category.category = Some(String::new());
        let mut formula = edit_for(&row);
        formula.category = Some("=1+1".into());
        let mut control = edit_for(&row);
        control.category = Some("a\nb".into());
        let mut bad_status = edit_for(&row);
        bad_status.status = Some("maybe".into());
        let mut bad_flow = edit_for(&row);
        bad_flow.flow = Some("transfer".into());
        for bad in [
            bad_category,
            empty_category,
            formula,
            control,
            bad_status,
            bad_flow,
        ] {
            assert!(
                apply_edits(&note, &[good.clone(), bad]).is_err(),
                "an invalid edit rejects the batch"
            );
        }
    }

    #[test]
    fn a_row_changed_in_sheets_is_stale_and_another_table_is_not_the_ledger() {
        let (note, _) = import(None, &[draft()]).unwrap();
        let row = parse_rows(&note)[0].clone();
        let mut edit = edit_for(&row);
        edit.status = Some(STATUS_CONFIRMED.into());
        let repriced = note.replace("| 32000 |", "| 99000 |");
        assert_ne!(repriced, note);
        let (same, results) = apply_edits(&repriced, &[edit]).unwrap();
        assert_eq!((same, results[0].result), (repriced, EditOutcome::Stale));

        let other = "```sheet name=Shopping\n| item |\n|---|\n| bread |\n```\n";
        assert_eq!(
            import(Some(other), &[draft()]),
            Err(LedgerError::Unreadable)
        );
        let mut padded = edit_for(&row);
        padded.category = Some(" =1+1".into());
        assert!(apply_edits(&note, &[padded]).is_err());
    }

    #[test]
    fn draft_rows_are_only_the_rows_waiting_for_review() {
        let (note, _) = import(None, &[draft()]).unwrap();
        let confirmed = note.replace("| draft |", "| confirmed |");
        assert!(draft_rows(&note).unwrap().len() == 1);
        assert!(draft_rows(&confirmed).unwrap().is_empty());
        let row = &draft_rows(&note).unwrap()[0];
        assert_eq!(
            (row.status.as_str(), row.amount.as_str()),
            ("draft", "32000")
        );
        assert_eq!(row.key, key_of(&parse_rows(&note)[0]));
        assert_eq!(
            draft_rows("# no sheet here\n"),
            Err(LedgerError::Unreadable)
        );
    }
}
