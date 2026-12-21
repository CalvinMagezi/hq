use super::gate::{self, Part, Worth};
use super::*;
use crate::harness_session::Purpose;

fn temp(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "hq-roles-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    std::fs::create_dir_all(dir.join(FOLDER).join("templates")).unwrap();
    dir
}

fn part(title: &str, role: &str, owns: &[&str], after: &[&str]) -> Part {
    Part {
        title: title.into(),
        role: role.into(),
        owns: owns.iter().map(|s| s.to_string()).collect(),
        depends_on: after.iter().map(|s| s.to_string()).collect(),
        worktree: false,
    }
}

#[test]
fn every_builtin_role_is_consistent() {
    let cat = Catalogue::builtin();
    assert_eq!(
        cat.names(),
        [
            "builder", "explorer", "fixer", "planner", "reviewer", "verifier", "writer"
        ]
    );
    for r in cat.roles() {
        assert!(!r.brief.is_empty() && !r.summary.is_empty(), "{}", r.name);
        // A role that only reads never carries a code purpose.
        assert!(r.writer || r.purpose != Purpose::Code, "{}", r.name);
        // A role with no policy cannot be delegated by a lead that runs under one: the start
        // wants "one too, no wider than that". Every built-in names one.
        let p = r
            .policy
            .as_ref()
            .unwrap_or_else(|| panic!("{} names no command policy", r.name));
        hq_core::command_policy::resolve(p, &Default::default())
            .unwrap_or_else(|e| panic!("{}: {e}", r.name));
    }
}

#[test]
fn the_five_vocabularies_all_land_on_a_role() {
    let cat = Catalogue::builtin();
    let mapped = [
        for_subagent_type(&SubagentType::Explorer),
        for_subagent_type(&SubagentType::Planner),
        for_subagent_type(&SubagentType::Verifier),
        for_subagent_type(&SubagentType::Coder),
        for_purpose(Purpose::Code),
        for_purpose(Purpose::Review),
        for_purpose(Purpose::Research),
        for_vertical("engineering"),
        for_vertical("QA"),
        for_vertical("research"),
        for_vertical("content"),
        for_policy("builder"),
        for_policy("reviewer"),
        for_policy("verifier"),
    ];
    for m in mapped {
        let name = m.expect("a mapped vocabulary entry");
        cat.get(name).unwrap_or_else(|e| panic!("{name}: {e}"));
    }
    // What has no role stays without one.
    assert_eq!(for_subagent_type(&SubagentType::General), None);
    assert_eq!(for_purpose(Purpose::Monitor), None);
    assert_eq!(for_vertical("ops"), None);
}

#[test]
fn a_role_is_found_by_its_alias_and_an_unknown_one_lists_the_names() {
    let cat = Catalogue::builtin();
    assert_eq!(cat.get(" Scout ").unwrap().name, "explorer");
    assert_eq!(cat.get("coder").unwrap().name, "builder");
    let err = cat.get("wizard").unwrap_err().to_string();
    assert!(err.contains("builder") && err.contains("wizard"), "{err}");
}

#[test]
fn a_vault_file_replaces_the_builtin_of_the_same_name() {
    let vault = temp("replace");
    std::fs::write(
        vault.join(FOLDER).join("reviewer.md"),
        "---\nsummary: Strict.\npurpose: review\npolicy: reviewer\nwriter: false\nlanes: [codex, claude]\nmodels: { codex: gpt-5 }\n---\nReview hard.\n",
    )
    .unwrap();
    let cat = Catalogue::load(&vault);
    let r = cat.get("reviewer").unwrap();
    assert_eq!(r.source, Source::Vault);
    assert_eq!(r.lanes, ["codex", "claude"]);
    assert_eq!(r.brief, "Review hard.");
    assert_eq!(r.model_for("codex"), Some("gpt-5"));
    // A model is never carried to another agent.
    assert_eq!(r.model_for("claude"), None);
    assert_eq!(cat.roles().len(), 7, "replaced, not added");
}

#[test]
fn a_broken_role_file_is_named_and_not_swapped_for_the_builtin() {
    let vault = temp("broken");
    std::fs::write(
        vault.join(FOLDER).join("builder.md"),
        "---\npurpose: wizardry\n---\nBuild.\n",
    )
    .unwrap();
    std::fs::write(
        vault.join(FOLDER).join("empty.md"),
        "---\npurpose: code\n---\n",
    )
    .unwrap();
    let cat = Catalogue::load(&vault);
    let err = cat.get("builder").unwrap_err().to_string();
    assert!(
        err.contains("does not parse") && err.contains("wizardry"),
        "{err}"
    );
    assert!(
        cat.get("empty")
            .unwrap_err()
            .to_string()
            .contains("no brief")
    );
    // The other built-ins are untouched.
    assert!(cat.get("reviewer").is_ok());
}

#[test]
fn a_new_vault_role_defaults_to_writing_only_for_code_and_general() {
    let r = parse_role("scribe", "---\npurpose: research\n---\nRead.").unwrap();
    assert!(!r.writer);
    let r = parse_role("hand", "---\npurpose: code\n---\nBuild.").unwrap();
    assert!(r.writer);
}

#[test]
fn the_three_templates_ship_and_only_name_real_roles() {
    let vault = temp("tpl");
    let (all, broken) = templates::load(&vault);
    assert!(broken.is_empty());
    let names: Vec<&str> = all.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["build-pair", "feature-team", "research-squad"]);
    let cat = Catalogue::builtin();
    for t in &all {
        assert!(
            t.problems(&cat).is_empty(),
            "{}: {:?}",
            t.name,
            t.problems(&cat)
        );
        assert!(t.plan_skeleton("goal").contains("## Members"));
    }
    let feature = all.iter().find(|t| t.name == "feature-team").unwrap();
    assert!(feature.integrate);
    assert_eq!(feature.most_helpers(), 5);
}

#[test]
fn a_template_file_replaces_a_builtin_and_a_bad_role_in_it_is_a_problem() {
    let vault = temp("tpl-file");
    std::fs::write(
        vault.join(FOLDER).join("templates").join("build-pair.md"),
        "---\nsummary: Mine.\nmembers:\n  - { role: builder }\n  - { role: gremlin, up_to: 2 }\n---\nWhy.\n",
    )
    .unwrap();
    std::fs::write(
        vault.join(FOLDER).join("templates").join("bad.md"),
        "---\nsummary: x\n---\n",
    )
    .unwrap();
    let (all, broken) = templates::load(&vault);
    let mine = all.iter().find(|t| t.name == "build-pair").unwrap();
    assert_eq!(mine.source, Source::Vault);
    assert_eq!(mine.most_helpers(), 3);
    let problems = mine.problems(&Catalogue::builtin());
    assert_eq!(problems.len(), 1);
    assert!(problems[0].contains("gremlin"));
    assert_eq!(broken.len(), 1);
    assert_eq!(broken[0].0, "bad");
}

#[test]
fn the_gate_sends_one_part_a_chain_and_a_low_value_to_one_helper() {
    let cat = Catalogue::builtin();
    let one = gate::evaluate(&cat, &[part("a", "builder", &["src"], &[])], Worth::Normal).unwrap();
    assert!(!one.team && one.reasons[0].starts_with("Decomposability"));

    let chain = [
        part("a", "explorer", &[], &[]),
        part("b", "writer", &["notes"], &["a"]),
        part("c", "reviewer", &[], &["b"]),
    ];
    let v = gate::evaluate(&cat, &chain, Worth::Normal).unwrap();
    assert!(
        !v.team && v.reasons.iter().any(|r| r.starts_with("Independence")),
        "{:?}",
        v.reasons
    );
    assert_eq!(v.start_together, 1);

    let two = [
        part("a", "explorer", &[], &[]),
        part("b", "explorer", &[], &[]),
    ];
    assert!(gate::evaluate(&cat, &two, Worth::Normal).unwrap().team);
    let low = gate::evaluate(&cat, &two, Worth::Low).unwrap();
    assert!(!low.team && low.reasons[0].starts_with("Value"));
}

#[test]
fn the_gate_refuses_writers_that_would_collide() {
    let cat = Catalogue::builtin();
    let meet = [
        part("api", "builder", &["crates/api"], &[]),
        part("api tests", "builder", &["crates/api/tests"], &[]),
    ];
    let v = gate::evaluate(&cat, &meet, Worth::High).unwrap();
    assert!(
        !v.team && v.reasons[0].contains("paths that meet"),
        "{:?}",
        v.reasons
    );

    let unowned = [
        part("a", "builder", &[], &[]),
        part("b", "builder", &["x"], &[]),
    ];
    let v = gate::evaluate(&cat, &unowned, Worth::Normal).unwrap();
    assert!(v.reasons.iter().any(|r| r.contains("names no owns paths")));

    let apart = [
        part("a", "builder", &["a"], &[]),
        part("b", "builder", &["b"], &[]),
    ];
    assert!(gate::evaluate(&cat, &apart, Worth::Normal).unwrap().team);

    // A worktree of its own is apart from the shared folder.
    let mut own = unowned.to_vec();
    own.iter_mut().for_each(|p| p.worktree = true);
    assert!(gate::evaluate(&cat, &own, Worth::Normal).unwrap().team);
}

#[test]
fn the_gate_rejects_input_it_cannot_score() {
    let cat = Catalogue::builtin();
    let e = |parts: &[Part]| {
        gate::evaluate(&cat, parts, Worth::Normal)
            .unwrap_err()
            .to_string()
    };
    assert!(
        e(&[
            part("a", "wizard", &[], &[]),
            part("b", "builder", &["x"], &[])
        ])
        .contains("unknown role")
    );
    assert!(
        e(&[
            part("a", "explorer", &[], &["ghost"]),
            part("b", "explorer", &[], &[])
        ])
        .contains("not a part")
    );
    assert!(
        e(&[
            part(" ", "explorer", &[], &[]),
            part("b", "explorer", &[], &[])
        ])
        .contains("title")
    );
    assert!(Worth::parse("huge").is_err());
}

#[test]
fn too_many_parts_is_two_teams() {
    let cat = Catalogue::builtin();
    let parts: Vec<Part> = (0..gate::MOST_PARTS + 1)
        .map(|i| part(&format!("p{i}"), "explorer", &[], &[]))
        .collect();
    let v = gate::evaluate(&cat, &parts, Worth::Normal).unwrap();
    assert!(!v.team && v.reasons[0].contains("two teams"));
}
