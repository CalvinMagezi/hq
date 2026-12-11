//! Gives an agent the owner runs by hand in a desktop app pane a registry row and an identity.
//!
//! The desktop app's terminals live in a host of their own (`hq_host::desk_term`). Once per
//! supervisor tick the daemon reads that host's agent list through the same `desktop.term` bridge
//! `host_agents` uses, and [`reconcile`] makes sure every pane with a detected agent has exactly one
//! running row (`ORIGIN_DESKTOP`) and a session secret the pane can fetch with its own pane token
//! (`agent.session_credentials`). HQ never launches, drives or alerts about these rows: every loop
//! that walks running rows reads through `hq_db`'s listings, which leave them out. The pane still
//! holds only what it held before (`HQ_HOST_TOKEN`); the secret is delivered into the terminals
//! host's own run directory, which serves it to that pane's token and no other.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use anyhow::Result;
use hq_core::config::NATIVE_HOST;
use hq_db::Database;
use hq_db::harness_sessions_registry::{self as registry, Adopted};

use crate::agent_host::{self, AgentInfo, DESK_SUFFIX};

/// The host name desktop rows are stored under: the desktop terminals of this computer. It
/// resolves through `agent_host::host`, so a message to a desktop row can reach its pane later.
pub fn desk_host_name() -> String {
    format!("{NATIVE_HOST}{DESK_SUFFIX}")
}

/// Sweeps in a row a pane may be missing from the list, or show no agent, before its row is
/// settled. One slow or half-read reply must not end a live agent's row.
pub const MISSES_BEFORE_SETTLE: u8 = 2;
/// Sweeps in a row the terminals host may not answer before its rows are settled: the app is
/// closed or gone, and nothing else would ever end them.
pub const UNREACHABLE_BEFORE_SETTLE: u8 = 30;

/// Where a pane's credentials go. The real one writes the terminals host's run directory.
pub trait Delivery {
    /// Whether `put` can store anything at all. Without HQ's MCP address it cannot, and minting a
    /// secret that nobody can receive would only make a new one every tick.
    fn can_deliver(&self) -> bool;
    fn present(&self, pane: &str) -> bool;
    fn put(&self, pane: &str, token: &str);
    fn remove(&self, pane: &str);
}

/// Writes `<terminals dir>/mcp/<pane>.json` (0600), the file the host serves to that pane's token.
pub struct RunDirDelivery {
    pub dir: PathBuf,
    /// HQ's MCP address as the pane reaches it; without one no credentials are written and the
    /// row alone is made.
    pub url: Option<String>,
}

// The host's run-directory helpers are unix-only; elsewhere a pane gets a row but no secret.
#[cfg(unix)]
impl Delivery for RunDirDelivery {
    fn can_deliver(&self) -> bool {
        self.url.is_some()
    }
    fn present(&self, pane: &str) -> bool {
        hq_host::claude_mcp_config_path(&self.dir, pane).is_some()
    }
    fn put(&self, pane: &str, token: &str) {
        let Some(url) = &self.url else { return };
        if let Err(e) = hq_host::write_mcp_config(&self.dir, pane, "claude", url, token) {
            tracing::warn!(pane, error = %e, "desktop-adopt: could not store a pane's identity");
        }
    }
    fn remove(&self, pane: &str) {
        if let Some(path) = hq_host::claude_mcp_config_path(&self.dir, pane) {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[cfg(not(unix))]
impl Delivery for RunDirDelivery {
    fn can_deliver(&self) -> bool {
        false
    }
    fn present(&self, _pane: &str) -> bool {
        false
    }
    fn put(&self, _pane: &str, _token: &str) {}
    fn remove(&self, _pane: &str) {}
}

/// How many sweeps in a row each row (or the host, under `""`) has been missing.
#[derive(Default)]
pub struct Misses(HashMap<String, u8>);

impl Misses {
    fn bump(&mut self, key: &str) -> u8 {
        let n = self.0.entry(key.to_string()).or_insert(0);
        *n = n.saturating_add(1);
        *n
    }
    fn clear(&mut self, key: &str) {
        self.0.remove(key);
    }
}

/// What one sweep did, for logging and tests.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub created: Vec<String>,
    pub settled: Vec<String>,
}

/// One sweep over what the terminals host listed. `listed` is `Err` when the host could not be
/// asked, which settles nothing (until it has been silent for [`UNREACHABLE_BEFORE_SETTLE`] sweeps).
pub fn reconcile(
    db: &Database,
    host: &str,
    listed: std::result::Result<&[AgentInfo], &str>,
    delivery: &dyn Delivery,
    misses: &mut Misses,
) -> Result<Report> {
    let mut report = Report::default();
    let panes = match listed {
        Ok(panes) => {
            misses.clear("");
            panes
        }
        Err(_) => {
            if misses.bump("") >= UNREACHABLE_BEFORE_SETTLE {
                for row in db.with_conn(|c| registry::running_desktop(c, host))? {
                    settle(db, &row.id, &row.agent_name, delivery, misses, &mut report)?;
                }
            }
            return Ok(report);
        }
    };
    // Panes that show an agent now, by name.
    let mut present: HashMap<&str, &str> = HashMap::new();
    for pane in panes {
        let (Some(name), false) = (pane.name.as_deref(), pane.exited) else {
            continue;
        };
        if pane.kind.is_empty() {
            continue;
        }
        present.insert(name, pane.kind.as_str());
        let (host_s, name_s, kind, cwd) = (
            host.to_string(),
            name.to_string(),
            pane.kind.clone(),
            pane.cwd.clone(),
        );
        let adopted = db.with_conn(move |c| registry::adopt(c, &host_s, &name_s, &kind, &cwd))?;
        match adopted {
            Adopted::Created(id) => {
                misses.clear(&id);
                give_identity(db, &id, name, delivery)?;
                report.created.push(id);
            }
            Adopted::Replaced { old, new } => {
                forget_secret(db, &old)?;
                misses.clear(&old);
                give_identity(db, &new, name, delivery)?;
                report.settled.push(old);
                report.created.push(new);
            }
            Adopted::Existing(id) => {
                misses.clear(&id);
                if !delivery.present(name) {
                    give_identity(db, &id, name, delivery)?;
                }
            }
            Adopted::Launched => {}
        }
    }
    // Rows whose pane is gone, exited or shows no agent: settled once it has stayed that way.
    for row in db.with_conn(|c| registry::running_desktop(c, host))? {
        let gone_for_good = panes
            .iter()
            .any(|p| p.name.as_deref() == Some(row.agent_name.as_str()) && p.exited);
        let still_there = present.get(row.agent_name.as_str()) == Some(&row.harness.as_str());
        if still_there {
            continue;
        }
        if gone_for_good || misses.bump(&row.id) >= MISSES_BEFORE_SETTLE {
            settle(db, &row.id, &row.agent_name, delivery, misses, &mut report)?;
        }
    }
    Ok(report)
}

fn give_identity(db: &Database, id: &str, pane: &str, delivery: &dyn Delivery) -> Result<()> {
    if !delivery.can_deliver() {
        static SAID: std::sync::Once = std::sync::Once::new();
        SAID.call_once(|| {
            tracing::debug!(
                "desktop-adopt: no MCP address is configured, so panes get rows but no identity"
            );
        });
        return Ok(());
    }
    let sid = id.to_string();
    let token = db.with_conn(move |c| hq_db::session_tokens::mint(c, &sid))?;
    delivery.put(pane, &token);
    Ok(())
}

fn forget_secret(db: &Database, id: &str) -> Result<()> {
    let sid = id.to_string();
    db.with_conn(move |c| hq_db::session_tokens::revoke(c, &sid))
}

fn settle(
    db: &Database,
    id: &str,
    pane: &str,
    delivery: &dyn Delivery,
    misses: &mut Misses,
    report: &mut Report,
) -> Result<()> {
    let sid = id.to_string();
    if db.with_conn(move |c| registry::settle_desktop(c, &sid))? {
        report.settled.push(id.to_string());
    }
    forget_secret(db, id)?;
    delivery.remove(pane);
    misses.clear(id);
    Ok(())
}

static MISSES: Mutex<Option<Misses>> = Mutex::new(None);

/// One sweep against the real terminals host. Blocking: run it on the blocking pool. Does nothing
/// when no terminals host runs, which is the normal state of a machine without the desktop app.
pub fn sweep(db: &Arc<Database>) -> Result<Report> {
    let host = agent_host::host(Some(&desk_host_name()))?;
    let listed = host.agents().map_err(|e| e.to_string());
    let cfg = super::agent_host_config();
    let url = agent_host::bridge_hosts::mcp_url_in(db, &cfg, NATIVE_HOST).or(cfg.agent_mcp_url);
    let delivery = RunDirDelivery {
        dir: hq_core::config::desktop_terminals_dir(),
        url,
    };
    let mut guard = MISSES.lock().unwrap_or_else(|e| e.into_inner());
    let misses = guard.get_or_insert_with(Misses::default);
    reconcile(
        db,
        &desk_host_name(),
        listed.as_deref().map_err(String::as_str),
        &delivery,
        misses,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_host::AgentStatus;
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    const HOST: &str = "native:desk";

    #[derive(Default)]
    struct Fake(RefCell<BTreeMap<String, String>>);

    impl Delivery for Fake {
        fn can_deliver(&self) -> bool {
            true
        }
        fn present(&self, pane: &str) -> bool {
            self.0.borrow().contains_key(pane)
        }
        fn put(&self, pane: &str, token: &str) {
            self.0.borrow_mut().insert(pane.into(), token.into());
        }
        fn remove(&self, pane: &str) {
            self.0.borrow_mut().remove(pane);
        }
    }

    fn pane(name: &str, kind: &str, exited: bool) -> AgentInfo {
        AgentInfo {
            name: Some(name.into()),
            kind: kind.into(),
            status: AgentStatus::Idle,
            pane_id: name.into(),
            workspace_id: name.into(),
            cwd: "/work/example-app".into(),
            title: None,
            state_change_seq: 0,
            launch_pending: false,
            agent_session_id: None,
            exited,
            exit_code: None,
            rule: None,
            pending: None,
            pending_seq: None,
            acp: None,
        }
    }

    fn sweep_with(db: &Database, panes: &[AgentInfo], fake: &Fake, misses: &mut Misses) -> Report {
        reconcile(db, HOST, Ok(panes), fake, misses).unwrap()
    }

    fn running_desktop(db: &Database) -> Vec<registry::HarnessSessionRow> {
        db.with_conn(|c| registry::running_desktop(c, HOST))
            .unwrap()
    }

    #[test]
    fn a_pane_with_an_agent_gets_one_row_and_a_secret_and_a_second_sweep_adds_nothing() {
        let db = Database::open_memory().unwrap();
        let (fake, mut misses) = (Fake::default(), Misses::default());
        let panes = [pane("t1", "claude", false), pane("t2", "", false)];
        let first = sweep_with(&db, &panes, &fake, &mut misses);
        assert_eq!(first.created.len(), 1, "a plain shell gets no row");
        let again = sweep_with(&db, &panes, &fake, &mut misses);
        assert_eq!(again, Report::default());
        let rows = running_desktop(&db);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].agent_name, "t1");
        // The secret in the pane's file resolves to this row, and only this row.
        let token = fake.0.borrow().get("t1").cloned().unwrap();
        let who = db
            .with_conn(|c| hq_db::session_tokens::session_for_token(c, &token))
            .unwrap();
        assert_eq!(who.as_deref(), Some(rows[0].id.as_str()));
    }

    struct NoAddress;

    impl Delivery for NoAddress {
        fn can_deliver(&self) -> bool {
            false
        }
        fn present(&self, _: &str) -> bool {
            false
        }
        fn put(&self, _: &str, _: &str) {}
        fn remove(&self, _: &str) {}
    }

    #[test]
    fn with_no_mcp_address_a_pane_gets_a_row_and_no_secret_minted_on_any_tick() {
        let db = Database::open_memory().unwrap();
        let mut misses = Misses::default();
        let panes = [pane("t1", "claude", false)];
        for _ in 0..3 {
            reconcile(&db, HOST, Ok(&panes), &NoAddress, &mut misses).unwrap();
        }
        let id = running_desktop(&db)[0].id.clone();
        let standing = db
            .with_conn(|c| hq_db::session_tokens::standing(c, &id))
            .unwrap();
        assert!(standing.is_none(), "no secret was minted");
        assert_eq!(running_desktop(&db).len(), 1);
    }

    #[test]
    fn a_desktop_row_cannot_be_stopped_typed_into_resumed_or_steered() {
        use super::super::{answer::Answerer, control};
        let db = Arc::new(Database::open_memory().unwrap());
        sweep_with(
            &db,
            &[pane("t1", "claude", false)],
            &Fake::default(),
            &mut Misses::default(),
        );
        let id = running_desktop(&db)[0].id.clone();
        let refused = |r: anyhow::Result<serde_json::Value>, what: &str| {
            let e = r.expect_err(what).to_string();
            // The refusal comes before any host is looked up (a test never reaches a real one).
            assert!(
                e.contains("does not control agents the owner runs by hand"),
                "{what}: {e}"
            );
        };
        refused(control::stop(&db, &id), "stop");
        refused(control::send(&db, &id, "hi", None, Answerer::Owner), "send");
        refused(
            control::send_keys(&db, &id, &["Enter".into()], None, Answerer::Owner),
            "send_keys",
        );
        refused(
            control::set_goal(
                &db,
                &id,
                super::super::GoalText {
                    goal: Some("g"),
                    done_criteria: None,
                },
                "owner",
            ),
            "set_goal",
        );
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        refused(rt.block_on(control::resume(&db, &id, None)), "resume");
        refused(
            control::link_with(&db, &id, "t-1", None, false, None),
            "link",
        );
        assert_eq!(running_desktop(&db).len(), 1, "nothing was ended");
    }

    #[test]
    fn a_daemon_restart_finds_the_rows_already_there() {
        let db = Database::open_memory().unwrap();
        let fake = Fake::default();
        let panes = [pane("t1", "claude", false)];
        sweep_with(&db, &panes, &fake, &mut Misses::default());
        // A fresh Misses is a restarted daemon.
        let after = sweep_with(&db, &panes, &fake, &mut Misses::default());
        assert_eq!(after, Report::default());
        assert_eq!(running_desktop(&db).len(), 1);
    }

    #[test]
    fn a_kind_change_ends_the_old_secret_and_row_and_makes_new_ones() {
        let db = Database::open_memory().unwrap();
        let (fake, mut misses) = (Fake::default(), Misses::default());
        sweep_with(&db, &[pane("t1", "claude", false)], &fake, &mut misses);
        let old_token = fake.0.borrow().get("t1").cloned().unwrap();
        let swapped = sweep_with(&db, &[pane("t1", "codex", false)], &fake, &mut misses);
        assert_eq!((swapped.created.len(), swapped.settled.len()), (1, 1));
        let rows = running_desktop(&db);
        assert_eq!((rows.len(), rows[0].harness.as_str()), (1, "codex"));
        let stale = db
            .with_conn(|c| hq_db::session_tokens::session_for_token(c, &old_token))
            .unwrap();
        assert_eq!(stale, None, "the old agent's secret stopped working");
    }

    #[test]
    fn a_pane_gone_from_the_list_is_settled_on_the_second_miss_not_the_first() {
        let db = Database::open_memory().unwrap();
        let (fake, mut misses) = (Fake::default(), Misses::default());
        sweep_with(&db, &[pane("t1", "claude", false)], &fake, &mut misses);
        let first = sweep_with(&db, &[], &fake, &mut misses);
        assert!(first.settled.is_empty());
        assert_eq!(running_desktop(&db).len(), 1);
        // It came back: the count starts over.
        sweep_with(&db, &[pane("t1", "claude", false)], &fake, &mut misses);
        sweep_with(&db, &[], &fake, &mut misses);
        assert_eq!(running_desktop(&db).len(), 1);
        let second = sweep_with(&db, &[], &fake, &mut misses);
        assert_eq!(second.settled.len(), 1);
        assert!(running_desktop(&db).is_empty());
        assert!(!fake.present("t1"), "its credentials went with it");
    }

    #[test]
    fn an_exited_pane_is_settled_at_once() {
        let db = Database::open_memory().unwrap();
        let (fake, mut misses) = (Fake::default(), Misses::default());
        sweep_with(&db, &[pane("t1", "claude", false)], &fake, &mut misses);
        let done = sweep_with(&db, &[pane("t1", "claude", true)], &fake, &mut misses);
        assert_eq!(done.settled.len(), 1);
    }

    #[test]
    fn an_unreachable_host_settles_nothing_until_it_has_been_gone_a_long_while() {
        let db = Database::open_memory().unwrap();
        let (fake, mut misses) = (Fake::default(), Misses::default());
        sweep_with(&db, &[pane("t1", "claude", false)], &fake, &mut misses);
        for _ in 0..UNREACHABLE_BEFORE_SETTLE - 1 {
            let r = reconcile(&db, HOST, Err("no route"), &fake, &mut misses).unwrap();
            assert!(r.settled.is_empty());
        }
        assert_eq!(running_desktop(&db).len(), 1);
        let last = reconcile(&db, HOST, Err("no route"), &fake, &mut misses).unwrap();
        assert_eq!(last.settled.len(), 1);
    }

    #[test]
    fn a_placement_hq_launched_is_left_alone() {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            registry::insert(
                c,
                &registry::NewSession {
                    id: "hs-worker",
                    harness: "claude",
                    label: "w",
                    cwd: "/tmp",
                    mission_id: None,
                    placement: registry::Placement {
                        host: HOST,
                        agent_name: "t1",
                        workspace_id: "t1",
                        pane_id: "t1",
                    },
                    purpose: None,
                },
            )
        })
        .unwrap();
        let (fake, mut misses) = (Fake::default(), Misses::default());
        let r = sweep_with(&db, &[pane("t1", "claude", false)], &fake, &mut misses);
        assert_eq!(r, Report::default());
        assert!(!fake.present("t1"));
    }

    #[test]
    fn a_desktop_row_is_not_in_the_default_list_and_is_in_the_asked_for_one() {
        let db = Arc::new(Database::open_memory().unwrap());
        sweep_with(
            &db,
            &[pane("t1", "claude", false)],
            &Fake::default(),
            &mut Misses::default(),
        );
        let id = running_desktop(&db)[0].id.clone();
        assert!(!id.is_empty());
        let default_view = super::super::list(&db, None).unwrap();
        assert!(default_view["sessions"].as_array().unwrap().is_empty());
        let asked = super::super::list_including(&db, None, false, true, &|_| true).unwrap();
        assert_eq!(asked["sessions"].as_array().unwrap().len(), 1);
    }
}
