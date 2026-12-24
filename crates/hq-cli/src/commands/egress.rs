//! `hq egress`: what left this machine, to whom, and what the folder rules held back.

use anyhow::Result;
use hq_core::config::HqConfig;
use hq_db::Database;
use hq_tools::egress_report::report;
use serde_json::Value;
use std::io::Write;

pub fn run(config: &HqConfig, since: Option<&str>, folder: Option<&str>, json: bool) -> Result<()> {
    let db = Database::open(&config.db_path())?;
    let out = db.with_conn(|c| report(c, &config.egress, since, folder, chrono::Utc::now()))?;
    let stdout = &mut std::io::stdout();
    if json {
        writeln!(stdout, "{}", serde_json::to_string_pretty(&out)?)?;
        return Ok(());
    }
    render(&out, stdout)
}

/// The array under `key`, or nothing.
fn list<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value[key].as_array().map_or(&[], Vec::as_slice)
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or("?")
}

/// A stored UTC time on this machine's clock; anything else as it is.
fn on_this_clock(at: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(at).map_or_else(
        |_| at.to_string(),
        |t| {
            t.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        },
    )
}

fn render(report: &Value, out: &mut dyn Write) -> Result<()> {
    writeln!(
        out,
        "What left this machine since {}",
        on_this_clock(text(report, "since"))
    )?;

    writeln!(out, "\nFolder rules:")?;
    if list(report, "rules").is_empty() {
        writeln!(out, "  none. Every provider may read every folder.")?;
    }
    for rule in list(report, "rules") {
        writeln!(out, "  {}", rule.as_str().unwrap_or("?"))?;
    }

    writeln!(out, "\nModel calls:")?;
    if list(report, "model_calls").is_empty() {
        writeln!(out, "  none")?;
    }
    for call in list(report, "model_calls") {
        writeln!(
            out,
            "  {:<16} {:>6} calls  {:>10} in  {:>10} out",
            text(call, "provider"),
            call["calls"],
            call["input_tokens"],
            call["output_tokens"],
        )?;
    }

    writeln!(out, "\nNotes by folder:")?;
    if list(report, "notes_by_folder").is_empty() {
        writeln!(out, "  none")?;
    }
    for row in list(report, "notes_by_folder") {
        writeln!(
            out,
            "  {:<16} {:<40} sent {:>4}  held back {:>4}",
            text(row, "to"),
            text(row, "folder"),
            row["notes_sent"],
            row["notes_held_back"],
        )?;
    }

    if report.get("notes").is_some() {
        writeln!(out, "\nNotes matched: {}", report["notes_matched"])?;
        for note in list(report, "notes") {
            let what = if note["held_back"] == true {
                "held back from"
            } else {
                "sent to"
            };
            writeln!(
                out,
                "  {}  {what} {}  ({})",
                text(note, "note"),
                text(note, "to"),
                on_this_clock(text(note, "last")),
            )?;
        }
    }

    writeln!(out, "\n{}", text(report, "not_covered"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_report_says_who_was_sent_what_and_when_no_rule_is_set() {
        let report = json!({
            "since": "2026-01-01T00:00:00.000Z",
            "rules": [],
            "model_calls": [{"provider": "openrouter", "calls": 2, "input_tokens": 10, "output_tokens": 3}],
            "notes_by_folder": [{"to": "openrouter", "folder": "Notebooks/Projects", "notes_sent": 1, "notes_held_back": 0}],
            "notes_matched": 1,
            "notes": [{"note": "Notebooks/Projects/a.md", "to": "openrouter", "held_back": false, "last": "2026-01-02T00:00:00.000Z"}],
            "not_covered": "Not the shell.",
        });
        let mut out = Vec::new();
        render(&report, &mut out).unwrap();
        let out = String::from_utf8(out).unwrap();
        assert!(
            out.contains("Every provider may read every folder"),
            "{out}"
        );
        assert!(
            out.contains("Notebooks/Projects/a.md  sent to openrouter"),
            "{out}"
        );
        assert!(out.ends_with("Not the shell.\n"), "{out}");
    }
}
