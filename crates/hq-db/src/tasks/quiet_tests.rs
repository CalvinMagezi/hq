//! A claim that asks for quiet time keeps its task through that silence, and no longer.

use super::tests::{make, setup};
use super::*;

const CONFIGURED_TTL: i64 = 900;

fn who(actor: &str) -> LeaseIdentity<'_> {
    LeaseIdentity {
        actor,
        ..Default::default()
    }
}

fn silent_for(c: &rusqlite::Connection, minutes: i64) {
    c.execute(
        "UPDATE task_work_sessions SET last_heartbeat_at = datetime('now', ?1) \
         WHERE ended_at IS NULL",
        rusqlite::params![format!("-{minutes} minutes")],
    )
    .unwrap();
}

#[test]
fn a_quiet_time_holds_the_task_past_the_usual_lease_and_then_frees_it() {
    let (db, initiative) = setup();
    let id = make(&db, "tk-quiet", &initiative, None).unwrap().id;
    db.with_conn(|c| {
        let claimed = claim(c, &id, &who("pr_codex"), CONFIGURED_TTL, false)?;
        assert_eq!(claimed.session.quiet_until, None);
        let lease = set_quiet(c, &claimed.session.id, 180)?;
        assert!(lease.quiet_until.is_some());

        silent_for(c, 175);
        let refused = claim(c, &id, &who("pr_gemini"), CONFIGURED_TTL, false);
        assert!(refused.unwrap_err().to_string().contains("pr_codex"));

        silent_for(c, 181);
        claim(c, &id, &who("pr_gemini"), CONFIGURED_TTL, false)?;
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_quiet_time_is_capped_and_never_shortens_a_lease() {
    let (db, initiative) = setup();
    let id = make(&db, "tk-quiet-cap", &initiative, None).unwrap().id;
    db.with_conn(|c| {
        let claimed = claim(c, &id, &who("pr_codex"), CONFIGURED_TTL, false)?;
        let lease = set_quiet(c, &claimed.session.id, 100_000)?;
        assert_eq!(lease.quiet_secs, Some(MAX_QUIET_MINUTES * 60));

        set_quiet(c, &claimed.session.id, 1)?;
        silent_for(c, 25);
        assert!(claim(c, &id, &who("pr_gemini"), CONFIGURED_TTL, false).is_err());
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_resumed_claim_keeps_its_quiet_time() {
    let (db, initiative) = setup();
    let id = make(&db, "tk-quiet-resume", &initiative, None).unwrap().id;
    db.with_conn(|c| {
        let claimed = claim(c, &id, &who("pr_codex"), CONFIGURED_TTL, false)?;
        set_quiet(c, &claimed.session.id, 60)?;
        silent_for(c, 61);
        let resumed = use_lease(c, &claimed.token, CONFIGURED_TTL)?;
        assert_ne!(resumed.id, claimed.session.id);
        assert_eq!(resumed.quiet_secs, Some(3600));
        Ok(())
    })
    .unwrap();
}
