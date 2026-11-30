//! Where the books live on disk and the one writer that changes them: a private mode, an atomic
//! replace, an in-process lock and a file lock for other processes, as in `hq-finance`. Everything
//! that holds a name sits under `_data/books/`, a private vault folder that agent read tools refuse
//! and the listing skips.

use crate::cell::{clean_text, read_text, write_raw, write_text};
use crate::error::Error;
use crate::model::{Customer, CustomerId, Kind, NewRow, Row, RowId, Status};
use crate::money::{Currency, format_minor, parse_minor};
use crate::note::{
    CUSTOMER_COLS, LEDGER_COLS, Table, front_value, join_lines, max_rows, parse_table,
    render_customers, render_ledger, replace_cell, row_line, set_front_value, split_lines,
};
use crate::rules::validate;
use chrono::NaiveDate;
use std::collections::HashSet;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

pub const LEDGER_REL: &str = "_data/books/ledger.md";
pub const CUSTOMERS_REL: &str = "_data/books/customers.md";
/// The folder HQ keeps spreadsheet-exchange snapshots in. It holds customer names, so this crate
/// owns it: removing a customer deletes everything in it.
pub const EXCHANGE_REL: &str = "_data/books/exchange";
const BOOKS_DIR_REL: &str = "_data/books";
const LOCK_NAME: &str = ".lock";
const LEDGER_FILE: &str = "ledger.md";
const CUSTOMERS_FILE: &str = "customers.md";

static WRITE_LOCK: Mutex<()> = Mutex::new(());

/// Held for the length of one write: the in-process mutex, then a file lock other processes honour.
pub(crate) struct WriteGuard {
    _mutex: MutexGuard<'static, ()>,
    _file: Option<File>,
}

/// What a removal did, in numbers only.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Removal {
    pub rows: usize,
    pub customers: usize,
    /// Lines naming the id that have more cells than the header, so which column holds what is
    /// unknown. They are left for the owner to fix; removal is not complete while this is not 0.
    pub unreadable: usize,
    /// Files deleted from the exchange folder (every snapshot, whoever it was about).
    pub exchange_files: usize,
}

/// A step of `remove_customer`, for the crash tests.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemovalStage {
    Exchange,
    Ledger,
    Customers,
}

/// A customer line found by id: the note's lines and, when the line exists, its number and name.
struct Lookup {
    lines: Vec<String>,
    line: Option<(usize, Option<String>)>,
}

/// A handle on one vault's books. Cheap to make; every call reads the files fresh.
#[derive(Debug, Clone)]
pub struct Books {
    vault: PathBuf,
}

pub(crate) struct Ledger {
    lines: Vec<String>,
    eol: &'static str,
    trailing: bool,
    table: Table,
    pub(crate) rows: Vec<Row>,
    currency: Currency,
    next_row: u64,
}

pub(crate) struct People {
    lines: Vec<String>,
    eol: &'static str,
    trailing: bool,
    table: Table,
    pub(crate) customers: Vec<Customer>,
    next_customer: u64,
}

fn note_err(line: usize, reason: &'static str) -> Error {
    Error::BadNote { line, reason }
}

/// The counter in the front matter, never lower than the highest id in use, so an id is not
/// reused even when the newest row was removed. A missing or unreadable counter is an error: a
/// default could hand out an id that already belonged to someone.
fn next_after(lines: &[String], key: &'static str, highest: u64) -> Result<u64, Error> {
    let stored = front_value(lines, key)
        .ok_or(note_err(1, "an id counter is missing"))?
        .parse::<u64>()
        .map_err(|_| note_err(1, "an id counter cannot be read"))?;
    Ok(stored.max(highest.saturating_add(1)).max(1))
}

impl Books {
    pub fn new(vault: &Path) -> Self {
        Self {
            vault: vault.to_path_buf(),
        }
    }

    fn books_dir(&self) -> PathBuf {
        self.vault.join(BOOKS_DIR_REL)
    }

    fn file_path(&self, file: &str) -> PathBuf {
        self.books_dir().join(file)
    }

    /// Refuses a symbolic link on `_data`, `_data/books` or the file, so nothing is read or written
    /// outside the vault through one.
    fn check_links(&self, file: Option<&str>) -> Result<(), Error> {
        let mut rels = vec!["_data".to_string(), BOOKS_DIR_REL.to_string()];
        rels.extend(file.map(|f| format!("{BOOKS_DIR_REL}/{f}")));
        for rel in rels {
            match std::fs::symlink_metadata(self.vault.join(&rel)) {
                Ok(m) if m.file_type().is_symlink() => return Err(Error::Symlink),
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }

    fn exists(&self, file: &str) -> Result<bool, Error> {
        self.check_links(Some(file))?;
        Ok(self.file_path(file).try_exists()?)
    }

    fn read_note(&self, file: &str) -> Result<Option<String>, Error> {
        self.check_links(Some(file))?;
        match std::fs::read_to_string(self.file_path(file)) {
            // An editor on another system may start a file with a byte order mark.
            Ok(t) => Ok(Some(match t.strip_prefix('\u{feff}') {
                Some(rest) => rest.to_string(),
                None => t,
            })),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    fn write_note(&self, file: &str, text: &str) -> Result<(), Error> {
        self.check_links(Some(file))?;
        Ok(write_private_atomic(&self.file_path(file), text)?)
    }

    /// Takes the write locks. With `create` false and no books folder yet there is nothing to
    /// protect, so only the in-process lock is taken.
    pub(crate) fn lock(&self, create: bool) -> Result<WriteGuard, Error> {
        let mutex = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        self.check_links(Some(LOCK_NAME))?;
        let dir = self.books_dir();
        let file = if create || dir.is_dir() {
            ensure_private_dir(&dir)?;
            let mut opts = std::fs::OpenOptions::new();
            opts.write(true).create(true).truncate(false);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
            let f = opts.open(self.file_path(LOCK_NAME))?;
            f.lock()?;
            Some(f)
        } else {
            None
        };
        Ok(WriteGuard {
            _mutex: mutex,
            _file: file,
        })
    }

    fn require_init(&self) -> Result<(), Error> {
        if self.exists(LEDGER_FILE)? && self.exists(CUSTOMERS_FILE)? {
            Ok(())
        } else {
            Err(Error::NotInitialised)
        }
    }

    /// Creates the two notes. Only this call creates them: every other write errors until it has
    /// run. Running it again with the same currency does nothing; a different currency, or a
    /// folder that holds only one of the two notes, is an error.
    pub fn init(&self, currency: &Currency) -> Result<(), Error> {
        let _g = self.lock(true)?;
        match (self.exists(LEDGER_FILE)?, self.exists(CUSTOMERS_FILE)?) {
            (false, false) => {
                self.write_note(CUSTOMERS_FILE, &render_customers(1))?;
                self.write_note(LEDGER_FILE, &render_ledger(currency, 1))
            }
            (true, true) => {
                let l = self.load_ledger()?.ok_or(Error::NotInitialised)?;
                self.load_people()?.ok_or(Error::NotInitialised)?;
                if l.currency == *currency {
                    Ok(())
                } else {
                    Err(Error::BadInput("currency"))
                }
            }
            _ => Err(note_err(1, "only one of the two notes exists")),
        }
    }

    pub(crate) fn load_ledger(&self) -> Result<Option<Ledger>, Error> {
        let Some(note) = self.read_note(LEDGER_FILE)? else {
            return Ok(None);
        };
        let (lines, eol, trailing) = split_lines(&note);
        let table = parse_table(&lines).ok_or(note_err(1, "no sheet block"))?;
        table.require_columns(&LEDGER_COLS)?;
        let digits = front_value(&lines, "books_minor_digits")
            .and_then(|v| v.parse::<u8>().ok())
            .ok_or(note_err(1, "books_minor_digits missing"))?;
        let code =
            front_value(&lines, "books_currency").ok_or(note_err(1, "books_currency missing"))?;
        let currency = Currency::new(&code, digits).map_err(|_| note_err(1, "bad currency"))?;
        let mut rows = Vec::with_capacity(table.rows.len());
        for (line, cells) in &table.rows {
            rows.push(read_row(&table, *line + 1, cells, digits)?);
        }
        validate(&rows)?;
        let highest = rows.iter().map(|r| r.id.0).max().unwrap_or(0);
        let next_row = next_after(&lines, "books_next_row", highest)?;
        Ok(Some(Ledger {
            lines,
            eol,
            trailing,
            table,
            rows,
            currency,
            next_row,
        }))
    }

    pub(crate) fn load_people(&self) -> Result<Option<People>, Error> {
        let Some(note) = self.read_note(CUSTOMERS_FILE)? else {
            return Ok(None);
        };
        let (lines, eol, trailing) = split_lines(&note);
        let table = parse_table(&lines).ok_or(note_err(1, "no sheet block"))?;
        table.require_columns(&CUSTOMER_COLS)?;
        let mut customers = Vec::with_capacity(table.rows.len());
        let mut seen = HashSet::new();
        for (line, cells) in &table.rows {
            let at = |name: &str| {
                table
                    .col(name)
                    .and_then(|i| cells.get(i))
                    .map(String::as_str)
            };
            let id = at("id")
                .and_then(CustomerId::parse)
                .ok_or(note_err(*line + 1, "bad customer id"))?;
            if !seen.insert(id) {
                return Err(note_err(*line + 1, "customer id used twice"));
            }
            let name = at("name").ok_or(note_err(*line + 1, "no name"))?;
            customers.push(Customer {
                id,
                name: read_text(name),
            });
        }
        let highest = customers.iter().map(|c| c.id.0).max().unwrap_or(0);
        let next_customer = next_after(&lines, "books_next_customer", highest)?;
        Ok(Some(People {
            lines,
            eol,
            trailing,
            table,
            customers,
            next_customer,
        }))
    }

    /// Every row in the ledger, in file order. An empty list before `init`.
    pub fn rows(&self) -> Result<Vec<Row>, Error> {
        Ok(self.load_ledger()?.map(|l| l.rows).unwrap_or_default())
    }

    pub fn customers(&self) -> Result<Vec<Customer>, Error> {
        Ok(self.load_people()?.map(|p| p.customers).unwrap_or_default())
    }

    /// Rows waiting for the owner, for a review list.
    pub fn drafts(&self) -> Result<Vec<Row>, Error> {
        let mut rows = self.rows()?;
        rows.retain(|r| r.status == Status::Draft);
        Ok(rows)
    }

    pub fn add_customer(&self, name: &str) -> Result<CustomerId, Error> {
        let name = clean_text(name, "name")?;
        let _g = self.lock(false)?;
        self.require_init()?;
        let mut p = self.load_people()?.ok_or(Error::NotInitialised)?;
        if p.table.rows.len() >= max_rows(p.table.header.len()) {
            return Err(Error::Overflow);
        }
        let id = CustomerId(p.next_customer);
        let line = row_line(&p.table.header, |h| match h {
            "id" => write_raw(&id.to_string()),
            "name" => write_text(&name),
            _ => String::new(),
        });
        p.lines.insert(p.table.close_at, line);
        set_front_value(&mut p.lines, "books_next_customer", &(id.0 + 1).to_string());
        self.write_note(CUSTOMERS_FILE, &join_lines(&p.lines, p.eol, p.trailing))?;
        Ok(id)
    }

    pub fn add_row(&self, row: NewRow) -> Result<RowId, Error> {
        Ok(self.add_rows(&[row])?[0])
    }

    /// Adds rows as one batch: all of them or none. A correction or an instalment may point at a
    /// row already in the ledger or at another row of the same batch, in any order.
    pub fn add_rows(&self, new: &[NewRow]) -> Result<Vec<RowId>, Error> {
        for n in new {
            n.check()?;
        }
        let _g = self.lock(false)?;
        self.require_init()?;
        let mut l = self.load_ledger()?.ok_or(Error::NotInitialised)?;
        let people = self.load_people()?.ok_or(Error::NotInitialised)?;
        if l.rows.len() + new.len() > max_rows(l.table.header.len()) {
            return Err(Error::Overflow);
        }
        let known: HashSet<CustomerId> = people.customers.iter().map(|c| c.id).collect();
        let mut ids = Vec::with_capacity(new.len());
        let mut added = Vec::with_capacity(new.len());
        for (i, n) in new.iter().enumerate() {
            if !known.contains(&n.customer) {
                return Err(Error::UnknownCustomer(n.customer));
            }
            let id = RowId(l.next_row.checked_add(i as u64).ok_or(Error::Overflow)?);
            ids.push(id);
            added.push(Row {
                id,
                source: n.source.clone(),
                status: n.status,
                kind: n.kind,
                customer: n.customer,
                date: n.date,
                amount: n.amount,
                against: n.against,
                corrects: n.corrects,
                unsure: n.unsure,
            });
        }
        let mut all = l.rows.clone();
        all.extend(added.iter().cloned());
        validate(&all)?;
        let digits = l.currency.digits();
        let at = l.table.close_at;
        let lines: Vec<String> = added
            .iter()
            .map(|r| row_line(&l.table.header, |h| cell_for(r, h, digits)))
            .collect();
        l.lines.splice(at..at, lines);
        let next = l.next_row + new.len() as u64;
        set_front_value(&mut l.lines, "books_next_row", &next.to_string());
        self.write_note(LEDGER_FILE, &join_lines(&l.lines, l.eol, l.trailing))?;
        Ok(ids)
    }

    /// Validates `next` (the same rows, same order, some cells changed) and rewrites only the
    /// cells that differ, so spacing and everything the owner added stay as written.
    pub(crate) fn commit_rows(&self, mut l: Ledger, next: &[Row]) -> Result<(), Error> {
        validate(next)?;
        let digits = l.currency.digits();
        for (((line, _), old), new) in l.table.rows.iter().zip(&l.rows).zip(next) {
            for (i, name) in l.table.header.iter().enumerate() {
                let (was, now) = (cell_for(old, name, digits), cell_for(new, name, digits));
                if was != now {
                    l.lines[*line] = replace_cell(&l.lines[*line], i, &now)
                        .ok_or(note_err(*line + 1, "no cell to change"))?;
                }
            }
        }
        self.write_note(LEDGER_FILE, &join_lines(&l.lines, l.eol, l.trailing))
    }

    /// Removes draft rows, so a wrong draft is not permanent. A confirmed row is refused, and so is
    /// a draft that a row outside the set points at. Ids are not reused. All or none.
    pub fn discard_draft(&self, ids: &[RowId]) -> Result<usize, Error> {
        let _g = self.lock(false)?;
        let Some(mut l) = self.load_ledger()? else {
            return match ids.first() {
                Some(id) => Err(Error::UnknownRow(*id)),
                None => Ok(0),
            };
        };
        let wanted: HashSet<RowId> = ids.iter().copied().collect();
        for id in &wanted {
            match l.rows.iter().find(|r| r.id == *id) {
                None => return Err(Error::UnknownRow(*id)),
                Some(r) if r.status != Status::Draft => return Err(Error::NotDraft(*id)),
                Some(_) => {}
            }
        }
        for r in l.rows.iter().filter(|r| !wanted.contains(&r.id)) {
            for target in [r.against, r.corrects].into_iter().flatten() {
                if wanted.contains(&target) {
                    return Err(Error::HasDependents(target));
                }
            }
        }
        if wanted.is_empty() {
            return Ok(0);
        }
        let rest: Vec<Row> = l
            .rows
            .iter()
            .filter(|r| !wanted.contains(&r.id))
            .cloned()
            .collect();
        validate(&rest)?;
        let drop: HashSet<usize> = l
            .table
            .rows
            .iter()
            .zip(&l.rows)
            .filter(|(_, r)| wanted.contains(&r.id))
            .map(|((line, _), _)| *line)
            .collect();
        drop_lines(&mut l.lines, &drop);
        set_front_value(&mut l.lines, "books_next_row", &l.next_row.to_string());
        self.write_note(LEDGER_FILE, &join_lines(&l.lines, l.eol, l.trailing))?;
        Ok(wanted.len())
    }

    /// Removes one customer and every row that names them, from both notes, and sweeps the exchange
    /// snapshots. Ids are not reused: the counters are left as they are.
    ///
    /// The order is the crash plan: snapshots first, then ledger rows, then the customer line last,
    /// so a crash always leaves the customer there to prompt a rerun, and a rerun sweeps again. An
    /// id that never existed (not below the id counter and not in the notes) changes nothing at
    /// all, snapshots and temp files included. An id that existed and is gone may sweep again.
    ///
    /// This path reads only the `customer` and `id` columns by header, so a hand edit that breaks
    /// some other row cannot stop it. It also deletes both temp files a crashed write may have left.
    pub fn remove_customer(&self, id: CustomerId) -> Result<Removal, Error> {
        self.remove_customer_until(id, None)
    }

    /// For tests only: fails with an I/O error just before `stage`, as a crash would.
    #[doc(hidden)]
    pub fn remove_customer_failing_before(
        &self,
        id: CustomerId,
        stage: RemovalStage,
    ) -> Result<Removal, Error> {
        self.remove_customer_until(id, Some(stage))
    }

    fn remove_customer_until(
        &self,
        id: CustomerId,
        fail_before: Option<RemovalStage>,
    ) -> Result<Removal, Error> {
        let _g = self.lock(false)?;
        let crash = |at: RemovalStage| {
            if fail_before == Some(at) {
                Err(Error::Io(std::io::Error::other("simulated crash")))
            } else {
                Ok(())
            }
        };
        for name in [LEDGER_FILE, CUSTOMERS_FILE] {
            self.check_links(Some(name))?;
        }
        if !self.ever_existed(id)? {
            return Ok(Removal::default());
        }
        // Read only: a note drop_matching would refuse must stop us before anything is deleted.
        self.drop_plan(LEDGER_FILE, "customer")?;
        self.drop_plan(CUSTOMERS_FILE, "id")?;
        for name in [LEDGER_FILE, CUSTOMERS_FILE] {
            match std::fs::remove_file(self.file_path(&format!(".{name}.tmp"))) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
        }
        crash(RemovalStage::Exchange)?;
        let exchange_files = self.clear_exchange()?;
        crash(RemovalStage::Ledger)?;
        let (rows, bad_rows) = self.drop_matching(LEDGER_FILE, "customer", id)?;
        crash(RemovalStage::Customers)?;
        let (customers, bad_names) = self.drop_matching(CUSTOMERS_FILE, "id", id)?;
        Ok(Removal {
            rows,
            customers,
            unreadable: bad_rows + bad_names,
            exchange_files,
        })
    }

    /// The customer line for `id`, read by the `id` and `name` columns only, so a hand edit on any
    /// other line or column cannot stop it. `None` when the file or the line is missing. A line
    /// whose name cannot be placed (more cells than the header) is an error, never a guess.
    pub fn customer_lenient(&self, id: CustomerId) -> Result<Option<Customer>, Error> {
        let Some(found) = self.lookup_customer(id)? else {
            return Ok(None);
        };
        match found.line {
            None => Ok(None),
            Some((_, Some(name))) => Ok(Some(Customer { id, name })),
            Some((line, None)) => Err(note_err(line + 1, "the name cannot be read")),
        }
    }

    /// `None` when `id` never existed. Otherwise how many ledger lines still name it, a line too
    /// broken to place included. Read only.
    pub fn ledger_lines_naming(&self, id: CustomerId) -> Result<Option<usize>, Error> {
        if !self.ever_existed(id)? {
            return Ok(None);
        }
        Ok(Some(self.count_ledger(id, true)?))
    }

    fn lookup_customer(&self, id: CustomerId) -> Result<Option<Lookup>, Error> {
        let Some(note) = self.read_note(CUSTOMERS_FILE)? else {
            return Ok(None);
        };
        let (lines, _, _) = split_lines(&note);
        let table = parse_table(&lines).ok_or(note_err(1, "no sheet block"))?;
        let id_col = table
            .col("id")
            .ok_or(note_err(table.header_at + 1, "a column is missing"))?;
        let name_col = table.col("name");
        let want = id.to_string();
        let line = table
            .rows
            .iter()
            .find(|(_, cells)| cells.get(id_col).is_some_and(|c| *c == want))
            .map(|(line, cells)| {
                let name = name_col
                    .filter(|_| cells.len() <= table.header.len())
                    .and_then(|i| cells.get(i))
                    .map(|n| read_text(n));
                (*line, name)
            });
        Ok(Some(Lookup { lines, line }))
    }

    /// True when `id` is a line in `customers.md`, names a row of `ledger.md` (a hand deleted
    /// customer line or note leaves those), or is below the id counter (ids are never reused, so a
    /// lower one was issued). Reads no column but `id` and `customer`.
    fn ever_existed(&self, id: CustomerId) -> Result<bool, Error> {
        let found = self.lookup_customer(id)?;
        let listed = found.as_ref().is_some_and(|f| f.line.is_some());
        if listed || self.count_ledger(id, false)? > 0 {
            return Ok(true);
        }
        // The counter is read only when nothing names the id, so a broken one cannot block a
        // customer who is listed.
        let Some(found) = found else {
            return Ok(false);
        };
        let stored = front_value(&found.lines, "books_next_customer")
            .ok_or(note_err(1, "an id counter is missing"))?
            .parse::<u64>()
            .map_err(|_| note_err(1, "an id counter cannot be read"))?;
        Ok(id.0 >= 1 && id.0 < stored)
    }

    /// Ledger lines whose `customer` cell is `id`. With `any_cell_if_shifted`, a line with more
    /// cells than the header also counts when any cell is `id`: too weak to prove the id existed,
    /// enough to say something may be left.
    fn count_ledger(&self, id: CustomerId, any_cell_if_shifted: bool) -> Result<usize, Error> {
        let Some(note) = self.read_note(LEDGER_FILE)? else {
            return Ok(0);
        };
        let (lines, _, _) = split_lines(&note);
        let table = parse_table(&lines).ok_or(note_err(1, "no sheet block"))?;
        let col = table
            .col("customer")
            .ok_or(note_err(table.header_at + 1, "a column is missing"))?;
        let want = id.to_string();
        Ok(table
            .rows
            .iter()
            .filter(|(_, cells)| {
                if any_cell_if_shifted && cells.len() > table.header.len() {
                    cells.contains(&want)
                } else {
                    cells.get(col).is_some_and(|c| *c == want)
                }
            })
            .count())
    }

    /// Runs `f` while holding the write locks every change to the books takes, so a removal or an
    /// edit cannot land halfway through it. Reads (`rows`, `customers`) take no lock and are safe
    /// inside. Do not call another writing method of `Books` from `f`: the lock is not reentrant.
    pub fn with_write_lock<T>(&self, f: impl FnOnce() -> T) -> Result<T, Error> {
        let _g = self.lock(false)?;
        Ok(f())
    }

    /// Deletes every file under the exchange folder and counts them. A link is removed, never
    /// followed; the folder itself stays.
    fn clear_exchange(&self) -> Result<usize, Error> {
        fn sweep(dir: &Path) -> std::io::Result<usize> {
            let mut n = 0;
            for entry in std::fs::read_dir(dir)? {
                let path = entry?.path();
                if std::fs::symlink_metadata(&path)?.is_dir() {
                    n += sweep(&path)?;
                    std::fs::remove_dir(&path)?;
                } else {
                    std::fs::remove_file(&path)?;
                    n += 1;
                }
            }
            Ok(n)
        }
        let dir = self.vault.join(EXCHANGE_REL);
        self.check_links(None)?;
        match std::fs::symlink_metadata(&dir) {
            Ok(m) if m.file_type().is_symlink() => {
                std::fs::remove_file(&dir)?;
                Ok(1)
            }
            Ok(m) if m.is_dir() => Ok(sweep(&dir)?),
            Ok(_) => {
                std::fs::remove_file(&dir)?;
                Ok(1)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(0),
            Err(e) => Err(e.into()),
        }
    }

    /// Reads `file` and finds `column`, the one parse `drop_matching` needs. `None` for a missing
    /// note; the error is the one a drop would return.
    fn drop_plan(&self, file: &str, column: &str) -> Result<Option<DropPlan>, Error> {
        let Some(note) = self.read_note(file)? else {
            return Ok(None);
        };
        let (lines, eol, trailing) = split_lines(&note);
        let table = parse_table(&lines).ok_or(note_err(1, "no sheet block"))?;
        let col = table
            .col(column)
            .ok_or(note_err(table.header_at + 1, "a column is missing"))?;
        Ok(Some(DropPlan {
            lines,
            eol,
            trailing,
            table,
            col,
        }))
    }

    /// Drops every table line of `file` whose `column` cell is `id`, and counts the shifted lines
    /// that name the id but cannot be placed.
    fn drop_matching(
        &self,
        file: &str,
        column: &str,
        id: CustomerId,
    ) -> Result<(usize, usize), Error> {
        let Some(DropPlan {
            mut lines,
            eol,
            trailing,
            table,
            col,
        }) = self.drop_plan(file, column)?
        else {
            return Ok((0, 0));
        };
        let want = id.to_string();
        let (shifted, placed): (Vec<_>, Vec<_>) = table
            .rows
            .iter()
            .partition(|(_, cells)| cells.len() > table.header.len());
        let unreadable = shifted
            .iter()
            .filter(|(_, cells)| cells.contains(&want))
            .count();
        let drop: HashSet<usize> = placed
            .iter()
            .filter(|(_, cells)| cells.get(col).is_some_and(|c| *c == want))
            .map(|(line, _)| *line)
            .collect();
        if drop.is_empty() {
            return Ok((0, unreadable));
        }
        drop_lines(&mut lines, &drop);
        self.write_note(file, &join_lines(&lines, eol, trailing))?;
        Ok((drop.len(), unreadable))
    }
}

struct DropPlan {
    lines: Vec<String>,
    eol: &'static str,
    trailing: bool,
    table: Table,
    col: usize,
}

fn drop_lines(lines: &mut Vec<String>, drop: &HashSet<usize>) {
    let mut index = 0;
    lines.retain(|_| {
        index += 1;
        !drop.contains(&(index - 1))
    });
}

fn cell_for(r: &Row, header: &str, digits: u8) -> String {
    let raw = |s: &str| write_raw(s);
    match header {
        "id" => raw(&r.id.to_string()),
        "status" => raw(r.status.as_str()),
        "kind" => raw(r.kind.as_str()),
        "customer" => raw(&r.customer.to_string()),
        "date" => raw(&r.date.format("%Y-%m-%d").to_string()),
        "source" => write_text(&r.source),
        "against" => r.against.map(|a| raw(&a.to_string())).unwrap_or_default(),
        "review" => raw(if r.unsure { "unsure" } else { "ok" }),
        "corrects" => r.corrects.map(|a| raw(&a.to_string())).unwrap_or_default(),
        "amount" => raw(&format_minor(r.amount, digits)),
        _ => String::new(),
    }
}

fn read_row(table: &Table, line: usize, cells: &[String], digits: u8) -> Result<Row, Error> {
    let at = |name: &str| -> &str {
        table
            .col(name)
            .and_then(|i| cells.get(i))
            .map_or("", String::as_str)
    };
    let pointer = |name: &str| -> Result<Option<RowId>, Error> {
        match at(name) {
            "" => Ok(None),
            s => RowId::parse(s)
                .map(Some)
                .ok_or(note_err(line, "bad row pointer")),
        }
    };
    let unsure = match at("review") {
        "ok" => false,
        "unsure" => true,
        _ => return Err(note_err(line, "bad review")),
    };
    Ok(Row {
        id: RowId::parse(at("id")).ok_or(note_err(line, "bad row id"))?,
        source: read_text(at("source")),
        status: Status::parse(at("status")).ok_or(note_err(line, "bad status"))?,
        kind: Kind::parse(at("kind")).ok_or(note_err(line, "bad kind"))?,
        customer: CustomerId::parse(at("customer")).ok_or(note_err(line, "bad customer id"))?,
        date: NaiveDate::parse_from_str(at("date"), "%Y-%m-%d")
            .ok()
            .filter(|d| d.format("%Y-%m-%d").to_string() == at("date"))
            .ok_or(note_err(line, "bad date"))?,
        amount: parse_minor(at("amount"), digits).map_err(|_| note_err(line, "bad amount"))?,
        against: pointer("against")?,
        corrects: pointer("corrects")?,
        unsure,
    })
}

/// Creates the books folder `0700`, and tightens one that already exists with a looser mode.
fn ensure_private_dir(dir: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)?;
    #[cfg(unix)]
    std::fs::set_permissions(dir, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    Ok(())
}

/// Writes next to the target and renames over it, so a reader never sees half a file and a crash
/// leaves the old one. Folder `0700`, file `0600`.
fn write_private_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| std::io::Error::other("books path has no folder"))?;
    ensure_private_dir(dir)?;
    let name = path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let tmp = dir.join(format!(".{name}.tmp"));
    // A stale temp file from a crash may have looser permissions; start from nothing.
    let _ = std::fs::remove_file(&tmp);
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    let mut file = opts.open(&tmp)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    std::fs::rename(&tmp, path)
}
