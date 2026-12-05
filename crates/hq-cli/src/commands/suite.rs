//! `hq suite`: the HQ Suite from the command line. Argument handling only; the work is in
//! `hq-suite-adapter` and the crates under `crates/suite/`. See `docs/suite/README.md`.

use std::path::PathBuf;

use anyhow::Result;
use clap::Subcommand;
use hq_core::config::HqConfig;

#[derive(Subcommand)]
pub enum SuiteCommand {
    /// Measure what shrinking a folder of documents would save, and what it would cost.
    ///
    /// Reads the folder and writes nothing except the report you ask for. The report holds
    /// numbers and format classes only (no file names, paths or content), so you can read it
    /// before anyone else does. See docs/suite/MEASURE.md.
    Measure {
        /// The folder to look at (its sub-folders are included; links are not followed)
        folder: PathBuf,
        /// A picture encoder to try, such as jpeg:75, png, webp-lossless or webp:80. Repeat for several.
        /// Without it, every encoder this build has is tried.
        #[arg(long = "encoder", value_name = "NAME[:QUALITY]")]
        encoders: Vec<String>,
        /// Scale pictures down to this long edge before encoding, as shrinking would (default 1600)
        #[arg(long, value_name = "PIXELS")]
        max_long_edge: Option<u32>,
        /// Do not decode pictures with more pixels than this (default 50 million)
        #[arg(long, value_name = "PIXELS")]
        max_pixels: Option<u64>,
        /// Look at no more than this many files (default 5000)
        #[arg(long, value_name = "N")]
        max_files: Option<usize>,
        /// Also write the JSON report to this new file (an existing file is never replaced)
        #[arg(long, value_name = "FILE")]
        out: Option<PathBuf>,
        /// Print the JSON report instead of the table
        #[arg(long)]
        json: bool,
    },

    /// Make a document smaller: keep its text and pictures as a note, set the original aside
    ///
    /// Shows what would be saved and what is left out, and moves nothing until you agree. The
    /// original goes to the vault's trash, where it stays for 30 days.
    Shrink {
        /// The file, in the vault (a vault-relative path, or one inside the vault folder)
        file: PathBuf,
        /// Agree to move the original to the trash without asking
        #[arg(long)]
        yes: bool,
    },
    /// Agree to a prepared shrink: move its original to the trash
    Confirm { job: String },
    /// Leave a prepared shrink undone: removes the new note, the original is not touched
    Abandon { job: String },
    /// Bring an original back (from the trash, or from the sink it was sealed into) and mark the note
    Undo { job: String },
    /// Seal a prepared document's original into a sink and remove it from this phone
    ///
    /// The original is read back from the sink before it is removed. You are asked for the sink's
    /// recovery code (or give it in HQ_SUITE_RECOVERY_CODE).
    Offload {
        job: String,
        /// The sink's name, from `hq suite sink list`
        #[arg(long)]
        sink: String,
    },
    /// Put back every original a restored vault's notes say were sealed into a sink
    RestoreOriginals {
        #[arg(long)]
        sink: String,
    },
    /// Fetch a spread of stored originals from a sink and check each opens and matches
    RestoreDrill {
        sink: String,
        /// How many to check (default 20)
        #[arg(long)]
        sample: Option<usize>,
    },
    /// Folders that keep originals sealed away from this phone: a card, a drive, another machine
    Sink {
        #[command(subcommand)]
        command: SinkCommand,
    },
    /// List shrink jobs and where each stands
    Jobs,
    /// Finish or resume jobs a crash or a restart interrupted
    Recover,
    /// Render a note as a Word file, pictures included
    Docx {
        /// The note, in the vault
        note: PathBuf,
        /// Where to write it (default: beside the note; an existing file is never replaced)
        #[arg(long, value_name = "FILE")]
        out: Option<PathBuf>,
    },
    /// Write a slides note as a PowerPoint file: the level 1 heading is the deck title, each level 2 heading a card
    Pptx {
        /// The note, in the vault
        note: PathBuf,
        /// Where to write it (default: beside the note; an existing file is never replaced)
        #[arg(long, value_name = "FILE")]
        out: Option<PathBuf>,
    },
    /// How often the formula engine gives the answer a workbook has saved (counts only, shareable)
    CalcCheck { file: PathBuf },
    /// Bring a workbook (.xlsx, such as a Google Sheets download) in as one native sheet note
    ///
    /// Runs on this machine only: no network, no model. Each visible tab becomes a sheet of one
    /// note, cell positions are kept, and a formula this build can calculate stays a formula. One it
    /// cannot (ARRAYFORMULA, FILTER, SORT, GOOGLEFINANCE and so on) is saved as the value the file
    /// held, and the report says how many and why. The note goes in `_data/imports` unless you
    /// name a folder: `_data` is private (agents cannot read it, the search index skips it). The
    /// original file is never touched or deleted.
    ImportWorkbook {
        file: PathBuf,
        /// The note's title (default: the file's name)
        #[arg(long)]
        title: Option<String>,
        /// A vault folder for the note (default: _data/imports)
        #[arg(long)]
        folder: Option<String>,
    },
    /// Check that a Word file survives the suite: read it, render it, read the render, compare
    Check { file: PathBuf },
    /// What the suite holds, in words, and what `Exports/` and uploads hold beside it; with --tidy
    /// also removes what nothing needs
    ///
    /// The second part only reports (folders, exact duplicates, dashboard snapshots beyond the
    /// newest 7 per note) and never removes anything, with or without --tidy.
    ///
    /// Tidying removes pictures no note links to, marks notes whose original the trash has
    /// cleaned up, and, when `suite.budget_mb` is set and passed, clears temporary files and then
    /// originals older than `suite.cold_window_days`.
    Storage {
        /// Run the governor's pass now
        #[arg(long)]
        tidy: bool,
    },
    /// Move old dashboard snapshots and exact duplicate uploads to the trash (a dry run unless --apply)
    ///
    /// Looks at the notes listed in `suite.dashboard_refresh` (`notes` and `files`): the newest exports of
    /// each stay, and nothing younger than 7 days is touched. Of files in `_media/<date>/` and
    /// `_media/web/<date>/` with identical bytes, one stays; the others go only when no note and
    /// no chat message mentions them. Files move to `_trash/<day>/` (kept 30 days) and each move
    /// is logged in `_data/suite/prune-log.jsonl`. Without `--apply` nothing is changed.
    Prune {
        /// Do it; without this the command only reports
        #[arg(long)]
        apply: bool,
        /// Newest snapshots kept per dashboard and format
        #[arg(long, default_value_t = 7)]
        keep: usize,
    },
}

#[derive(Subcommand)]
pub enum SinkCommand {
    /// Make a sink in a folder and show its recovery code (once)
    Add {
        /// A short name: lowercase letters, digits and dashes
        name: String,
        /// The folder, outside the vault
        folder: PathBuf,
    },
    /// List the sinks and whether each can be reached now
    List,
    /// Add a sink that already exists (from another machine or an earlier phone), after checking its code
    Register { folder: PathBuf },
    /// Make a sink kept by a paired machine, reached through a loopback forward, and show its recovery code (once)
    AddPeer {
        /// A short name: lowercase letters, digits and dashes
        name: String,
        /// The forwarded address of the peer's store, such as 127.0.0.1:5700
        addr: String,
    },
    /// Add a sink a paired machine already keeps (this phone was replaced), after checking its code
    RegisterPeer {
        /// The forwarded address of the peer's store, such as 127.0.0.1:5700
        addr: String,
    },
    /// Keep sealed originals for another machine's sink, on this machine's loopback address
    PeerServe {
        /// Where to keep them
        dir: PathBuf,
        #[arg(long, default_value_t = 5700)]
        port: u16,
    },
}

#[cfg(feature = "suite")]
pub async fn run(config: &HqConfig, command: SuiteCommand) -> Result<()> {
    use hq_suite_adapter::measure::{Request, run as measure};
    use hq_suite_adapter::shrink;
    let vault = &config.vault_path;
    match command {
        SuiteCommand::Shrink { file, yes } => shrink::shrink(vault, &file, yes).await,
        SuiteCommand::Confirm { job } => shrink::confirm(vault, &job),
        SuiteCommand::Abandon { job } => shrink::abandon(vault, &job),
        SuiteCommand::Undo { job } => {
            if hq_suite_adapter::sinks::undo(vault, &job)? {
                Ok(())
            } else {
                shrink::undo(vault, &job)
            }
        }
        SuiteCommand::Offload { job, sink } => hq_suite_adapter::sinks::offload(vault, &job, &sink),
        SuiteCommand::RestoreOriginals { sink } => {
            hq_suite_adapter::sinks::restore_all(vault, &sink)
        }
        SuiteCommand::RestoreDrill { sink, sample } => {
            hq_suite_adapter::sinks::drill(vault, &sink, sample)
        }
        SuiteCommand::Sink { command } => match command {
            SinkCommand::Add { name, folder } => {
                hq_suite_adapter::sinks::add(vault, &name, &folder)
            }
            SinkCommand::List => hq_suite_adapter::sinks::list(vault),
            SinkCommand::Register { folder } => hq_suite_adapter::sinks::register(vault, &folder),
            SinkCommand::AddPeer { name, addr } => {
                hq_suite_adapter::sinks::add_peer(vault, &name, &addr)
            }
            SinkCommand::RegisterPeer { addr } => {
                hq_suite_adapter::sinks::register_peer(vault, &addr)
            }
            SinkCommand::PeerServe { dir, port } => hq_suite_adapter::sinks::peer_serve(&dir, port),
        },
        SuiteCommand::Jobs => shrink::jobs(vault),
        SuiteCommand::Recover => shrink::recover(vault),
        SuiteCommand::Docx { note, out } => {
            let target = hq_suite_adapter::docs::render(vault, &note, out.as_deref())?;
            println!("Wrote {}", target.display());
            Ok(())
        }
        SuiteCommand::Pptx { note, out } => {
            let made = hq_suite_adapter::docs::render_slides(vault, &note, out.as_deref())?;
            print!("{}", hq_suite_adapter::docs::slides_text(&made));
            Ok(())
        }
        SuiteCommand::CalcCheck { file } => {
            let r = hq_suite_adapter::calc::check(&file)?;
            print!("{}", hq_suite_adapter::calc::report_text(&r));
            Ok(())
        }
        SuiteCommand::ImportWorkbook {
            file,
            title,
            folder,
        } => {
            let opts = hq_suite_adapter::import::ImportOptions { title, folder };
            let r = hq_suite_adapter::import::import_workbook(vault, &file, &opts)?;
            print!("{}", hq_suite_adapter::import::report_text(&r));
            Ok(())
        }
        SuiteCommand::Check { file } => {
            let r = hq_suite_adapter::docs::check(&file).await?;
            print!("{}", hq_suite_adapter::docs::check_text(&r));
            if r.equal {
                Ok(())
            } else {
                anyhow::bail!("the render differs")
            }
        }
        SuiteCommand::Storage { tidy } => {
            use hq_suite_adapter::governor;
            let c = &config.suite;
            if tidy {
                let settings = governor::settings(c.budget_mb, c.cold_window_days);
                let text = governor::outcome_text(&governor::run(vault, &settings)?);
                println!(
                    "{}",
                    if text.is_empty() {
                        "Nothing to tidy."
                    } else {
                        &text
                    }
                );
            }
            println!("{}", governor::storage_overview_text(vault, c.budget_mb));
            Ok(())
        }
        SuiteCommand::Prune { apply, keep } => prune(config, apply, keep),
        SuiteCommand::Measure {
            folder,
            encoders,
            max_long_edge,
            max_pixels,
            max_files,
            out,
            json,
        } => {
            measure(Request {
                folder,
                encoders,
                max_long_edge,
                max_pixels,
                max_files,
                out,
                json,
            })
            .await
        }
    }
}

/// `hq suite prune`: the chat history is asked through the database, which the suite crates do not
/// know about.
#[cfg(feature = "suite")]
fn prune(config: &HqConfig, apply: bool, keep: usize) -> Result<()> {
    use hq_suite_adapter::prune;
    struct Chat(Option<hq_db::Database>);
    impl prune::Mentions for Chat {
        fn mentions(&self, needle: &str) -> Option<bool> {
            self.0
                .as_ref()?
                .with_conn(|c| hq_db::chat::any_message_mentions(c, needle))
                .ok()
        }
    }
    // A note listed twice (a dashboard that is also exported to a file) is one note, not a clash.
    let refresh = &config.suite.dashboard_refresh;
    let notes: std::collections::BTreeSet<&str> = refresh
        .notes
        .iter()
        .map(String::as_str)
        .chain(refresh.files.iter().map(|f| f.note.as_str()))
        .collect();
    let (stems, shared) = prune::split_ambiguous(
        notes
            .into_iter()
            .map(hq_tool_api::files::dashboard_snapshot_stem)
            .collect(),
    );
    let settings = prune::settings(stems, Some(keep));
    // No database means the chat history cannot be read, which keeps every file it might name.
    let chat = Chat(hq_db::Database::open(&config.db_path()).ok());
    let plan = prune::run(&config.vault_path, &settings, &chat, apply)?;
    println!("{}", prune::text(&plan, &settings, apply, &shared));
    Ok(())
}

#[cfg(not(feature = "suite"))]
pub async fn run(_config: &HqConfig, _command: SuiteCommand) -> Result<()> {
    anyhow::bail!("this build of hq has no HQ Suite; build with the `suite` feature")
}
