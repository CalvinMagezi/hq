use super::*;

const SAMPLE: &str = r#"
id = "demo"
aliases = ["demo-cli"]

[[rules]]
id = "busy"
state = "working"
priority = 100
region = "bottom_non_empty_lines(3)"
contains = ["Esc to Interrupt"]

[[rules]]
id = "asks"
state = "blocked"
priority = 200
regex = ['(?i)allow\s+this\?']
not = [{ contains = ["never mind"] }]

[[rules]]
id = "tie-first"
state = "unknown"
priority = 50
contains = ["tie"]

[[rules]]
id = "tie-second"
state = "working"
priority = 50
contains = ["tie"]

[[rules]]
id = "title"
state = "working"
priority = 300
region = "osc_title"
regex = ['^[⠋⠙] ']
"#;

fn demo() -> Detector {
    let mut d = Detector {
        by_id: HashMap::new(),
        aliases: HashMap::new(),
    };
    d.add(SAMPLE).unwrap();
    d
}

fn state(d: &Detector, screen: &str, title: &str) -> Option<(AgentState, Option<String>)> {
    d.detect(
        "demo",
        Input {
            screen,
            osc_title: title,
        },
    )
    .map(|x| (x.state, x.rule))
}

#[test]
fn an_agent_with_rules_and_no_match_is_idle() {
    assert_eq!(state(&demo(), "hello", ""), Some((AgentState::Idle, None)));
}

#[test]
fn an_agent_without_rules_is_not_detected() {
    assert!(
        demo()
            .detect(
                "other",
                Input {
                    screen: "x",
                    osc_title: ""
                }
            )
            .is_none()
    );
    assert!(!demo().knows("other"));
}

#[test]
fn aliases_reach_the_same_rules() {
    assert!(demo().knows("demo-cli"));
}

#[test]
fn phrases_ignore_case_and_regions_limit_where_they_count() {
    let d = demo();
    assert_eq!(
        state(&d, "x\nesc to interrupt", "").unwrap().0,
        AgentState::Working
    );
    let far = format!("esc to interrupt\n{}", "line\n".repeat(10));
    assert_eq!(state(&d, &far, "").unwrap().0, AgentState::Idle);
}

#[test]
fn the_highest_priority_wins_and_an_earlier_rule_wins_a_tie() {
    let d = demo();
    let both = "Esc to interrupt\nAllow this?";
    assert_eq!(
        state(&d, both, "").unwrap(),
        (AgentState::Blocked, Some("asks".into()))
    );
    assert_eq!(
        state(&d, "tie", "").unwrap(),
        (AgentState::Unknown, Some("tie-first".into()))
    );
}

#[test]
fn not_gates_veto_a_rule_and_the_title_is_its_own_region() {
    let d = demo();
    assert_eq!(
        state(&d, "Allow this? never mind", "").unwrap().0,
        AgentState::Idle
    );
    assert_eq!(
        state(&d, "calm", "⠋ working").unwrap(),
        (AgentState::Working, Some("title".into()))
    );
}

#[test]
fn broken_files_are_refused_with_a_reason() {
    let mut d = demo();
    assert!(
        d.add("id = 'x'\n[[rules]]\nid='r'\nregex=['(']")
            .unwrap_err()
            .contains("rule r")
    );
    assert!(d.add("id = 'x'\nbogus = 1").is_err());
    assert!(
        d.add("id = 'x'\nmin_engine_version = 99")
            .unwrap_err()
            .contains("engine version")
    );
}

#[test]
fn builtin_rule_files_load() {
    let d = Detector::builtin();
    assert!(d.knows("claude") && d.knows("claude-code") && d.knows("codex"));
    assert!(d.knows("copilot") && d.knows("github-copilot"));
}

#[test]
fn overrides_replace_built_ins_and_bad_files_are_reported() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("claude.toml"), "id = \"claude\"\n[[rules]]\nid = \"always\"\nstate = \"blocked\"\npriority = 1\ncontains = [\"\"]\n").unwrap();
    std::fs::write(dir.path().join("broken.toml"), "id = ").unwrap();
    std::fs::write(dir.path().join("notes.txt"), "ignored").unwrap();
    let mut d = Detector::builtin();
    let report = d.load_overrides(dir.path());
    assert_eq!(report.problems.len(), 1, "{report:?}");
    assert_eq!(report.loaded, vec!["claude".to_string()]);
    let got = d
        .detect(
            "claude",
            Input {
                screen: "anything",
                osc_title: "",
            },
        )
        .unwrap();
    assert_eq!(got.state, AgentState::Blocked);
}

#[test]
fn copilot_screen_with_cd_command_yields_cwd() {
    let d = Detector::builtin();
    let screen = "\
 $ Shell Allow path access\n\
   cd /W/apps/android/app/src/main/kotlin/example/hq/spike && sed -i '' 's/foo/bar/g' *.java\n\
\n\
╭──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╮\n\
│ Allow path access                                                                                                    │\n\
│ ──────────────────────────────────────────────────────────────────────────────────────────────────────────────────── │\n\
│ This action may read or write the following path outside the paths currently allowed for this session.               │\n\
│                                                                                                                      │\n\
│ ╭──────────────────────────────────────────────────────────────────────────────────────────────────────────────────╮ │\n\
│ │ ../../../../java/example/hq/spike/*.java                                                                         │ │\n\
│ ╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯ │\n\
│                                                                                                                      │\n\
│ Do you want to allow this?                                                                                           │\n\
│                                                                                                                      │\n\
│   1. Yes                                                                                                             │\n\
│ ❯ 2. Yes, and remember this path for this session                                                                    │\n\
│   3. No (Esc)                                                                                                        │\n\
│                                                                                                                      │\n\
│ ↑/↓ to navigate · enter to select · esc to cancel                                                                    │\n\
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯";
    let detected = d
        .detect(
            "copilot",
            Input {
                screen,
                osc_title: "",
            },
        )
        .expect("copilot detected");
    assert_eq!(detected.state, AgentState::Blocked);
    let rule = detected.rule.expect("approval rule");
    let lines: Vec<String> = screen.lines().map(str::to_string).collect();
    let dialog = d
        .dialog("copilot", &rule, &lines)
        .expect("dialog extracted");
    assert_eq!(
        dialog.cwd.as_deref(),
        Some("/W/apps/android/app/src/main/kotlin/example/hq/spike")
    );
    assert_eq!(
        dialog.command.as_deref(),
        Some("../../../../java/example/hq/spike/*.java")
    );
}

/// Codex 0.180 asking before a tool of an MCP server, as its screen shows it.
const CODEX_MCP_TOOL: &str = "
› call the sample tool

    ▸ Calling sample.hq_call

  Field 1/1
  Allow the sample MCP server to run tool \"hq_call\"?

  args: {\"query\": \"sample report\"}
  tool: vault_search

  › 1. Allow                   Run the tool and continue
    2. Allow for this session  Run the tool and remember this choice for this session
    3. Always allow            Run the tool and remember this choice for future tool calls
    4. Cancel                  Cancel this tool call
  enter to submit | esc to cancel";

#[test]
fn codex_asking_to_run_a_tool_is_read_as_a_question() {
    let d = Detector::builtin();
    let got = d
        .detect(
            "codex",
            Input {
                screen: CODEX_MCP_TOOL,
                osc_title: "",
            },
        )
        .unwrap();
    assert_eq!(got.state, AgentState::Blocked, "{got:?}");
    let lines: Vec<String> = CODEX_MCP_TOOL.lines().map(str::to_string).collect();
    let dialog = d.dialog("codex", "mcp_tool_approval", &lines).unwrap();
    assert_eq!(dialog.kind, super::dialog::DialogKind::Question);
    assert_eq!(
        dialog.question.as_deref(),
        Some("Allow the sample MCP server to run tool \"hq_call\"?")
    );
    let shown = dialog.command.as_deref().unwrap();
    assert!(shown.contains("tool: vault_search"), "{shown}");
    let labels: Vec<(&str, bool)> = dialog
        .options
        .iter()
        .map(|o| (o.label.as_str(), o.remember))
        .collect();
    assert_eq!(
        labels,
        [
            ("Allow", false),
            ("Allow for this session", true),
            ("Always allow", true),
            ("Cancel", false),
        ]
    );
    assert!(dialog.options[0].selected);
}
