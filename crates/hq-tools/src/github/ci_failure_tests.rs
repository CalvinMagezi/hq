use super::*;

const T: &str = "2026-12-14T10:00:00.1234567Z ";

fn stamped(lines: &[&str]) -> String {
    lines
        .iter()
        .map(|l| format!("{T}{l}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn multi_step_log() -> String {
    stamped(&[
        "##[group]Runner Image",
        "Image: ubuntu-24.04",
        "##[endgroup]",
        "##[group]Run actions/checkout@v4",
        "Syncing repository",
        "##[endgroup]",
        "##[group]Run cargo fmt --check",
        "all formatted",
        "##[endgroup]",
        "##[group]Run cargo test",
        "running 2 tests",
        "test a ... ok",
        "test b ... FAILED",
        "thread 'b' panicked at src/lib.rs:9",
        "##[error]Process completed with exit code 101.",
        "##[group]Post job cleanup.",
        "Cleaning up",
        "##[endgroup]",
    ])
}

#[test]
fn a_multi_step_failure_keeps_only_the_failing_step() {
    let (lines, truncated) = failing_tail(&multi_step_log(), MAX_TAIL_LINES);
    assert!(!truncated);
    assert_eq!(lines[0], "##[group]Run cargo test");
    assert!(lines.iter().any(|l| l == "test b ... FAILED"));
    assert_eq!(
        lines.last().unwrap(),
        "##[error]Process completed with exit code 101."
    );
    let all = lines.join("\n");
    for gone in [
        "Runner Image",
        "checkout",
        "cargo fmt",
        "Cleaning up",
        "2026-12-14",
    ] {
        assert!(!all.contains(gone), "{gone} in {all}");
    }
}

#[test]
fn ansi_codes_and_timestamps_are_removed() {
    let log = format!(
        "\u{feff}{T}##[group]Run build\n{T}\x1b[31merror[E0425]\x1b[0m: cannot find value\r\n{T}##[error]\x1b[1;31mexit 1\x1b[0m\n"
    );
    let (lines, _) = failing_tail(&log, MAX_TAIL_LINES);
    assert_eq!(
        lines,
        vec![
            "##[group]Run build".to_string(),
            "error[E0425]: cannot find value".to_string(),
            "##[error]exit 1".to_string(),
        ]
    );
}

#[test]
fn a_long_failing_step_keeps_the_last_lines_and_says_so() {
    let mut body: Vec<String> = vec!["##[group]Run big".into()];
    body.extend((0..400).map(|i| format!("line {i}")));
    body.push("##[error]boom".into());
    let (lines, truncated) = failing_tail(&body.join("\n"), MAX_TAIL_LINES);
    assert!(truncated);
    assert_eq!(lines.len(), MAX_TAIL_LINES);
    assert_eq!(lines.last().unwrap(), "##[error]boom");
    assert_eq!(lines[MAX_TAIL_LINES - 2], "line 399");
}

#[test]
fn a_log_with_no_error_marker_drops_setup_and_keeps_the_end() {
    let log = stamped(&[
        "Current runner version: '2.300.0'",
        "##[group]Operating System",
        "Ubuntu",
        "##[endgroup]",
        "##[group]Run make",
        "make: *** [all] Error 2",
        "##[endgroup]",
    ]);
    let (lines, truncated) = failing_tail(&log, MAX_TAIL_LINES);
    assert!(!truncated);
    assert_eq!(
        lines,
        vec![
            "##[group]Run make".to_string(),
            "make: *** [all] Error 2".into()
        ]
    );
}

#[test]
fn an_empty_log_gives_no_lines() {
    assert_eq!(failing_tail("", MAX_TAIL_LINES), (Vec::new(), false));
    assert_eq!(
        failing_tail("\n\n  \n", MAX_TAIL_LINES),
        (Vec::new(), false)
    );
}

#[test]
fn a_very_long_line_is_cut() {
    let log = format!("##[group]Run x\n{}\n##[error]e", "x".repeat(5000));
    let (lines, _) = failing_tail(&log, MAX_TAIL_LINES);
    assert!(lines[1].chars().count() < MAX_LINE_CHARS + 20);
    assert!(lines[1].ends_with("[cut]"));
}

fn jobs_listing() -> Value {
    json!({ "jobs": [
        { "id": 1, "name": "fmt", "conclusion": "success", "steps": [] },
        { "id": 2, "name": "test", "conclusion": "failure", "steps": [
            { "name": "Set up job", "conclusion": "success" },
            { "name": "Run tests", "conclusion": "failure" },
            { "name": "Post job cleanup", "conclusion": "success" }
        ]},
        { "id": 3, "name": "lint", "conclusion": "timed_out", "steps": [
            { "name": "Clippy", "conclusion": "cancelled" }
        ]},
        { "id": 4, "name": "skipped", "conclusion": "skipped", "steps": [] },
        { "id": 5, "name": "web", "conclusion": "cancelled", "steps": [] }
    ]})
}

#[test]
fn only_failed_jobs_are_picked_with_their_failed_step() {
    let found = failed_job_entries(&jobs_listing());
    let names: Vec<_> = found.iter().map(|(_, j)| j.name.as_str()).collect();
    assert_eq!(names, ["test", "lint"]);
    assert_eq!(found[0].0, Some(2));
    assert_eq!(found[0].1.failed_step.as_deref(), Some("Run tests"));
    assert_eq!(found[0].1.conclusion, "failure");
    assert_eq!(found[1].1.failed_step, None);
    assert_eq!(found[1].1.conclusion, "timed_out");
}

#[test]
fn a_passing_run_has_an_empty_failures_list() {
    let passing = json!({ "jobs": [
        { "id": 1, "name": "a", "conclusion": "success", "steps": [] },
        { "id": 2, "name": "b", "conclusion": "skipped", "steps": [] }
    ]});
    assert!(failed_job_entries(&passing).is_empty());
    assert!(failed_job_entries(&json!({})).is_empty());
    let reply = report("o/r", Some("abc"), Vec::new());
    assert_eq!(reply["jobs"], json!([]));
    assert_eq!(reply["commit"], "abc");
    assert!(reply.get("omitted_jobs").is_none());
}

fn job(name: &str, lines: usize) -> JobTail {
    JobTail {
        name: name.into(),
        failed_step: Some("step".into()),
        conclusion: "failure".into(),
        tail_lines: (0..lines)
            .map(|i| format!("{name} {i} {}", "y".repeat(280)))
            .collect(),
        truncated: false,
    }
}

#[test]
fn several_failed_jobs_stay_inside_the_output_budget() {
    let jobs: Vec<JobTail> = (0..8)
        .map(|i| job(&format!("j{i}"), MAX_TAIL_LINES))
        .collect();
    let reply = report("o/r", None, jobs);
    let listed = reply["jobs"].as_array().unwrap();
    assert_eq!(listed.len(), 8);
    let chars: usize = listed
        .iter()
        .flat_map(|j| j["tail_lines"].as_array().unwrap())
        .map(|l| l.as_str().unwrap().chars().count() + 1)
        .sum();
    // The floor of lines per job may exceed the budget a little, never by a whole job.
    assert!(chars < MAX_TOTAL_CHARS + 8 * MIN_JOB_LINES * 300, "{chars}");
    assert!(
        listed
            .iter()
            .all(|j| j["tail_lines"].as_array().unwrap().len() <= MAX_TAIL_LINES)
    );
    assert!(listed.iter().any(|j| j["truncated"] == true));
    // Every job keeps the end of its tail, where the error is.
    for (i, j) in listed.iter().enumerate() {
        let last = j["tail_lines"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()
            .as_str()
            .unwrap();
        assert!(
            last.starts_with(&format!("j{i} {} ", MAX_TAIL_LINES - 1)),
            "{last}"
        );
    }
    assert!(serde_json::to_string(&reply).unwrap().len() < 60_000);
}

#[test]
fn small_jobs_are_left_whole_and_the_extra_ones_are_counted() {
    let jobs: Vec<JobTail> = (0..12).map(|i| job(&format!("j{i}"), 2)).collect();
    let reply = report("o/r", None, jobs);
    assert_eq!(reply["jobs"].as_array().unwrap().len(), MAX_JOBS);
    assert_eq!(reply["omitted_jobs"], 2);
    assert!(
        reply["jobs"]
            .as_array()
            .unwrap()
            .iter()
            .all(|j| j["truncated"] == false)
    );
}

#[test]
fn the_reply_has_the_documented_shape() {
    let reply = report("o/r", None, vec![job("test", 1)]);
    let j = &reply["jobs"][0];
    for key in [
        "name",
        "failed_step",
        "conclusion",
        "tail_lines",
        "truncated",
    ] {
        assert!(j.get(key).is_some(), "{key}");
    }
}

#[test]
fn run_id_and_pr_arguments_are_checked() {
    assert_eq!(run_id_arg(&json!({ "run_id": 42 })).unwrap(), Some(42));
    assert_eq!(run_id_arg(&json!({ "run_id": "42" })).unwrap(), Some(42));
    assert_eq!(run_id_arg(&json!({})).unwrap(), None);
    assert!(run_id_arg(&json!({ "run_id": "4; rm" })).is_err());
    assert_eq!(pr_arg(&json!({ "pr": 7 })).unwrap().as_deref(), Some("7"));
    assert_eq!(
        pr_arg(&json!({ "number": 8 })).unwrap().as_deref(),
        Some("8")
    );
    assert_eq!(pr_arg(&json!({})).unwrap(), None);
    assert!(pr_arg(&json!({ "pr": "x" })).is_err());
}

#[test]
fn the_action_is_listed_by_the_tool() {
    use hq_tool_api::registry::HqTool;
    let schema = super::super::GithubReadTool.parameters();
    let actions = schema["properties"]["action"]["enum"].as_array().unwrap();
    assert!(actions.iter().any(|a| a == "ci_failure_tail"));
    for key in ["run_id", "pr", "ref"] {
        assert!(schema["properties"].get(key).is_some(), "{key}");
    }
}

#[test]
fn a_format_checks_section_keeps_blank_and_long_lines_and_other_steps_give_none() {
    let long = format!("+    let x = \"{}\";", "y".repeat(400));
    let log = stamped(&[
        "##[group]Run cargo fmt --all -- --check",
        "\u{1b}[36;1mcargo fmt --all -- --check\u{1b}[0m",
        "##[endgroup]",
        "Diff in /w/src/a.rs:1:",
        " fn a() {",
        " ",
        &long,
        "##[error]Process completed with exit code 1.",
    ]);
    let section = format_section(&log, None).unwrap();
    assert!(section.contains("\n \n"), "{section}");
    assert!(section.contains(&long), "not cut");
    assert_eq!(format_section(&multi_step_log(), Some("Test")), None);
    let named = stamped(&[
        "##[group]Run git diff --exit-code",
        "##[endgroup]",
        "##[error]Process completed with exit code 1.",
    ]);
    assert!(format_section(&named, Some("Check formatting")).is_some());
    assert!(format_section(&named, Some("Generated files")).is_none());
}
