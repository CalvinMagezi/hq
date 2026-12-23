//! `hq finance`: turn a message export into ledger drafts, entirely on this machine. Argument
//! handling only; the work is in `hq-finance`. Output is counts, never message text.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use hq_core::config::HqConfig;
use hq_finance::{export::export_with_payees, ledger, validate};

/// Where the ledger lives. Under `_data/`, which agent read tools refuse and the vault listing skips.
const LEDGER_REL: &str = "_data/finance/ledger.md";

#[derive(Subcommand)]
pub enum FinanceCommand {
    /// Add transactions from a message export to the ledger as drafts
    ///
    /// The export is a JSON file you chose: a list of { "sender", "date", "body" }. Nothing reads
    /// your inbox, and nothing leaves this machine. Rows already in the ledger are never changed,
    /// so importing the same file twice adds nothing.
    Import {
        /// The export file
        messages: PathBuf,
        /// Show what would be added and write nothing
        #[arg(long)]
        dry_run: bool,
    },
    /// Check an export against the balances the messages report; prints counts only
    Check {
        /// The export file
        messages: PathBuf,
    },
}

/// A run that writes nothing passes no coder, so it does not create the key either.
fn read_drafts(
    messages: &Path,
    code: &dyn Fn(&str) -> String,
) -> Result<Vec<hq_finance::parse::Draft>> {
    let json = std::fs::read_to_string(messages)
        .with_context(|| format!("{} cannot be read", messages.display()))?;
    export_with_payees(&json, code).context("the export is not a list of { sender, date, body }")
}

pub fn run(config: &HqConfig, command: FinanceCommand) -> Result<()> {
    match command {
        FinanceCommand::Import { messages, dry_run } => import(config, &messages, dry_run),
        FinanceCommand::Check { messages } => check(&messages),
    }
}

fn import(config: &HqConfig, messages: &Path, dry_run: bool) -> Result<()> {
    let drafts = if dry_run {
        read_drafts(messages, &|_| String::new())?
    } else {
        read_drafts(messages, &hq_tools::finance::payee_coder())?
    };
    let path = config.vault_path.join(LEDGER_REL);
    if dry_run {
        let existing = read_existing(&path)?;
        let (_note, added) = ledger::import(existing.as_deref(), &drafts)?;
        println!("{} transaction messages found, {added} new", drafts.len());
        println!("dry run: nothing written");
        return Ok(());
    }
    hq_vault::note_lock::bind_vault(&config.vault_path);
    let _held = hq_vault::note_lock::lock_note(LEDGER_REL);
    let existing = read_existing(&path)?;
    let (note, added) = ledger::import(existing.as_deref(), &drafts)?;
    println!("{} transaction messages found, {added} new", drafts.len());
    if existing.as_deref() == Some(note.as_str()) {
        println!("the ledger is up to date");
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        hq_core::fs_private::create_private_dir_all(parent)?;
    }
    hq_core::fs_private::write_private(&path, note)?;
    println!("written to {LEDGER_REL} in the vault; open it in Sheets and confirm each row");
    Ok(())
}

fn read_existing(path: &Path) -> Result<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => bail!("the ledger cannot be read: {e}"),
    }
}

fn check(messages: &Path) -> Result<()> {
    let report = validate::replay(&read_drafts(messages, &|_| String::new())?);
    println!("{}", serde_json::to_string_pretty(&report)?);
    match report.explained_share() {
        Some(s) => println!(
            "{:.0}% of balance gaps are explained by the parsed amounts",
            s * 100.0
        ),
        None => println!("no two messages reported a balance, so nothing could be checked"),
    }
    Ok(())
}
