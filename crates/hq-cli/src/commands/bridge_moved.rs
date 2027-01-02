//! Which phone holds HQ after a move, so the two never both run it
//! (`docs/plans/hub-follow-and-failover.md`, "The old hub comes back").
//!
//! A phone that becomes the HQ from its copy claims the next **term** (a number that only goes up,
//! kept by the voter in `hub_term`) and keeps its own pairings in the restored database
//! ([`take_over`]). Each phone that may show the other also offers its voter (`hub-lease`). The
//! phone that used to hold HQ asks now and then; when a phone it lets show HQ claims a newer term,
//! it tells its app `hub_moved`, and the app turns its HQ down and shows the other one. The app
//! then answers `hub_yield`, which records the term, so the owner can still turn HQ back on here by
//! hand without being turned down again.
//!
//! This is not the lease loop of `docs/HUB_LEASE.md`: nothing expires, and a phone that cannot
//! reach the other keeps running. It acts only on a newer claim it has actually heard.

use super::Control;
use anyhow::{Context, Result, anyhow, bail};
use hq_bridge::{Bridge, EndpointId, lease, open_service};
use hq_core::config::HqConfig;
use hq_db::{Database, bridge as peers, copy_hold, hub_term, moved};
use hq_lease::{Reply, Request, VoterState, wire};
use serde::Serialize;
use serde_json::json;
use std::{collections::BTreeSet, path::Path, sync::Weak, time::Duration};

/// The first ask after the bridge starts, then one every so often. Two phones that both run HQ
/// send every reminder twice, so a returning phone should find out quickly; asking more often
/// costs a dial of a phone that is usually fine.
const FIRST: Duration = Duration::from_secs(15);
const EVERY: Duration = Duration::from_secs(120);

/// The old hub and what a take-over does about it.
#[derive(Debug, Default)]
pub(crate) struct OldHub<'a> {
    pub id: Option<&'a str>,
    /// Let it keep a live copy of this HQ, as it let this device keep one of its own.
    pub keeps_copy: bool,
    /// The owner moved HQ and the old hub let go before it took the copy being restored, so
    /// nothing can have been disconnected after it.
    pub planned: bool,
}

/// What [`take_over`] did.
#[derive(Debug, Serialize)]
pub(crate) struct TookOver {
    pub term: u64,
    /// Whether the old hub may now show this HQ.
    pub old_hub_may_show: bool,
    /// Whether it may keep a live copy of this HQ.
    pub old_hub_keeps_copy: bool,
    /// Whether the folder privacy rules it sent with its live copy were added to this config.
    pub rules_carried: bool,
    /// Connections and agent keys that stay on hold until the owner turns them back on
    /// (`hq_db::copy_hold`).
    pub connections_held: usize,
    pub keys_held: usize,
}

fn state_of(db: &Database) -> Result<VoterState> {
    db.with_conn(hub_term::load)
}

fn record(db: &Database, term: u64, holder: &str) -> Result<()> {
    let state = VoterState {
        term,
        holder: Some(holder.to_string()),
        granted_at_ms: 0,
        expires_at_ms: 0,
    };
    db.with_conn(|c| hub_term::save(c, &state))
}

/// Finishes a take-over on the phone becoming the HQ. `db` is the hub's database as just restored,
/// not yet swapped in; `own` the database this phone is about to replace. Keeps this phone's own
/// pairings, lifts the holds the restore put on when the move was planned, claims the next term for
/// `me`, and, when `old.id` is named, adds the privacy rules it
/// sent beside its live copy to the config at `config_path`. A paired old hub is also let show
/// this HQ there, and with `old.keeps_copy` keep a live copy of it.
pub(crate) fn take_over(
    db: &Database,
    own: &Path,
    me: &str,
    old: OldHub<'_>,
    config_path: &Path,
) -> Result<TookOver> {
    moved::keep_this_devices_pairings(db, own)?;
    if old.planned {
        db.with_conn(copy_hold::release)?;
    }
    let held = db.with_conn(copy_hold::held)?;
    let own_db = Database::open(own).context("reading this phone's own database")?;
    let term = state_of(db)?.term.max(state_of(&own_db)?.term) + 1;
    record(db, term, me)?;
    let mut done = TookOver {
        term,
        old_hub_may_show: false,
        old_hub_keeps_copy: false,
        rules_carried: false,
        connections_held: held.connections,
        keys_held: held.agent_keys,
    };
    if let Some(id) = old.id {
        let id = id.trim().to_ascii_lowercase();
        if let Some(carried) = crate::commands::bridge_standby::carried_from(config_path, &id) {
            done.rules_carried = crate::commands::bridge_carried::apply(config_path, &carried)
                .context("adding the other phone's privacy rules")?;
        }
        if peers::is_paired(db, &id)? {
            super::follow::allow_in(config_path, &id)?;
            done.old_hub_may_show = true;
            if old.keeps_copy {
                super::follow::standby_allow_in(config_path, &id, true)?;
                done.old_hub_keeps_copy = true;
            }
        }
    }
    Ok(done)
}

/// The term `peer` says it leads, when that is newer than what this phone holds.
fn newer_claim(own: &VoterState, peer: &str, reply: &Reply) -> Option<u64> {
    match reply {
        Reply::State {
            term,
            holder: Some(holder),
            ..
        } if holder == peer && *term > own.term => Some(*term),
        _ => None,
    }
}

/// The phones this one lets show its HQ, that are paired: the only ones that can have taken it.
fn others(db: &Database, config_path: &Path) -> Vec<String> {
    let config = HqConfig::load_from_path(config_path).unwrap_or_default();
    config
        .bridge
        .followers()
        .unwrap_or_default()
        .into_iter()
        .filter(|id| peers::is_paired(db, id).unwrap_or(false))
        .collect()
}

/// Asks the phone `peer` which term it knows of, changing nothing there.
async fn peek(bridge: &Bridge, peer: &str) -> Result<Reply> {
    let ask = async {
        let conn = bridge.connect_service(peer).await?;
        let (send, recv) = open_service(&conn, lease::SERVICE).await?;
        Ok::<_, anyhow::Error>(wire::ask_stream(&Request::Peek, recv, send).await?)
    };
    tokio::time::timeout(Duration::from_secs(10), ask)
        .await
        .context("that phone did not answer in time")?
}

pub(super) async fn run(control: Weak<Control>) {
    let mut told: BTreeSet<(String, u64)> = BTreeSet::new();
    let mut pause = FIRST;
    loop {
        tokio::time::sleep(pause).await;
        pause = EVERY;
        let Some(c) = control.upgrade() else { return };
        for peer in others(c.bridge.db(), &c.provision.config) {
            let Ok(reply) = peek(&c.bridge, &peer).await else {
                continue;
            };
            let Ok(own) = state_of(c.bridge.db()) else {
                continue;
            };
            let Some(term) = newer_claim(&own, &peer, &reply) else {
                continue;
            };
            if told.insert((peer.clone(), term)) {
                c.emit(json!({"event": "hub_moved", "peer": peer, "term": term}))
                    .await;
            }
        }
    }
}

impl Control {
    /// The app turned this phone's HQ down because `peer` holds it at `term`: remember that.
    pub(super) async fn hub_yield(&self, peer: String, term: u64) {
        let result = (|| -> Result<()> {
            let peer: EndpointId = peer
                .trim()
                .parse()
                .map_err(|_| anyhow!("that is not a device id"))?;
            let peer = peer.to_string();
            if !peers::is_paired(self.bridge.db(), &peer)? {
                bail!("that device is not paired with this phone");
            }
            if term > state_of(self.bridge.db())?.term {
                record(self.bridge.db(), term, &peer)?;
            }
            Ok(())
        })();
        if let Err(e) = result {
            self.fail("hub_yield", format!("{e:#}")).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(term: u64) -> VoterState {
        VoterState {
            term,
            ..VoterState::default()
        }
    }

    fn says(term: u64, holder: &str) -> Reply {
        Reply::State {
            term,
            holder: Some(holder.into()),
            held_ms: 0,
        }
    }

    #[test]
    fn only_a_newer_claim_by_the_phone_itself_moves_hq() {
        assert_eq!(newer_claim(&state(0), "note", &says(1, "note")), Some(1));
        assert_eq!(newer_claim(&state(1), "note", &says(1, "note")), None);
        assert_eq!(newer_claim(&state(2), "note", &says(1, "note")), None);
        // A phone repeating what it was told about a third one is not a claim.
        assert_eq!(newer_claim(&state(0), "note", &says(5, "mac")), None);
        assert_eq!(newer_claim(&state(0), "note", &Reply::Released), None);
    }

    #[test]
    fn taking_over_keeps_pairings_claims_the_next_term_and_lets_the_old_hub_show() {
        let dir = tempfile::tempdir().unwrap();
        let (hub, me) = ("ab".repeat(32), "cd".repeat(32));
        let own_path = dir.path().join("own.db");
        let own = Database::open(&own_path).unwrap();
        peers::add_peer(&own, &hub, "A32", &[], &[]).unwrap();
        record(&own, 1, &hub).unwrap();
        drop(own);
        let restored = Database::open(&dir.path().join("restored.db")).unwrap();
        peers::add_peer(&restored, &me, "Note", &[], &[]).unwrap();
        record(&restored, 3, &hub).unwrap();
        let config = dir.path().join("config.yaml");
        // The live copy of that hub beside the config, with the rules it sent.
        let copy = dir.path().join("standby-copy");
        hq_backup::mirror::copy_of(&copy, &hub).unwrap();
        std::fs::write(
            copy.join("carried"),
            r#"{"egress_rules":["Finances = local"]}"#,
        )
        .unwrap();

        let old = OldHub {
            id: Some(&hub),
            keeps_copy: true,
            planned: false,
        };
        let done = take_over(&restored, &own_path, &me, old, &config).unwrap();
        assert_eq!(done.term, 4);
        assert!(done.old_hub_may_show && done.old_hub_keeps_copy && done.rules_carried);
        let now = state_of(&restored).unwrap();
        assert_eq!((now.term, now.holder.as_deref()), (4, Some(me.as_str())));
        let written = HqConfig::load_from_path(&config).unwrap();
        assert_eq!(written.bridge.followers().unwrap(), vec![hub.clone()]);
        assert_eq!(written.bridge.standbys().unwrap(), vec![hub]);
        assert_eq!(written.egress.rules, ["Finances = local"]);
        // The old hub, still at term 1, sees a newer claim by the new one.
        assert_eq!(newer_claim(&state(1), &me, &says(4, &me)), Some(4));
    }

    /// One connected app, made the way the consent page makes it.
    fn connect(db: &Database) {
        use hq_db::mcp_connector::{self as store, Approval, GrantScope, NewRequest, Pending};
        let (client_id, redirect_uri) = (
            "https://example.com/client.json",
            "https://example.com/callback",
        );
        db.with_conn(|c| {
            let now = 1_800_000_000;
            store::arm(c, now + 60)?;
            let request = NewRequest {
                client_id,
                client_name: "Invented client",
                redirect_uri,
                state: None,
                code_challenge: "challenge",
                resource: "https://hq.example.com/mcp",
                scope: "hq",
            };
            let Pending::Created(id) = store::create_request(c, &request, "binder", now)? else {
                panic!("the window is open");
            };
            let Approval::Issued { code, .. } =
                store::approve_request(c, &id, "binder", GrantScope::Full, "Invented", now)?
            else {
                panic!("approved");
            };
            let exchange = store::CodeExchange {
                code: &code,
                client_id,
                redirect_uri,
                challenge: "challenge",
                resource: None,
            };
            store::redeem_code(c, &exchange, now)?.expect("tokens");
            Ok(())
        })
        .unwrap();
    }

    #[test]
    fn a_planned_move_brings_connections_back_and_an_unplanned_one_leaves_them_held() {
        let dir = tempfile::tempdir().unwrap();
        let (hub, me) = ("ab".repeat(32), "cd".repeat(32));
        let own_path = dir.path().join("own.db");
        drop(Database::open(&own_path).unwrap());
        for (planned, still_held) in [(false, 1), (true, 0)] {
            let path = dir.path().join(format!("restored-{planned}.db"));
            let db = Database::open(&path).unwrap();
            connect(&db);
            db.with_conn(copy_hold::hold).unwrap();
            let old = OldHub {
                id: Some(&hub),
                keeps_copy: false,
                planned,
            };
            let config = dir.path().join("config.yaml");
            let done = take_over(&db, &own_path, &me, old, &config).unwrap();
            assert_eq!(done.connections_held, still_held, "planned: {planned}");
        }
    }
}
