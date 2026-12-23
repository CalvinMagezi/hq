//! The gather over an in-memory database with a fixed clock: Kampala is UTC+3.

use super::*;
use chrono::TimeZone;
use hq_core::night::Mark;

fn at(h: u32, m: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 17, h, m, 0).unwrap()
}

fn db() -> Database {
    let db = Database::open_memory().unwrap();
    hq_db::owner_prefs::set(&db, hq_db::owner_prefs::OWNER_TIMEZONE, "Africa/Kampala").unwrap();
    db
}

fn answered(db: &Database, host: &str, now: DateTime<Utc>) {
    let own = Build::own();
    hq_db::host_builds::note_answered(db, host, &own.version, &own.git_sha, now.timestamp())
        .unwrap();
}

fn line<'a>(r: &'a Readiness, check: &str) -> &'a hq_core::night::Line {
    r.lines.iter().find(|l| l.check == check).unwrap()
}

#[test]
fn an_empty_install_has_nothing_to_run_helpers_on_and_nowhere_to_publish() {
    let r = readiness(&db(), &HqConfig::default(), at(19, 0));
    assert_eq!(line(&r, "computers").mark, Mark::Fix);
    assert_eq!(line(&r, "repo").mark, Mark::Fix);
    assert_eq!(r.worst(), Mark::Fix);
}

#[test]
fn a_computer_that_answered_on_hqs_own_build_is_fine_and_its_keep_awake_is_unknown() {
    let db = db();
    let now = at(19, 0);
    answered(&db, "macbook", now);
    let r = readiness(&db, &HqConfig::default(), now);
    assert_eq!(line(&r, "computers").mark, Mark::Ok);
    assert!(line(&r, "computers").text.starts_with("macbook answering"));
    assert!(
        line(&r, "awake")
            .text
            .contains("cannot see whether macbook")
    );
}

#[test]
fn this_machines_own_keep_awake_setting_is_read_from_config() {
    let db = db();
    let now = at(19, 0);
    answered(&db, hq_core::config::NATIVE_HOST, now);
    let mut config = HqConfig::default();
    let off = readiness(&db, &config, now);
    assert!(line(&off, "awake").text.contains("keep-awake is off"));
    config.agent_host.keep_awake = KeepAwake::WhileSessions;
    let on = readiness(&db, &config, now);
    assert_eq!(line(&on, "awake").mark, Mark::Ok);
    assert!(line(&on, "computers").text.starts_with("this computer"));
}

#[test]
fn a_computer_that_stopped_answering_is_a_fix_and_an_old_look_is_only_a_watch() {
    let db = db();
    let now = at(19, 0);
    hq_db::host_builds::note_answered(&db, "macbook", "0.9.1-main.1", "", (now.timestamp()) - 100)
        .unwrap();
    hq_db::host_builds::note_silent(&db, "macbook", now.timestamp()).unwrap();
    let r = readiness(&db, &HqConfig::default(), now);
    assert_eq!(line(&r, "computers").mark, Mark::Fix);
    assert_eq!(line(&r, "computers").text, "macbook is not answering.");
    // Two hours later with no new look: no answer, not a refusal.
    let later = readiness(&db, &HqConfig::default(), now + chrono::Duration::hours(2));
    assert_eq!(line(&later, "computers").mark, Mark::Watch);
}

#[test]
fn a_repository_comes_from_config_a_standing_rule_or_a_card() {
    let db = db();
    let now = at(19, 0);
    let mut config = HqConfig::default();
    config.github_write.repos = vec!["owner/one".into()];
    hq_db::sandbox_grants::add_rule(
        &db,
        &format!("{}owner/two", hq_db::sandbox_grants::REPO_SCOPE),
        "egress",
        "registry.npmjs.org:443",
        "standing",
        now.timestamp(),
        None,
    )
    .unwrap();
    hq_db::job_cards::create(
        &db,
        "web:main",
        ("/work/x", "macbook", "owner/three", "hq/night"),
        (3600, 3),
        now.timestamp(),
    )
    .unwrap();
    let r = readiness(&db, &config, now);
    assert_eq!(
        line(&r, "repo").text,
        "Repository access: owner/one and 2 more."
    );
}

#[test]
fn a_card_to_seven_in_the_morning_covers_the_night_and_one_to_two_does_not() {
    let db = db();
    // 22:00 Kampala is 19:00 UTC.
    let now = at(19, 0);
    hq_db::job_cards::create(
        &db,
        "web:main",
        ("/work/x", "macbook", "owner/r", "hq/night"),
        (9 * 3600, 3),
        now.timestamp(),
    )
    .unwrap();
    let r = readiness(&db, &HqConfig::default(), now);
    assert_eq!(line(&r, "card").text, "Job card in force until 07:00.");
    assert_eq!(line(&r, "card").mark, Mark::Ok);

    let db2 = self::db();
    hq_db::job_cards::create(
        &db2,
        "web:main",
        ("/work/x", "macbook", "owner/r", "hq/night"),
        (4 * 3600, 3),
        now.timestamp(),
    )
    .unwrap();
    let short = readiness(&db2, &HqConfig::default(), now);
    assert_eq!(
        line(&short, "card").text,
        "The job card ends at 02:00, before morning. The queue stops then."
    );
}

#[test]
fn an_ended_card_is_not_in_force() {
    let db = db();
    let now = at(19, 0);
    let card = hq_db::job_cards::create(
        &db,
        "web:main",
        ("/work/x", "macbook", "owner/r", "hq/night"),
        (9 * 3600, 3),
        now.timestamp(),
    )
    .unwrap();
    hq_db::job_cards::end_card(&db, &card.id, "owner", now.timestamp()).unwrap();
    let r = readiness(&db, &HqConfig::default(), now);
    assert!(line(&r, "card").text.starts_with("No job card is active"));
}

#[test]
fn the_report_carries_the_headline_status_and_every_check() {
    let r = readiness(&db(), &HqConfig::default(), at(19, 0));
    let v = report(&r);
    assert_eq!(v["status"], "fix");
    assert!(v["headline"].as_str().unwrap().starts_with("Not ready"));
    assert_eq!(v["checks"].as_array().unwrap().len(), r.lines.len());
    assert!(v["checks"][0]["text"].is_string());
}

#[test]
fn battery_status_words_map_to_power() {
    assert_eq!(power_of("Charging"), Power::Charging);
    assert_eq!(power_of("Full"), Power::Charging);
    assert_eq!(power_of("Not charging"), Power::Charging);
    assert_eq!(power_of("Discharging"), Power::OnBattery);
    assert_eq!(power_of(""), Power::Unknown);
}

#[tokio::test]
async fn the_tool_is_read_only_and_answers_without_arguments() {
    let tool = NightReadyTool::new(Arc::new(db()));
    assert!(tool.is_read_only());
    let out = tool.execute(json!({})).await.unwrap();
    assert!(out["checks"].is_array());
}
