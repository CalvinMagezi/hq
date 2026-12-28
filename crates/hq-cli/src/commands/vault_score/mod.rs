//! `hq vault score`: how well each read path finds the note that answers a question.
//!
//! The questions, and the notes that answer them, are the owner's own, kept in a note under
//! `Exports/Vault-Score/`. Search leaves `Exports/` out, so the sheet cannot answer its own
//! questions. Each question goes through the same tools a connected agent calls. The result is
//! saved beside the sheet as places and totals only: no question text and no note name. Nothing
//! is sent anywhere. The weekly daemon task `vault-score` calls the same [`refresh`].

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};
use chrono::{DateTime, Local, NaiveDate};
use hq_core::config::HqConfig;
use hq_db::Database;
use hq_tool_api::registry::{ToolRegistry, validate_and_execute};
use hq_vault::VaultClient;
use serde_json::{Value, json};

mod sheet;
#[cfg(test)]
mod tests;

use sheet::{Accepted, Sheet, TOP, Totals};

/// Where the sheet and the results live, under the vault.
const FOLDER: &str = "Exports/Vault-Score";
const SHEET_PREFIX: &str = "vault-score-questions-";
const RESULT_PREFIX: &str = "vault-score-result-";
/// Days between scheduled runs.
const EVERY_DAYS: i64 = 7;

/// One way of reading the vault.
struct ReadPath {
    column: &'static str,
    name: &'static str,
}

const PATHS: [ReadPath; 4] = [
    ReadPath {
        column: "A",
        name: "vault_search",
    },
    ReadPath {
        column: "B",
        name: "find, notes only",
    },
    ReadPath {
        column: "C",
        name: "context_packet",
    },
    ReadPath {
        column: "D",
        name: "vault_search, keywords",
    },
];

/// What a path answered: note paths, best first, and whether it said the match was weak.
struct Answer {
    paths: Vec<String>,
    said: Option<String>,
}

async fn ask(registry: &ToolRegistry, column: &str, question: &sheet::Question) -> Result<Answer> {
    let (tool, args, rows) = match column {
        "A" => ("vault_search", json!({"query": question.text}), "/results"),
        "B" => ("find", json!({"query": question.text}), "/hits"),
        "C" => (
            "context_packet",
            json!({"queries": [question.text]}),
            "/packet/entries",
        ),
        _ => (
            "vault_search",
            json!({"query": question.keywords, "mode": "keyword"}),
            "/results",
        ),
    };
    let tool = registry
        .get(tool)
        .with_context(|| format!("this build has no {tool} tool"))?;
    let result = validate_and_execute(tool, args).await?;
    let paths = result
        .pointer(rows)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|row| row.get("kind").is_none_or(|kind| kind == "note"))
        .filter_map(|row| row.get("path").and_then(Value::as_str))
        .map(str::to_string)
        .collect();
    let said = result
        .get("match")
        // `find` searches more than notes, so it says how good the notes among them are.
        .or_else(|| result.get("note_match"))
        .and_then(Value::as_str)
        .filter(|m| matches!(*m, "weak" | "none"))
        .map(str::to_string);
    Ok(Answer { paths, said })
}

/// The day a note was last changed. Some tools give paths from the notes folder, not the vault.
fn changed_on(vault: &Path, rel: &str) -> Option<NaiveDate> {
    let at = std::fs::metadata(vault.join(rel))
        .or_else(|_| std::fs::metadata(vault.join("Notebooks").join(rel)))
        .and_then(|m| m.modified())
        .ok()?;
    Some(DateTime::<Local>::from(at).date_naive())
}

/// The newest file in the score folder whose name starts with `prefix`; names end in their date.
fn newest(vault: &Path, prefix: &str) -> Option<PathBuf> {
    std::fs::read_dir(vault.join(FOLDER))
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension().is_some_and(|ext| ext == "md")
                && path
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with(prefix))
        })
        .max()
}

/// The outcome of one run.
#[derive(Debug)]
pub struct Score {
    /// Where the result was saved, from the vault root.
    pub saved: String,
    /// The result as written: places and totals only.
    pub text: String,
}

struct Row {
    id: String,
    cells: [String; PATHS.len()],
}

struct Run {
    rows: Vec<Row>,
    now: [Totals; PATHS.len()],
    recorded: [Totals; PATHS.len()],
    no_answer: usize,
}

async fn run_sheet(registry: &ToolRegistry, vault: &Path, sheet: &Sheet) -> Result<Run> {
    let mut run = Run {
        rows: Vec::new(),
        now: Default::default(),
        recorded: Default::default(),
        no_answer: 0,
    };
    for question in &sheet.questions {
        let has_answer = question.accepted != Accepted::Nothing;
        run.no_answer += usize::from(!has_answer);
        let mut cells: [String; PATHS.len()] = Default::default();
        for (at, path) in PATHS.iter().enumerate() {
            // The id only: a failure can end up in a log.
            let mut answer = ask(registry, path.column, question)
                .await
                .with_context(|| format!("question {} on {}", question.id, path.name))?;
            answer
                .paths
                .retain(|p| !sheet.leave_out.iter().any(|piece| p.contains(piece)));
            if !has_answer {
                cells[at] = answer.said.unwrap_or_else(|| "-".into());
                continue;
            }
            let place = sheet::place(&question.accepted, &answer.paths, |p| changed_on(vault, p));
            cells[at] = place.to_string();
            run.now[at].add(place);
            if let Some(Some(recorded)) = question.baseline.get(at) {
                run.recorded[at].add(*recorded);
            }
        }
        run.rows.push(Row {
            id: question.id.clone(),
            cells,
        });
    }
    Ok(run)
}

fn render(run: &Run, day: NaiveDate, notes: usize, sheet_name: &str) -> String {
    let answerable = run.rows.len() - run.no_answer;
    let mut out = format!(
        "---\ntitle: Vault score ({day})\ntags:\n- vault-score\n---\n\
         Questions: `{sheet_name}`. Notes searched: {notes}. Scored: {answerable} with an answer, \
         {} without.\n\n\
         | Read path | Right first | In top {TOP} | Mean reciprocal rank | Recorded in the sheet (first, top {TOP}) |\n\
         |---|---|---|---|---|\n",
        run.no_answer
    );
    for (at, path) in PATHS.iter().enumerate() {
        let now = run.now[at];
        let then = run.recorded[at];
        let then = if then.asked == 0 {
            "none".to_string()
        } else {
            format!("{}, {}", then.first, then.top)
        };
        out.push_str(&format!(
            "| {} {} | {} | {} | {:.2} | {then} |\n",
            path.column,
            path.name,
            now.first,
            now.top,
            now.mean_reciprocal_rank(),
        ));
    }
    out.push_str(&format!(
        "\nPlace of the answer for each question. 0 is not in the top {TOP}. For a question with no \
         answer, `-` means the reply did not say so.\n\n```\nid\tA\tB\tC\tD\n"
    ));
    for row in &run.rows {
        out.push_str(&format!("{}\t{}\n", row.id, row.cells.join("\t")));
    }
    out.push_str("```\n");
    out
}

/// Score the newest sheet, or the one at `questions`, and save the result beside it.
pub async fn refresh(db: &Database, config: &HqConfig, questions: Option<&Path>) -> Result<Score> {
    let vault_path = &config.vault_path;
    let sheet_path = match questions {
        Some(path) => vault_path.join(path),
        None => newest(vault_path, SHEET_PREFIX)
            .with_context(|| format!("no {FOLDER}/{SHEET_PREFIX}<date>.md in the vault"))?,
    };
    let text = std::fs::read_to_string(&sheet_path)
        .with_context(|| format!("read {}", sheet_path.display()))?;
    let sheet = sheet::parse(&text)?;
    // Score search as it is once the section index is made, when this machine may make it now.
    if hq_tools::night::hub_may_work_hard() {
        let index = hq_db::sections::SectionIndex::of_vault(vault_path);
        db.with_conn(|conn| index.build(conn, usize::MAX))
            .context("build the section index")?;
    }
    let vault = Arc::new(VaultClient::new(vault_path.clone()).context("open the vault")?);
    let registry = hq_mcp::registry::create_default_registry(
        vault,
        Arc::new(db.clone()),
        hq_core::skills_dir(vault_path),
        vault_path.join("Agents"),
        Some(config),
    );
    let run = run_sheet(&registry, vault_path, &sheet).await?;
    let notes = db.with_conn(|conn| {
        Ok(
            conn.query_row("SELECT COUNT(*) FROM notes_fts_rows", [], |r| {
                r.get::<_, i64>(0)
            })?,
        )
    })?;
    let day = Local::now().date_naive();
    let sheet_name = sheet_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let text = render(&run, day, usize::try_from(notes)?, &sheet_name);
    let saved = format!("{FOLDER}/{RESULT_PREFIX}{day}.md");
    let target = vault_path.join(&saved);
    std::fs::create_dir_all(vault_path.join(FOLDER))?;
    hq_core::fs_atomic::write_atomic(&target, text.as_bytes())
        .with_context(|| format!("write {}", target.display()))?;
    Ok(Score { saved, text })
}

/// Whether a scheduled run is owed: there is a sheet, and no result in the last week.
pub fn due(vault: &Path, today: NaiveDate) -> bool {
    if newest(vault, SHEET_PREFIX).is_none() {
        return false;
    }
    let last = newest(vault, RESULT_PREFIX).and_then(|path| {
        path.file_stem()?
            .to_str()?
            .strip_prefix(RESULT_PREFIX)?
            .parse::<NaiveDate>()
            .ok()
    });
    last.is_none_or(|last| (today - last).num_days() >= EVERY_DAYS)
}

/// `hq vault score [--questions <path from the vault>]`.
pub async fn run(config: &HqConfig, args: &[String]) -> Result<()> {
    let questions = match args {
        [] => None,
        [flag, path] if flag == "--questions" => Some(PathBuf::from(path)),
        _ => anyhow::bail!("use: hq vault score [--questions <path>]"),
    };
    let db = Database::open(&config.db_path())?;
    let score = refresh(&db, config, questions.as_deref()).await?;
    println!("{}\nSaved {}", score.text, score.saved);
    Ok(())
}
