//! Where the ledger lives on disk and how a batch of messages gets into it. The one writer, so the
//! CLI, the phone route and any later caller share one set of rules: the same file, a private
//! mode, an atomic replace and a single lock against two imports at once.

use crate::export::drafts_with_payees;
use crate::ledger::{self, Edit, EditOutcome, EditResult, LedgerError, ReviewRow, STATUS_DRAFT};
use crate::parse::is_one_time_code;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Under `_data/`, which agent read tools refuse and the vault listing skips.
pub const LEDGER_REL: &str = "_data/finance/ledger.md";

/// One message as the phone hands it over.
#[derive(Debug, Clone, Deserialize)]
pub struct Message {
    pub sender: String,
    /// When the phone received it, in milliseconds.
    pub date: i64,
    pub body: String,
}

/// What an import did, in numbers only. Safe to show a model, a log or an inbox.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Receipt {
    /// Messages handed over.
    pub seen: usize,
    /// Messages from a sender outside the allowlist, dropped before parsing.
    pub ignored: usize,
    /// Transactions found in the messages that were read.
    pub transactions: usize,
    /// Rows new to the ledger.
    pub added: usize,
    /// Rows now waiting for the owner to confirm.
    pub waiting_for_review: usize,
    /// Allowlisted messages dropped as one-time codes before parsing. The phone does not filter them.
    pub one_time_codes: usize,
    /// Allowlisted messages that gave no draft. Counted, never guessed. Promotions and notices are
    /// included, so a high number is not by itself a sign of a parser fault.
    pub unreadable: usize,
}

static WRITE_LOCK: Mutex<()> = Mutex::new(());

pub fn ledger_path(vault: &Path) -> PathBuf {
    vault.join(LEDGER_REL)
}

/// Parses `messages` from `senders` only and adds the new transactions to the vault's ledger.
/// A sender not in the list is dropped before its text is looked at. `payee_code` turns a name or
/// number into the opaque code the ledger keeps.
pub fn import_messages(
    vault: &Path,
    messages: &[Message],
    senders: &[&str],
    payee_code: &dyn Fn(&str) -> String,
) -> std::io::Result<Receipt> {
    let kept: Vec<&Message> = messages
        .iter()
        .filter(|m| senders.iter().any(|s| s.eq_ignore_ascii_case(&m.sender)))
        .collect();
    let (codes, readable): (Vec<&Message>, Vec<&Message>) =
        kept.iter().partition(|m| is_one_time_code(&m.body));
    let drafts = drafts_with_payees(
        readable
            .iter()
            .map(|m| (m.sender.as_str(), m.date, m.body.as_str())),
        payee_code,
    );
    // drafts_with_payees never dedupes or adds, so this cannot underflow.
    let unreadable = readable.len() - drafts.len();
    let _guard = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = ledger_path(vault);
    let existing = match std::fs::read_to_string(&path) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let (note, added) = ledger::import(existing.as_deref(), &drafts).map_err(store_error)?;
    if existing.as_deref() != Some(note.as_str()) {
        write_private_atomic(&path, &note)?;
    }
    Ok(Receipt {
        seen: messages.len(),
        ignored: messages.len() - kept.len(),
        transactions: drafts.len(),
        added,
        waiting_for_review: count_waiting(&note),
        one_time_codes: codes.len(),
        unreadable,
    })
}

fn store_error(err: LedgerError) -> std::io::Error {
    std::io::Error::other(err)
}

/// The draft rows of the ledger, or `ledger_unreadable` for a non-blank note with no readable
/// sheet. A vault with no ledger yet has no drafts.
pub fn list_drafts(vault: &Path) -> std::io::Result<Vec<ReviewRow>> {
    let path = ledger_path(vault);
    let note = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    ledger::draft_rows(&note).map_err(store_error)
}

/// Applies a batch of review edits with one read and at most one atomic write. Invalid edits are
/// refused before anything is read or written.
pub fn apply_edits(vault: &Path, edits: &[Edit]) -> std::io::Result<Vec<EditResult>> {
    ledger::validate_edits(edits).map_err(store_error)?;
    let _guard = WRITE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = ledger_path(vault);
    let existing = match std::fs::read_to_string(&path) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let Some(text) = existing.as_deref() else {
        return Ok(edits
            .iter()
            .map(|edit| EditResult {
                key: edit.key.clone(),
                result: EditOutcome::Missing,
            })
            .collect());
    };
    let (note, results) = ledger::apply_edits(text, edits).map_err(store_error)?;
    if text != note {
        write_private_atomic(&path, &note)?;
    }
    Ok(results)
}

/// What the owner may be reminded of: numbers and a date, never an amount, a name or an id.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    pub rows: usize,
    pub waiting_for_review: usize,
    /// The date of the newest transaction in the ledger, `YYYY-MM-DD`.
    pub latest_date: Option<String>,
}

/// None when there is no ledger yet: a person who never imported is never nudged.
pub fn summary(vault: &Path) -> Option<Summary> {
    let note = std::fs::read_to_string(ledger_path(vault)).ok()?;
    let rows = ledger::parse_rows(&note);
    Some(Summary {
        rows: rows.len(),
        waiting_for_review: rows.iter().filter(|r| r.cells[6] == STATUS_DRAFT).count(),
        latest_date: rows
            .iter()
            .map(|r| r.cells[0].clone())
            .filter(|d| !d.is_empty())
            .max(),
    })
}

fn count_waiting(note: &str) -> usize {
    ledger::parse_rows(note)
        .iter()
        .filter(|r| r.cells[6] == STATUS_DRAFT)
        .count()
}

/// Writes next to the target and renames over it, so a reader never sees half a file and a crash
/// leaves the old ledger. The file is readable by its owner only.
fn write_private_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| std::io::Error::other("ledger path has no folder"))?;
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(".ledger.md.tmp");
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    let mut file = opts.open(&tmp)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SENT: &str = "You have sent UGX 32,000 to <NAME>, 0700000000 on 2026-03-04 10:11:12, fee: 218. Reason: . New balance: 80,455. ID :47152250553.";

    fn code(s: &str) -> String {
        format!("c{}", s.len())
    }

    fn msg(sender: &str, body: &str) -> Message {
        Message {
            sender: sender.into(),
            date: 1_772_600_000_000,
            body: body.into(),
        }
    }

    #[test]
    fn a_sender_outside_the_allowlist_is_dropped_before_parsing() {
        let dir = tempfile::tempdir().unwrap();
        let r = import_messages(
            dir.path(),
            &[msg("MTNMobMoney", SENT), msg("SOMEBANK", SENT)],
            &["MTNMobMoney"],
            &code,
        )
        .unwrap();
        assert_eq!((r.seen, r.ignored, r.transactions, r.added), (2, 1, 1, 1));
    }

    #[test]
    fn a_one_time_code_message_is_dropped_before_parsing() {
        let dir = tempfile::tempdir().unwrap();
        let coded = format!("<#> {SENT}");
        let r = import_messages(
            dir.path(),
            &[msg("MTNMobMoney", &coded)],
            &["MTNMobMoney"],
            &code,
        )
        .unwrap();
        assert_eq!(
            (r.transactions, r.one_time_codes, r.unreadable, r.added),
            (0, 1, 0, 0)
        );
    }

    #[test]
    fn a_transaction_with_the_marker_inside_it_is_imported() {
        let dir = tempfile::tempdir().unwrap();
        let body = SENT.replace("Reason: .", "Reason: <#> rent.");
        let r = import_messages(
            dir.path(),
            &[msg("MTNMobMoney", &body)],
            &["MTNMobMoney"],
            &code,
        )
        .unwrap();
        assert_eq!((r.transactions, r.one_time_codes, r.added), (1, 0, 1));
    }

    #[test]
    fn an_unparsable_allowlisted_message_is_counted_unreadable_and_adds_no_row() {
        let dir = tempfile::tempdir().unwrap();
        import_messages(
            dir.path(),
            &[msg("MTNMobMoney", SENT)],
            &["MTNMobMoney"],
            &code,
        )
        .unwrap();
        let before = std::fs::read(ledger_path(dir.path())).unwrap();
        let r = import_messages(
            dir.path(),
            &[
                msg("MTNMobMoney", "Your code is 123456"),
                msg("MTNMobMoney", "Dial *165#"),
            ],
            &["MTNMobMoney"],
            &code,
        )
        .unwrap();
        assert_eq!(
            (r.unreadable, r.one_time_codes, r.transactions, r.added),
            (2, 0, 0, 0)
        );
        assert_eq!(before, std::fs::read(ledger_path(dir.path())).unwrap());
    }

    #[test]
    fn counts_balance_for_duplicates_failed_requested_codes_and_empty_input() {
        let dir = tempfile::tempdir().unwrap();
        let empty = import_messages(dir.path(), &[], &["MTNMobMoney"], &code).unwrap();
        assert_eq!(
            (
                empty.seen,
                empty.ignored,
                empty.one_time_codes,
                empty.unreadable,
                empty.transactions
            ),
            (0, 0, 0, 0, 0)
        );
        let failed = "Your payment of UGX 5,000 to <NAME> has failed. ID: 1000000009.";
        let requested =
            "You have requested a withdrawal of UGX 20,000 from <NAME>. ID: 1000000010.";
        let batch = [
            msg("MTNMobMoney", SENT),
            msg("MTNMobMoney", SENT),
            msg("MTNMobMoney", failed),
            msg("MTNMobMoney", requested),
            msg("MTNMobMoney", "<#> code 123456"),
            msg("MTNMobMoney", "Pay with MoMo! Dial *677#"),
            msg("SOMEBANK", SENT),
        ];
        let r = import_messages(dir.path(), &batch, &["MTNMobMoney"], &code).unwrap();
        assert_eq!((r.seen, r.ignored, r.one_time_codes), (7, 1, 1));
        assert_eq!((r.transactions, r.unreadable), (4, 1));
        assert_eq!(
            r.ignored + r.one_time_codes + r.transactions + r.unreadable,
            r.seen
        );
        // Failed and requested drafts make no row, and the duplicate is skipped.
        assert_eq!(r.added, 1);
    }

    #[test]
    fn importing_the_same_batch_twice_adds_nothing_and_counts_the_drafts() {
        let dir = tempfile::tempdir().unwrap();
        let batch = [msg("MTNMobMoney", SENT)];
        import_messages(dir.path(), &batch, &["MTNMobMoney"], &code).unwrap();
        let again = import_messages(dir.path(), &batch, &["MTNMobMoney"], &code).unwrap();
        assert_eq!((again.added, again.waiting_for_review), (0, 1));
    }

    #[cfg(unix)]
    #[test]
    fn the_ledger_is_private_and_no_temp_file_is_left() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        import_messages(
            dir.path(),
            &[msg("MTNMobMoney", SENT)],
            &["MTNMobMoney"],
            &code,
        )
        .unwrap();
        let mode = std::fs::metadata(ledger_path(dir.path()))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0, "group and other have no access");
        assert!(!dir.path().join("_data/finance/.ledger.md.tmp").exists());
    }

    #[test]
    fn a_summary_is_counts_and_a_date_and_none_before_the_first_import() {
        let dir = tempfile::tempdir().unwrap();
        assert!(summary(dir.path()).is_none());
        import_messages(
            dir.path(),
            &[msg("MTNMobMoney", SENT)],
            &["MTNMobMoney"],
            &code,
        )
        .unwrap();
        let s = summary(dir.path()).unwrap();
        assert_eq!((s.rows, s.waiting_for_review), (1, 1));
        assert_eq!(s.latest_date.as_deref(), Some("2026-03-04"));
    }

    #[test]
    fn the_receipt_holds_numbers_only() {
        let json = serde_json::to_string(&Receipt::default()).unwrap();
        assert!(
            !json.contains('"') || json.matches('"').count() == 14,
            "only seven numeric fields: {json}"
        );
    }

    #[test]
    fn a_non_blank_unreadable_ledger_fails_without_changing_a_byte() {
        let dir = tempfile::tempdir().unwrap();
        let path = ledger_path(dir.path());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let original = b"# My notes\r\n\r\nNot a ledger table.\r\n";
        std::fs::write(&path, original).unwrap();
        let err = import_messages(
            dir.path(),
            &[msg("MTNMobMoney", SENT)],
            &["MTNMobMoney"],
            &code,
        )
        .unwrap_err();
        assert_eq!(err.to_string(), ledger::LEDGER_UNREADABLE);
        assert_eq!(std::fs::read(&path).unwrap(), original);

        let edit = Edit {
            key: "key".into(),
            expect: ledger::Expect {
                status: "draft".into(),
                category: "unknown".into(),
                flow: "outflow".into(),
            },
            category: Some("rent".into()),
            flow: None,
            status: None,
        };
        let err = apply_edits(dir.path(), &[edit]).unwrap_err();
        assert_eq!(err.to_string(), ledger::LEDGER_UNREADABLE);
        assert_eq!(std::fs::read(&path).unwrap(), original);
        assert!(list_drafts(dir.path()).is_err());
    }

    #[test]
    fn drafts_are_listed_and_a_batch_of_edits_writes_once() {
        let dir = tempfile::tempdir().unwrap();
        import_messages(
            dir.path(),
            &[msg("MTNMobMoney", SENT)],
            &["MTNMobMoney"],
            &code,
        )
        .unwrap();
        let rows = list_drafts(dir.path()).unwrap();
        assert_eq!(rows.len(), 1);
        let row = &rows[0];
        let stale = Edit {
            key: "missing".into(),
            expect: ledger::Expect {
                status: row.status.clone(),
                category: row.category.clone(),
                flow: row.flow.clone(),
            },
            category: Some("rent".into()),
            flow: None,
            status: None,
        };
        let good = Edit {
            key: row.key.clone(),
            expect: ledger::Expect {
                status: row.status.clone(),
                category: row.category.clone(),
                flow: row.flow.clone(),
            },
            category: Some("Food | Drink".into()),
            flow: Some("outflow".into()),
            status: Some("confirmed".into()),
        };
        let results = apply_edits(dir.path(), &[stale, good]).unwrap();
        assert_eq!(
            results.iter().map(|r| r.result).collect::<Vec<_>>(),
            vec![EditOutcome::Missing, EditOutcome::Applied]
        );
        assert!(list_drafts(dir.path()).unwrap().is_empty());
        let note = std::fs::read_to_string(ledger_path(dir.path())).unwrap();
        assert!(note.contains("Food \\| Drink"));
        assert!(!dir.path().join("_data/finance/.ledger.md.tmp").exists());
    }
}
