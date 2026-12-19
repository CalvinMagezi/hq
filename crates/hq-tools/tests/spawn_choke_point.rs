//! Every way a helper starts passes the one stop that keeps it off HQ's brain subscription.
//!
//! The stop is `brain_guard::refuse`, called by `launch_session` (the only caller of the host's
//! `launch`) and, early, by `spawn_on_as`. This test lists every file that starts a helper and
//! fails when a new one appears, so a new start path cannot be added without the author reading
//! this list and adding a case to `harness_session/brain_guard_tests.rs`. It reads source text, so
//! it needs no host.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

fn crates_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates dir")
        .to_path_buf()
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if path.is_dir() {
            if name != "target" && name != "tests" {
                rust_files(&path, out);
            }
        } else if name.ends_with(".rs") && name != "tests.rs" && !name.ends_with("_tests.rs") {
            out.push(path);
        }
    }
}

/// Where the inline test module starts: a `#[cfg(test)]` that is followed by `mod`. A
/// `#[cfg(test)]` on a function or a use stays production text.
fn test_module_start(text: &str) -> Option<usize> {
    text.match_indices("#[cfg(test)]").find_map(|(at, marker)| {
        let rest = text[at + marker.len()..].trim_start();
        (rest.starts_with("mod ") || rest.starts_with("pub(crate) mod ")).then_some(at)
    })
}

/// Production text of every source file under `crates/*/src`: a file ends where its inline
/// test module starts.
fn production_sources() -> Vec<(String, String)> {
    let root = crates_dir();
    let mut files = Vec::new();
    for krate in fs::read_dir(&root).unwrap().flatten() {
        rust_files(&krate.path().join("src"), &mut files);
    }
    files
        .into_iter()
        .filter_map(|p| {
            let text = fs::read_to_string(&p).ok()?;
            let production = test_module_start(&text)
                .map_or(text.as_str(), |at| &text[..at])
                .to_string();
            let rel = p
                .strip_prefix(&root)
                .ok()?
                .to_string_lossy()
                .replace('\\', "/");
            Some((rel, production))
        })
        .collect()
}

/// Whether `text` has `pattern` not as the tail of a longer name (`silent_spawn_on(` is not a
/// call of `spawn_on(`), and not as a definition.
fn calls(text: &str, pattern: &str) -> bool {
    text.match_indices(pattern).any(|(at, _)| {
        let before = text[..at].chars().next_back();
        let defined = text[..at].trim_end().ends_with("fn");
        !defined
            && (pattern.starts_with('.')
                || !before.is_some_and(|c| c.is_alphanumeric() || c == '_'))
    })
}

fn files_with(pattern: &str) -> BTreeSet<String> {
    production_sources()
        .into_iter()
        .filter(|(_, text)| calls(text, pattern))
        .map(|(path, _)| path)
        .collect()
}

fn set(paths: &[&str]) -> BTreeSet<String> {
    paths.iter().map(|p| p.to_string()).collect()
}

const HELP: &str = "A new way to start a helper must go through `launch_session` (or `spawn_on`, which does), \
and needs a case in crates/hq-tools/src/harness_session/brain_guard_tests.rs. Add the file here once it has one.";

#[test]
fn only_launch_rs_starts_an_agent_on_a_host() {
    // `backend.rs` forwards the call through a smart pointer; it starts nothing.
    assert_eq!(
        files_with(".launch("),
        set(&[
            "hq-tools/src/agent_host/backend.rs",
            "hq-tools/src/harness_session/launch.rs",
        ]),
        "{HELP}"
    );
    assert_eq!(
        files_with("run_launch("),
        set(&["hq-tools/src/harness_session/launch.rs"]),
        "{HELP}"
    );
}

#[test]
fn launch_session_has_exactly_these_callers() {
    assert_eq!(
        files_with("launch_session("),
        set(&[
            // resume (and the resume of a stopped helper by the supervisor)
            "hq-tools/src/harness_session/control.rs",
            // `spawn_on_as`, the one start every spawn path shares
            "hq-tools/src/harness_session/launch.rs",
            // the Agentic Stack's one-shot jobs
            "hq-tools/src/harness_session/stack.rs",
        ]),
        "{HELP}"
    );
}

#[test]
fn spawn_on_has_exactly_these_callers() {
    assert_eq!(
        files_with("spawn_on("),
        set(&[
            // a task handed to a helper in one call
            "hq-tools/src/harness_session/handoff.rs",
            // a task handed from one helper to another
            "hq-tools/src/harness_session/handover/live.rs",
            "hq-tools/src/harness_session/launch.rs",
            // a verification review run
            "hq-tools/src/harness_session/review_run.rs",
            // chat, MCP, `auto`, pipeline review and fix starts
            "hq-tools/src/harness_session/tools/spawn.rs",
        ]),
        "{HELP}"
    );
    assert_eq!(
        files_with("spawn_on_as("),
        set(&[
            // lane failover
            "hq-tools/src/harness_session/failover.rs",
            "hq-tools/src/harness_session/launch.rs",
        ]),
        "{HELP}"
    );
    assert_eq!(
        files_with("spawn_with("),
        set(&[
            // `agent_delegate`
            "hq-tools/src/a2a.rs",
            // the owner's own starts from the CLI and the web workbench
            "hq-cli/src/commands/sessions.rs",
            "hq-web/src/workbench_api.rs",
            "hq-tools/src/harness_session/launch.rs",
        ]),
        "{HELP}"
    );
}

#[test]
fn the_stop_is_in_both_places_that_matter() {
    let sources = production_sources();
    let launch = &sources
        .iter()
        .find(|(p, _)| p == "hq-tools/src/harness_session/launch.rs")
        .expect("launch.rs")
        .1;
    let stops = launch.matches("brain_guard::refuse(").count();
    assert!(
        stops >= 2,
        "launch_session and spawn_on_as must both call brain_guard::refuse (found {stops})"
    );
    // Routing and the stop read the same function, so they cannot disagree about a lane.
    let choose = &sources
        .iter()
        .find(|(p, _)| p == "hq-tools/src/harness_session/choose.rs")
        .expect("choose.rs")
        .1;
    assert!(choose.contains("brain_guard::reserved_why("));
    // The old kind-only check must not come back anywhere.
    for (path, text) in &sources {
        assert!(
            !text.contains(
                "BackendKind::GithubCopilotApi | BackendKind::GithubCopilotCli => BrainMeter"
            ),
            "{path} reads the brain's subscription by kind alone"
        );
    }
}

#[test]
fn every_start_path_has_a_case_in_the_brain_guard_tests() {
    let tests = fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/harness_session/brain_guard_tests.rs"),
    )
    .expect("brain_guard_tests.rs");
    for file in [
        "launch.rs",
        "tools/spawn.rs",
        "review_run.rs",
        "failover.rs",
        "handover/live.rs",
        "handoff.rs",
        "a2a.rs",
        "quota_gate.rs",
        "lane_walk.rs",
        "stack.rs",
    ] {
        assert!(
            tests.contains(file),
            "brain_guard_tests.rs does not name {file}"
        );
    }
}

/// The shared ceiling of helpers running at once (`harness_session/admit.rs`) is claimed in the
/// one function every terminal start passes, in the native coder's start and in the in-process
/// runner. A new way to start a helper that goes around these has no slot and breaks the ceiling.
#[test]
fn every_kind_of_start_claims_a_helper_slot() {
    let sources = production_sources();
    let text = |path: &str| {
        sources
            .iter()
            .find(|(p, _)| p == path)
            .unwrap_or_else(|| panic!("{path} is gone; update this test"))
            .1
            .clone()
    };
    for (file, what, needle) in [
        (
            "hq-tools/src/harness_session/launch.rs",
            "launch_session (every terminal start, resume, review, handoff, handover and stack job)",
            "admit::claim(",
        ),
        (
            "hq-tools/src/harness_session/tools/spawn.rs",
            "the native hq-edge coder's start",
            "admit::claim(",
        ),
        (
            "hq-agent/src/agents/service.rs",
            "the in-process sub-agent runner",
            "start_when_room(",
        ),
        (
            "hq-agent/src/agents/ledger.rs",
            "the in-process runner's slot",
            "admit::start_in_process(",
        ),
        (
            "hq-tools/src/a2a.rs",
            "a delegation's quota plan and lane caps",
            "admit::delegation_lane(",
        ),
    ] {
        assert!(
            text(file).contains(needle),
            "{what} must go through `{needle}` ({file})"
        );
    }
    // Only these files may count helpers by hand against the ceiling.
    assert_eq!(
        files_with("live_helpers("),
        set(&["hq-tools/src/harness_session/admit.rs"]),
        "count live helpers through `admit`, not on your own"
    );
}
