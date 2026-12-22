use serde_json::json;

use super::*;

fn line(tool: &str, args: Value) -> (String, Vec<(String, String)>) {
    let w = words(tool, &args);
    (w.key, w.params.into_iter().collect())
}

fn said(key: &str, params: &[(&str, &str)]) -> (String, Vec<(String, String)>) {
    let w = StepWords::with(key, params);
    (w.key, w.params.into_iter().collect())
}

#[test]
fn a_step_names_what_it_touched_when_its_arguments_say() {
    assert_eq!(
        line("web_search", json!({"query": "UK  public\nholidays"})),
        said("web_search_for", &[("query", "UK public holidays")])
    );
    assert_eq!(
        line(
            "web_fetch",
            json!({"url": "https://www.Example.com:8443/a?b=1"})
        ),
        said("web_fetch_site", &[("site", "example.com")])
    );
    assert_eq!(
        line(
            "vault_read",
            json!({"path": "Notebooks/Projects/Roadmap.md"})
        ),
        said("note_read_named", &[("note", "Roadmap")])
    );
    assert_eq!(
        line("task_create", json!({"title": "Call the bank"})),
        said("task_added_named", &[("title", "Call the bank")])
    );
}

#[test]
fn without_the_name_it_still_says_what_kind_of_thing_it_did() {
    assert_eq!(line("web_search", json!({})), said("web_search", &[]));
    assert_eq!(
        line("web_fetch", json!({"url": "not a url"})),
        said("web_fetch", &[])
    );
    assert_eq!(line("bash", Value::Null), said("command_ran", &[]));
    assert_eq!(line("office_file", json!({})), said("office_file", &[]));
}

#[test]
fn a_tool_no_table_names_falls_back_by_family_then_to_its_own_name() {
    assert_eq!(
        line("vault_something_new", json!({})),
        said("notes_worked", &[])
    );
    assert_eq!(
        line("harness_session_peek", json!({})),
        said("helper_checked", &[])
    );
    assert_eq!(
        line("system_clock", json!({})),
        said("used", &[("tool", "system clock")])
    );
}

#[test]
fn the_gateway_call_is_read_as_the_tool_it_calls() {
    assert_eq!(
        line(
            "hq_call",
            json!({"tool": "web_search", "args": {"query": "rain in Kampala"}})
        ),
        said("web_search_for", &[("query", "rain in Kampala")])
    );
    assert_eq!(
        line("hq_call", json!({})),
        said("used", &[("tool", "hq call")])
    );
}

#[test]
fn long_names_are_cut_to_fit_a_phone() {
    let w = words("web_search", &json!({"query": "a".repeat(200)}));
    assert_eq!(w.params["query"].chars().count(), MAX_NAME);
    assert!(w.params["query"].ends_with('…'));
}

#[test]
fn helpers_are_named_one_or_many() {
    assert_eq!(
        line("agent_delegate", json!({"agent": "coder"})),
        said("helper_one", &[("name", "coder")])
    );
    assert_eq!(
        line(
            "spawn_subagents",
            json!({"tasks": [{"prompt": "Find the invoice\nthen stop"}]})
        ),
        said(
            "helper_one_goal",
            &[("name", "Helper"), ("goal", "Find the invoice")]
        )
    );
    let many = json!({"tasks": [
        {"role": "explorer", "prompt": "Find the invoice"},
        {"role": "coder"}, {"role": "a"}, {"role": "b"}
    ]});
    assert_eq!(
        line("spawn_subagents", many),
        said(
            "helpers_many",
            &[
                ("n", "4"),
                ("summary", "explorer (Find the invoice), coder, a, +1")
            ]
        )
    );
    assert_eq!(
        line("spawn_subagents", json!({})),
        said("helper_asked", &[])
    );
}

#[test]
fn saved_steps_get_words_once() {
    let mut meta = json!({"tool_steps": [
        {"id": "1", "name": "web_search", "args": "{\"query\":\"x\"}"},
        {"id": "2", "name": "bash", "args": "{\"command\":\"cut off"},
        {"id": "3", "name": "bash", "step": {"key": "kept"}},
    ]});
    fill_steps(&mut meta);
    let steps = &meta["tool_steps"];
    assert_eq!(
        steps[0]["step"],
        json!({"key": "web_search_for", "params": {"query": "x"}})
    );
    assert_eq!(steps[1]["step"], json!({"key": "command_ran"}));
    assert_eq!(steps[2]["step"], json!({"key": "kept"}));
}

/// The tables above and the catalogue the clients draw from must not drift apart.
#[test]
fn every_key_has_a_done_and_a_running_sentence() {
    let catalogue = include_str!("../../../../apps/strings/en.yaml");
    let has = |key: &str| catalogue.lines().any(|l| l.starts_with(&format!("{key}:")));
    let source = include_str!("../step_words.rs");
    let body = &source[..source.find("#[cfg(test)]").unwrap_or(source.len())];
    // Every quoted lower-case word in the module that the catalogue knows as a step, plus each key
    // the functions can return.
    let mut keys: Vec<String> = Vec::new();
    for tool in body.split('"').skip(1).step_by(2) {
        if let Some((with, without, _)) = named(tool) {
            keys.extend([with.to_string(), without.to_string()]);
        }
        keys.extend(plain(tool).map(str::to_string));
    }
    keys.extend(PREFIXES.iter().map(|(_, k)| k.to_string()));
    keys.extend(["helper_one", "helper_one_goal", "helpers_many", "used"].map(str::to_string));
    keys.sort();
    keys.dedup();
    assert!(keys.len() > 40, "the scan found only {}", keys.len());
    for key in keys {
        assert!(has(&format!("step_{key}")), "step_{key} is missing");
        assert!(
            has(&format!("live_step_{key}")),
            "live_step_{key} is missing"
        );
    }
    assert!(has("chat_helper_default_name"));
    assert!(catalogue.contains(&format!("chat_helper_default_name: \"{HELPER_NAME}\"")));
}
