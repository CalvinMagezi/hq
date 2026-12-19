//! Rules learned from the owner's approvals, at the governance layer
//! (`docs/security/APPROVAL_RULES.md`). The computer is scripted: the outbound check answers per
//! branch (`outbound::set_test_rule_verdict`), so each test names its own branch.

use super::*;
use anyhow::Result;
use async_trait::async_trait;
use hq_core::types::ToolResult;
use hq_db::approval_rules::{self, APPROVALS_FOR_OFFER, RuleKey};
use hq_tools::host_run::outbound::{self, Checked, Verdict};
use hq_tools::host_run::rule;
use serde_json::Value;
use std::sync::Arc;

const NOW: i64 = 1_800_000_000;

/// Reports the arguments it was run with, under the host command tool's name.
struct EchoHostRun;

#[async_trait]
impl crate::tools::AgentTool for EchoHostRun {
    fn name(&self) -> &str {
        hq_tools::host_run::TOOL
    }
    fn description(&self) -> &str {
        "test tool"
    }
    fn parameters(&self) -> Value {
        Value::Object(Default::default())
    }
    async fn execute(&self, _id: &str, args: Value) -> Result<ToolResult> {
        Ok(crate::coding::text_result(args.to_string()))
    }
}

fn push(branch: &str) -> Value {
    serde_json::json!({
        "host": "macbook", "cwd": "/Users/alice/project",
        "argv": ["git", "push", "origin", branch],
    })
}

/// What the scripted computer reads for pushes of `branch`: `origin` names `project` and the
/// outbound check is clean.
fn computer_says(branch: &str, project: &str) {
    outbound::set_test_rule_verdict(
        branch,
        Some(project),
        Verdict::Clear(Checked::placeholder()),
    );
}

fn key(project: &str, branch: &str) -> RuleKey {
    RuleKey::new(
        project,
        rule::TOOL,
        rule::SHAPE,
        &rule::destination(project, branch),
    )
}

/// The owner approved this destination three times and chose "always allow this here".
fn owner_made_a_rule(db: &hq_db::Database, project: &str, branch: &str) {
    let k = key(project, branch);
    for _ in 0..APPROVALS_FOR_OFFER {
        approval_rules::record_approval(db, &k, NOW).unwrap();
    }
    approval_rules::create(db, &k, chrono::Utc::now().timestamp()).unwrap();
}

/// One turn of the chat `scope`: its own guardian, its own taint, the chat's approvals.
fn turn(db: &Arc<hq_db::Database>, scope: &str) -> ToolGuardian {
    let mut guardian = ToolGuardian::new(
        vec![std::env::temp_dir()],
        SecurityProfile::Guarded,
        PermissionMode::Default,
    );
    guardian.set_owner_approval(Some(OwnerApproval::new(db.clone(), scope)));
    guardian
}

async fn run(guardian: &ToolGuardian, args: &Value) -> String {
    let governed = guardian.govern(Box::new(EchoHostRun));
    let out = governed.execute("1", args.clone()).await.unwrap();
    out.content
        .first()
        .map(|c| c.text.clone())
        .unwrap_or_default()
}

fn waits(text: &str) -> bool {
    text.contains("Waiting for the owner")
}

fn new_db() -> Arc<hq_db::Database> {
    Arc::new(hq_db::Database::open_memory().unwrap())
}

fn candidates(db: &hq_db::Database) -> i64 {
    db.with_conn(|c| {
        Ok(
            c.query_row("SELECT COUNT(*) FROM approval_rule_candidates", [], |r| {
                r.get(0)
            })?,
        )
    })
    .unwrap()
}

/// Requirement 2: a rule covers exactly its project, shape and destination.
#[tokio::test]
async fn a_rule_covers_exactly_its_project_shape_and_destination() {
    let db = new_db();
    owner_made_a_rule(&db, "acme/widgets", "rule-cover-a");
    let guardian = turn(&db, "web:t1");

    computer_says("rule-cover-a", "acme/widgets");
    let ran = run(&guardian, &push("rule-cover-a")).await;
    let seen: Value = serde_json::from_str(&ran).unwrap_or_else(|_| panic!("{ran}"));
    let args = push("rule-cover-a");
    assert_eq!(
        seen[hq_tools::host_run::MARKER_ARG],
        serde_json::json!(hq_core::approval_key::args_digest(&args))
    );
    assert_eq!(
        seen[rule::RULE_ARG],
        serde_json::json!(rule::rule_marker(&args, "acme/widgets")),
        "the tool is told which project the rule is for, bound to these words"
    );
    assert_eq!(
        approval_rules::list(&db, chrono::Utc::now().timestamp()).unwrap()[0].uses,
        1
    );

    // Another repository for the same branch name: the rule names the first one only.
    computer_says("rule-cover-a", "acme/gadgets");
    assert!(waits(&run(&guardian, &push("rule-cover-a")).await));
    // Another branch of the same repository.
    computer_says("rule-cover-b", "acme/widgets");
    assert!(waits(&run(&guardian, &push("rule-cover-b")).await));
    // Extra, reordered or changed words are not this shape at all.
    computer_says("rule-cover-a", "acme/widgets");
    for argv in [
        serde_json::json!(["git", "push", "origin", "rule-cover-a", "--force"]),
        serde_json::json!(["git", "push", "--force", "origin", "rule-cover-a"]),
        serde_json::json!(["git", "push", "-u", "origin", "rule-cover-a"]),
        serde_json::json!(["git", "push", "rule-cover-a", "origin"]),
        serde_json::json!(["git", "push", "origin", "+rule-cover-a"]),
        serde_json::json!(["git", "push", "origin", "rule-cover-a:main"]),
        serde_json::json!(["git", "push", "upstream", "rule-cover-a"]),
        serde_json::json!(["env", "git", "push", "origin", "rule-cover-a"]),
    ] {
        let mut call = push("rule-cover-a");
        call["argv"] = argv.clone();
        // A fresh chat each time: five requests waiting is the cap on asking.
        let fresh = db_with_rule("acme/widgets", "rule-cover-a");
        let text = run(&turn(&fresh, "web:t1"), &call).await;
        assert!(waits(&text), "{argv}: {text}");
    }
    // The same shape in a computer's other folder is the same project: the rule is the repository's.
    let mut elsewhere = push("rule-cover-a");
    elsewhere["cwd"] = serde_json::json!("/Users/alice/clone-two");
    elsewhere["host"] = serde_json::json!("server");
    assert!(run(&guardian, &elsewhere).await.contains(rule::RULE_ARG));
}

fn db_with_rule(project: &str, branch: &str) -> Arc<hq_db::Database> {
    let db = new_db();
    owner_made_a_rule(&db, project, branch);
    db
}

/// Requirement 4: after the chat read outside text, a rule applies because it fixes its
/// destination; a destination it does not name still asks, and so does a push the outbound check
/// holds back.
#[tokio::test]
async fn after_outside_text_a_rule_applies_only_to_its_fixed_destination() {
    let db = db_with_rule("acme/widgets", "rule-taint-a");
    let guardian = turn(&db, "web:t1");
    guardian.taint().mark("web_fetch");
    assert!(guardian.taint().is_hard_tainted());

    computer_says("rule-taint-a", "acme/widgets");
    assert!(
        run(&guardian, &push("rule-taint-a"))
            .await
            .contains(rule::RULE_ARG)
    );
    computer_says("rule-taint-a", "acme/gadgets");
    assert!(waits(&run(&guardian, &push("rule-taint-a")).await));
    computer_says("rule-taint-b", "acme/widgets");
    assert!(waits(&run(&guardian, &push("rule-taint-b")).await));
    // The check held the push back (a credential in a commit): the rule does not override it.
    outbound::set_test_rule_verdict(
        "rule-taint-a",
        Some("acme/widgets"),
        Verdict::Ask("a commit holds a credential".into()),
    );
    assert!(waits(&run(&guardian, &push("rule-taint-a")).await));
}

/// The two-turn case: chat state is the chat's, not a turn's. A rule made while one turn ran
/// covers the next turn of the same chat; a revoke lands for the very next call; a decline in
/// one turn is felt by the next.
#[tokio::test]
async fn a_rule_and_its_removal_belong_to_the_project_not_to_a_turn() {
    let db = new_db();
    computer_says("rule-turns-a", "acme/widgets");
    let turn_one = turn(&db, "web:t1");
    assert!(
        waits(&run(&turn_one, &push("rule-turns-a")).await),
        "no rule yet"
    );

    owner_made_a_rule(&db, "acme/widgets", "rule-turns-a");
    // A second turn of the same chat, and a turn of another chat: the repository's rule.
    let turn_two = turn(&db, "web:t1");
    let other_chat = turn(&db, "web:t2");
    assert!(
        run(&turn_two, &push("rule-turns-a"))
            .await
            .contains(rule::RULE_ARG)
    );
    assert!(
        run(&other_chat, &push("rule-turns-a"))
            .await
            .contains(rule::RULE_ARG)
    );
    // The first turn is still alive and sees it too.
    assert!(
        run(&turn_one, &push("rule-turns-a"))
            .await
            .contains(rule::RULE_ARG)
    );

    // A call a rule already cleared is read once more right before its push: the rule must still
    // be there then. A revoke landing after the clearance stops the push (Stop everything is the same store write, tested in hq-web).
    let seen: Value = serde_json::from_str(&run(&turn_two, &push("rule-turns-a")).await).unwrap();
    assert!(rule::confirm(&seen).is_ok(), "still covered: it goes");
    let cleared: Value =
        serde_json::from_str(&run(&turn_two, &push("rule-turns-a")).await).unwrap();
    let id = approval_rules::list(&db, chrono::Utc::now().timestamp()).unwrap()[0].id;
    assert!(approval_rules::revoke(&db, id, chrono::Utc::now().timestamp()).unwrap());
    assert!(
        rule::confirm(&cleared).is_err(),
        "revoked after the clearance and before the push: nothing is pushed"
    );
    let db_b = db_with_rule("acme/widgets", "rule-turns-a");
    let cleared: Value =
        serde_json::from_str(&run(&turn(&db_b, "web:t1"), &push("rule-turns-a")).await).unwrap();
    let b_id = approval_rules::list(&db_b, chrono::Utc::now().timestamp()).unwrap()[0].id;
    assert!(approval_rules::revoke(&db_b, b_id, chrono::Utc::now().timestamp()).unwrap());
    assert!(
        rule::confirm(&cleared).is_err(),
        "a revoke in a second database lands in the same window"
    );
    // Put the rule back for the revoke checks below.
    owner_made_a_rule(&db, "acme/widgets", "rule-turns-a");

    // The owner revokes it. Every turn, live or new, asks on its next call.
    let id = approval_rules::list(&db, chrono::Utc::now().timestamp()).unwrap()[0].id;
    assert!(approval_rules::revoke(&db, id, chrono::Utc::now().timestamp()).unwrap());
    for guardian in [&turn_one, &turn_two, &other_chat, &turn(&db, "web:t1")] {
        // Each call raises its own request, so a fresh chat avoids the cap of five waiting.
        let text = run(guardian, &push("rule-turns-a")).await;
        assert!(waits(&text), "{text}");
    }
}

/// Requirement 5: a turn nobody typed, a driver turn and a sub-agent never use or earn a rule.
#[tokio::test]
async fn unattended_driver_and_sub_agent_turns_neither_use_nor_earn_a_rule() {
    // Unattended: nobody to ask. It must not run, and no candidate is made.
    let db = db_with_rule("acme/widgets", "rule-quiet-a");
    computer_says("rule-quiet-a", "acme/widgets");
    let unattended = turn(&db, "web:t1");
    unattended.taint().set_unattended();
    assert!(
        !run(&unattended, &push("rule-quiet-a"))
            .await
            .contains(rule::RULE_ARG)
    );
    assert_eq!(candidates(&db), 0);

    // A driver turn.
    let driver = turn(&db, "web:t1");
    driver.taint().set_driver_turn();
    assert!(
        !run(&driver, &push("rule-quiet-a"))
            .await
            .contains(rule::RULE_ARG)
    );
    assert_eq!(candidates(&db), 0);

    // A sub-agent asks under the chat's approvals but has no rules.
    let mut sub = ToolGuardian::new(
        vec![std::env::temp_dir()],
        SecurityProfile::Guarded,
        PermissionMode::Default,
    );
    sub.set_owner_approval(Some(
        OwnerApproval::new(db.clone(), "web:t1").without_rules(),
    ));
    let text = run(&sub, &push("rule-quiet-a")).await;
    assert!(waits(&text), "{text}");
    assert_eq!(candidates(&db), 0, "a sub-agent's card earns nothing");

    // A turn the owner's answer resumed: the chat's rules apply to what runs, but nothing it asks
    // is counted toward a new rule.
    let db = new_db();
    computer_says("rule-quiet-b", "acme/widgets");
    let resumed = turn(&db, "web:t1");
    resumed.taint().set_resumed_by_answer();
    assert!(waits(&run(&resumed, &push("rule-quiet-b")).await));
    let card = approval_rules::candidate(&db, &newest_item(&db))
        .unwrap()
        .unwrap();
    assert!(!card.countable && !card.offered);
}

/// The newest `host_run` card of the chat, as its inbox item id.
fn newest_item(db: &hq_db::Database) -> String {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT id FROM value_items WHERE dedup_key LIKE '%:host_run:%' ORDER BY rowid DESC LIMIT 1",
            [],
            |r| r.get(0),
        )?)
    })
    .unwrap()
}

/// The offer: the card after three approvals of the same thing offers a rule; before that, after
/// outside text, with the check holding the push back, or for another destination, it does not.
#[tokio::test]
async fn the_card_offers_a_rule_only_after_three_clean_approvals_of_the_same_thing() {
    let k = key("acme/widgets", "rule-offer-a");
    let offered = |db: &hq_db::Database| {
        approval_rules::candidate(db, &newest_item(db))
            .unwrap()
            .unwrap()
            .offered
    };
    computer_says("rule-offer-a", "acme/widgets");

    let db = new_db();
    assert!(waits(
        &run(&turn(&db, "web:t1"), &push("rule-offer-a")).await
    ));
    assert!(!offered(&db), "the first card offers nothing");
    for _ in 0..APPROVALS_FOR_OFFER {
        approval_rules::record_approval(&db, &k, NOW).unwrap();
    }
    // The next card, in another chat (no waiting-request cap in the way), offers it.
    let db2 = db_clone_counts(&k);
    assert!(waits(
        &run(&turn(&db2, "web:t1"), &push("rule-offer-a")).await
    ));
    assert!(offered(&db2));
    // Not after outside text...
    let tainted_db = db_clone_counts(&k);
    let tainted = turn(&tainted_db, "web:t1");
    tainted.taint().mark("web_fetch");
    assert!(waits(&run(&tainted, &push("rule-offer-a")).await));
    assert!(!offered(&tainted_db));
    // ...but a local look in the repository (a soft source) does not stop it.
    let soft_db = db_clone_counts(&k);
    let soft = turn(&soft_db, "web:t1");
    soft.taint().mark(SOFT_SOURCE);
    assert!(waits(&run(&soft, &push("rule-offer-a")).await));
    assert!(offered(&soft_db));
    // ...not when the check held the push back...
    outbound::set_test_rule_verdict(
        "rule-offer-a",
        Some("acme/widgets"),
        Verdict::Ask("x".into()),
    );
    let held_db = db_clone_counts(&k);
    assert!(waits(
        &run(&turn(&held_db, "web:t1"), &push("rule-offer-a")).await
    ));
    assert!(!offered(&held_db));
    // ...and not for a destination that has not earned it.
    computer_says("rule-offer-b", "acme/widgets");
    let other_db = db_clone_counts(&k);
    assert!(waits(
        &run(&turn(&other_db, "web:t1"), &push("rule-offer-b")).await
    ));
    assert!(!offered(&other_db));
}

fn db_clone_counts(k: &RuleKey) -> Arc<hq_db::Database> {
    let db = new_db();
    for _ in 0..APPROVALS_FOR_OFFER {
        approval_rules::record_approval(&db, k, NOW).unwrap();
    }
    db
}

/// The cloud tripwire: a chat that read from a cloud account does not push unasked by rule either.
#[tokio::test]
async fn the_cloud_tripwire_and_a_read_only_session_stop_a_rule() {
    let db = db_with_rule("acme/widgets", "rule-wire-a");
    computer_says("rule-wire-a", "acme/widgets");
    let guardian = turn(&db, "web:t1");
    guardian.taint().set_cloud_use();
    assert!(waits(&run(&guardian, &push("rule-wire-a")).await));

    // The store's own mark, as a second turn of the chat would find it.
    let db = db_with_rule("acme/widgets", "rule-wire-a");
    hq_db::owner_push_tripwire::trip(&db, "web:t1", "cloud_read").unwrap();
    assert!(waits(
        &run(&turn(&db, "web:t1"), &push("rule-wire-a")).await
    ));

    // A read-only session puts every change to the owner.
    let db = db_with_rule("acme/widgets", "rule-wire-a");
    let mut read_only = ToolGuardian::new(
        vec![std::env::temp_dir()],
        SecurityProfile::Guarded,
        PermissionMode::DontAsk,
    );
    read_only.set_owner_approval(Some(OwnerApproval::new(db.clone(), "web:t1")));
    assert!(waits(&run(&read_only, &push("rule-wire-a")).await));
}

/// Requirement 6: every database or parse error falls back to asking.
#[tokio::test]
async fn a_store_that_fails_means_asking() {
    computer_says("rule-fail-a", "acme/widgets");
    // The rules table cannot be read: a rule that was made covers nothing.
    let db = db_with_rule("acme/widgets", "rule-fail-a");
    db.with_conn(|c| {
        c.execute_batch("DROP TABLE approval_rules")?;
        Ok(())
    })
    .unwrap();
    let text = run(&turn(&db, "web:t1"), &push("rule-fail-a")).await;
    assert!(waits(&text), "{text}");
    // The candidate or count tables cannot be read or written: the card is asked as it always was,
    // with no offer.
    for table in ["approval_rule_candidates", "approval_rule_progress"] {
        let db = new_db();
        db.with_conn(|c| {
            c.execute_batch(&format!("DROP TABLE {table}"))?;
            Ok(())
        })
        .unwrap();
        let text = run(&turn(&db, "web:t1"), &push("rule-fail-a")).await;
        assert!(waits(&text), "{table} dropped: {text}");
    }
    // The computer cannot say where `origin` goes: it asks.
    let db = db_with_rule("acme/widgets", "rule-fail-b");
    outbound::set_test_rule_verdict("rule-fail-b", None, Verdict::Ask("could not read".into()));
    assert!(waits(
        &run(&turn(&db, "web:t1"), &push("rule-fail-b")).await
    ));
    // A rule row with garbage in it covers nothing.
    let db = db_with_rule("acme/widgets", "rule-fail-c");
    db.with_conn(|c| {
        c.execute(
            "UPDATE approval_rules SET project = 'not a repo', destination = ''",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    computer_says("rule-fail-c", "acme/widgets");
    assert!(waits(
        &run(&turn(&db, "web:t1"), &push("rule-fail-c")).await
    ));
}

/// Nothing in this family of commands ever makes a candidate, so none can be offered or declined
/// into a rule: the allow-list is the shape in `rule.rs`.
#[tokio::test]
async fn commands_outside_the_allow_list_leave_no_candidate() {
    let db = new_db();
    computer_says("rule-none-a", "acme/widgets");
    for argv in [
        serde_json::json!(["git", "push", "--force", "origin", "rule-none-a"]),
        serde_json::json!(["git", "push", "origin", "main"]),
        serde_json::json!(["sh", "-c", "git push origin rule-none-a"]),
        serde_json::json!(["npm", "install", "left-pad"]),
        serde_json::json!(["curl", "https://example.com"]),
        serde_json::json!(["gh", "pr", "create"]),
    ] {
        let mut call = push("rule-none-a");
        call["argv"] = argv.clone();
        let fresh = Arc::new(hq_db::Database::open_memory().unwrap());
        let text = run(&turn(&fresh, "web:t1"), &call).await;
        assert!(waits(&text), "{argv}: {text}");
        assert_eq!(candidates(&fresh), 0, "{argv}");
    }
    drop(db);
}

async fn approve_and_spend(db: &Arc<hq_db::Database>, guardian: &ToolGuardian, call: &Value) {
    let id = newest_item(db);
    assert!(hq_db::value_items::approve_by_id(db, &id).unwrap());
    assert!(
        !waits(&run(guardian, call).await),
        "the approved call runs once"
    );
}

/// Requirement 5, with the table not empty: a card raised by a sub-agent, a driver turn, a turn
/// that could not read the computer or one raised after `origin` changed, in the chat of an
/// offered card, inherits none of its offer, so none of them can make a rule or name the old
/// repository.
#[tokio::test]
async fn a_later_card_inherits_no_offer_from_an_offered_one() {
    let db = new_db();
    let k = key("acme/widgets", "rule-inherit-a");
    for _ in 0..APPROVALS_FOR_OFFER {
        approval_rules::record_approval(&db, &k, NOW).unwrap();
    }
    computer_says("rule-inherit-a", "acme/widgets");
    let call = push("rule-inherit-a");

    // The owner's own turn: the card is offered.
    let own = turn(&db, "web:t1");
    assert!(waits(&run(&own, &call).await));
    let first = approval_rules::candidate(&db, &newest_item(&db))
        .unwrap()
        .unwrap();
    assert!(first.offered && first.countable);
    approve_and_spend(&db, &own, &call).await;

    // A sub-agent of the same chat asks the same call: a new card, with no candidate.
    let mut sub = ToolGuardian::new(
        vec![std::env::temp_dir()],
        SecurityProfile::Guarded,
        PermissionMode::Default,
    );
    sub.set_owner_approval(Some(
        OwnerApproval::new(db.clone(), "web:t1").without_rules(),
    ));
    assert!(waits(&run(&sub, &call).await));
    let sub_card = newest_item(&db);
    assert!(
        approval_rules::candidate(&db, &sub_card).unwrap().is_none(),
        "sub-agent"
    );
    approve_and_spend(&db, &sub, &call).await;

    // A driver turn.
    let driver = turn(&db, "web:t1");
    driver.taint().set_driver_turn();
    assert!(waits(&run(&driver, &call).await));
    assert!(
        approval_rules::candidate(&db, &newest_item(&db))
            .unwrap()
            .is_none(),
        "driver"
    );
    approve_and_spend(&db, &driver, &call).await;

    // The computer cannot be reached.
    outbound::set_test_rule_verdict("rule-inherit-a", None, Verdict::Ask("unreachable".into()));
    let blind = turn(&db, "web:t1");
    assert!(waits(&run(&blind, &call).await));
    assert!(
        approval_rules::candidate(&db, &newest_item(&db))
            .unwrap()
            .is_none(),
        "unreachable computer"
    );
    approve_and_spend(&db, &blind, &call).await;

    // `origin` now names another repository: the card is about that one, and offers nothing.
    computer_says("rule-inherit-a", "acme/other");
    let moved = turn(&db, "web:t1");
    assert!(waits(&run(&moved, &call).await));
    let card = approval_rules::candidate(&db, &newest_item(&db))
        .unwrap()
        .unwrap();
    assert_eq!(card.key.project, "acme/other");
    assert!(!card.offered, "acme/other has earned nothing");
}

// ---- Rules for one kind of command in one folder (git add, commit, fetch, switch) ----

fn git_call(cwd: &str, argv: Value) -> Value {
    serde_json::json!({ "host": "macbook", "cwd": cwd, "argv": argv })
}

fn commit_in(cwd: &str) -> Value {
    git_call(cwd, serde_json::json!(["git", "commit", "-m", "Fix typo"]))
}

fn kind_key(cwd: &str, label: &str) -> RuleKey {
    RuleKey::new(
        &format!("macbook:{cwd}"),
        rule::TOOL,
        rule::KIND_SHAPE,
        label,
    )
}

fn owner_made_a_kind_rule(db: &hq_db::Database, cwd: &str, label: &str, made_at: i64) {
    let k = kind_key(cwd, label);
    for _ in 0..APPROVALS_FOR_OFFER {
        approval_rules::record_approval(db, &k, NOW).unwrap();
    }
    approval_rules::create(db, &k, made_at).unwrap();
}

const FOLDER: &str = "/Users/alice/project";

#[tokio::test]
async fn a_kind_rule_covers_exactly_its_kind_folder_and_computer() {
    let db = new_db();
    let call = commit_in(FOLDER);
    let guardian = turn(&db, "web:t1");
    assert!(waits(&run(&guardian, &call).await), "no rule yet");

    owner_made_a_kind_rule(&db, FOLDER, "git commit", chrono::Utc::now().timestamp());
    let ran = run(&turn(&db, "web:t1"), &call).await;
    let seen: Value = serde_json::from_str(&ran).unwrap_or_else(|_| panic!("{ran}"));
    assert_eq!(
        seen[hq_tools::host_run::MARKER_ARG],
        serde_json::json!(hq_core::approval_key::args_digest(&call))
    );
    assert!(seen.get(rule::RULE_ARG).is_none(), "a kind is not a push");
    assert_eq!(
        approval_rules::list(&db, chrono::Utc::now().timestamp())
            .unwrap()
            .iter()
            .map(|r| r.uses)
            .sum::<i64>(),
        1
    );

    // Another folder, another computer, another kind and another chat's call without the rule.
    let others = [
        commit_in("/Users/alice/other"),
        serde_json::json!({ "host": "desktop", "cwd": FOLDER, "argv": ["git", "commit", "-m", "x"] }),
        git_call(FOLDER, serde_json::json!(["git", "add", "-A"])),
        git_call(
            FOLDER,
            serde_json::json!(["git", "commit", "--amend", "-m", "x"]),
        ),
        git_call(
            FOLDER,
            serde_json::json!(["git", "push", "origin", "feat-a"]),
        ),
        git_call(FOLDER, serde_json::json!(["cargo", "test"])),
        git_call(FOLDER, serde_json::json!(["sh", "-c", "git commit -m x"])),
    ];
    for call in others {
        // A new chat each time: five requests waiting is the cap on asking.
        let text = run(&turn(&db, &format!("web:other-{call}")), &call).await;
        assert!(waits(&text), "{call}: {text}");
    }
}

#[tokio::test]
async fn a_kind_rule_holds_after_outside_text_like_the_chats_own_allow_but_never_unattended() {
    let db = new_db();
    owner_made_a_kind_rule(&db, FOLDER, "git commit", chrono::Utc::now().timestamp());
    let tainted = turn(&db, "web:t1");
    tainted.taint().mark("web_fetch");
    assert!(tainted.taint().is_hard_tainted());
    assert!(
        run(&tainted, &commit_in(FOLDER))
            .await
            .contains(hq_tools::host_run::MARKER_ARG)
    );
    let unattended = turn(&db, "web:t2");
    unattended.taint().set_unattended();
    assert!(
        !run(&unattended, &commit_in(FOLDER))
            .await
            .contains(hq_tools::host_run::MARKER_ARG)
    );
}

#[tokio::test]
async fn a_kind_rule_nobody_reviewed_stops_covering_after_its_grace() {
    let db = new_db();
    let now = chrono::Utc::now().timestamp();
    let day = 24 * 60 * 60;
    // Made 11 days ago: the review was due 4 days ago and the grace ended a day ago.
    owner_made_a_kind_rule(&db, FOLDER, "git commit", now - 11 * day);
    let text = run(&turn(&db, "web:t1"), &commit_in(FOLDER)).await;
    assert!(waits(&text), "{text}");
    // Made 9 days ago it is still inside its grace.
    let db = new_db();
    owner_made_a_kind_rule(&db, FOLDER, "git commit", now - 9 * day);
    assert!(
        run(&turn(&db, "web:t1"), &commit_in(FOLDER))
            .await
            .contains(hq_tools::host_run::MARKER_ARG)
    );
    // Kept, it never ends.
    let db = new_db();
    owner_made_a_kind_rule(&db, FOLDER, "git commit", now - 11 * day - 400 * day);
    let id = approval_rules::list(&db, now - 11 * day - 400 * day).unwrap()[0].id;
    // The owner kept it a week after making it.
    assert!(approval_rules::keep_rule(&db, id, now - 411 * day + 7 * day).unwrap());
    assert!(
        run(&turn(&db, "web:t1"), &commit_in(FOLDER))
            .await
            .contains(hq_tools::host_run::MARKER_ARG)
    );
}

#[tokio::test]
async fn a_kind_card_remembers_what_it_is_about_and_offers_after_three_clean_approvals() {
    let db = new_db();
    let k = kind_key(FOLDER, "git commit");
    let offered = |db: &hq_db::Database| {
        approval_rules::candidate(db, &newest_item(db))
            .unwrap()
            .unwrap()
    };
    for n in 0..APPROVALS_FOR_OFFER {
        let guardian = turn(&db, "web:t1");
        assert!(waits(&run(&guardian, &commit_in(FOLDER)).await));
        let card = offered(&db);
        assert_eq!(card.key, k);
        assert!(card.countable && !card.offered, "approval {n}");
        approve_and_spend(&db, &guardian, &commit_in(FOLDER)).await;
        approval_rules::record_approval(&db, &k, NOW).unwrap();
    }
    let guardian = turn(&db, "web:t1");
    assert!(waits(&run(&guardian, &commit_in(FOLDER)).await));
    assert!(offered(&db).offered, "the fourth card offers the rule");

    // After outside text the same card counts nothing and offers nothing.
    let tainted = turn(&db, "web:t1");
    tainted.taint().mark("web_fetch");
    let other_words = git_call(
        FOLDER,
        serde_json::json!(["git", "commit", "-m", "Second change"]),
    );
    assert!(waits(&run(&tainted, &other_words).await));
    let card = offered(&db);
    assert!(!card.countable && !card.offered);
}

#[tokio::test]
async fn kinds_outside_the_four_leave_no_candidate() {
    for argv in [
        serde_json::json!(["cargo", "test"]),
        serde_json::json!(["npm", "run", "build"]),
        serde_json::json!(["git", "pull", "--ff-only"]),
        serde_json::json!(["git", "merge", "feature-x"]),
        serde_json::json!(["mkdir", "out"]),
        serde_json::json!(["git", "push", "origin", "hq/feat-a"]),
    ] {
        let fresh = new_db();
        let text = run(&turn(&fresh, "web:t1"), &git_call(FOLDER, argv.clone())).await;
        assert!(waits(&text), "{argv}: {text}");
        assert_eq!(candidates(&fresh), 0, "{argv}");
    }
}
