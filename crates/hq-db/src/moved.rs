//! A vault that moved to a new phone (docs/plans/ux-run/mobile/wave-0/03-data-transfer.md rule 3):
//! the sign-ins, pairings and grants it holds belonged to the old phone, so the new one forgets them
//! before HQ first starts there. Notes, tasks and chats stay. Every step is safe to run again.

use anyhow::{Context, Result, bail};
use serde::Serialize;
use std::path::Path;

use crate::Database;

/// What a moved vault forgot.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct Forgotten {
    pub device_sign_ins: usize,
    pub paired_devices: usize,
    pub edge: bool,
    pub connector_grants: usize,
    pub push_subscriptions: usize,
}

/// Why the connector grants were revoked, as their audit records it.
const REVOKE_REASON: &str = "the vault moved to a new phone";

pub fn forget_old_phone(db: &Database, now: i64) -> Result<Forgotten> {
    let mut gone = Forgotten::default();
    for device in crate::web_auth::list(db, now)? {
        gone.device_sign_ins += usize::from(crate::web_auth::delete(db, &device.id)?);
    }
    for peer in crate::bridge::list(db, false)? {
        gone.paired_devices += usize::from(crate::bridge::revoke(db, &peer.id)?);
    }
    gone.edge = crate::bridge::edge_clear(db)?;
    gone.connector_grants =
        db.with_conn(|c| crate::mcp_connector::revoke_all(c, REVOKE_REASON, now))?;
    gone.push_subscriptions = crate::push_subscriptions::delete_all(db)?;
    Ok(gone)
}

/// The pairing tables: who this device has paired with, what that set up, its edge and the keys it
/// minted. Each names the device it sits on, so another device's rows are wrong here.
const PAIRING_COPY: &str = "
    DELETE FROM bridge_peers;
    INSERT INTO bridge_peers (id, label, relays, addrs, paired_at, last_seen_at, revoked_at)
        SELECT id, label, relays, addrs, paired_at, last_seen_at, revoked_at FROM own.bridge_peers;
    DELETE FROM bridge_setup;
    INSERT INTO bridge_setup (peer_id, peer_role, peer_name, local_port, peer_offers, peer_port,
            mcp_key, offered, created_at, updated_at, shared_model, shared_tools, shared_context,
            full_access)
        SELECT peer_id, peer_role, peer_name, local_port, peer_offers, peer_port,
            mcp_key, offered, created_at, updated_at, shared_model, shared_tools, shared_context,
            full_access
        FROM own.bridge_setup;
    DELETE FROM bridge_edge;
    INSERT INTO bridge_edge (slot, id, domain, hostname, relay, registered_at)
        SELECT slot, id, domain, hostname, relay, registered_at FROM own.bridge_edge;
    DELETE FROM bridge_device_keys;
    INSERT INTO bridge_device_keys (key_hash, peer_id, created_at, revoked_at)
        SELECT key_hash, peer_id, created_at, revoked_at FROM own.bridge_device_keys;
";

/// A standby taking HQ over restores the hub's database, whose pairing rows are the hub's: they
/// name the standby itself and not the old hub, so the two phones could no longer reach each
/// other. This puts the standby's own pairings, read from `own` (the database it is about to
/// replace), into the restored `db`. All or nothing.
pub fn keep_this_devices_pairings(db: &Database, own: &Path) -> Result<()> {
    if !own.is_file() {
        bail!("this device's own database is not at {}", own.display());
    }
    // Opened once on its own so its tables are at this build's shape.
    drop(Database::open(own)?);
    let own = own
        .to_str()
        .context("the database path is not valid text")?;
    db.with_conn(|c| {
        c.execute("ATTACH DATABASE ?1 AS own", [own])?;
        let copied = (|| -> Result<()> {
            let tx = crate::write_tx::immediate(c)?;
            tx.execute_batch(PAIRING_COPY)?;
            tx.commit()?;
            Ok(())
        })();
        c.execute_batch("DETACH DATABASE own")?;
        copied
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_take_over_keeps_the_standbys_own_pairings_and_not_the_hubs() {
        let dir = tempfile::tempdir().unwrap();
        let (hub, standby) = ("ab".repeat(32), "cd".repeat(32));
        let own_path = dir.path().join("own.db");
        let own = Database::open(&own_path).unwrap();
        crate::bridge::add_peer(&own, &hub, "A32", &[], &[]).unwrap();
        crate::bridge::edge_set(&own, &"ef".repeat(32), "example.com", "note", None).unwrap();
        drop(own);
        // The restored copy of the hub: it knows the standby, and has no row for itself.
        let restored = Database::open(&dir.path().join("restored.db")).unwrap();
        crate::bridge::add_peer(&restored, &standby, "Note", &[], &[]).unwrap();

        keep_this_devices_pairings(&restored, &own_path).unwrap();
        let ids: Vec<String> = crate::bridge::list(&restored, true)
            .unwrap()
            .into_iter()
            .map(|p| p.id)
            .collect();
        assert_eq!(ids, vec![hub]);
        assert_eq!(
            crate::bridge::edge_get(&restored)
                .unwrap()
                .unwrap()
                .hostname,
            "note"
        );
        assert!(keep_this_devices_pairings(&restored, &dir.path().join("none.db")).is_err());
    }

    #[test]
    fn a_moved_vault_forgets_the_old_phones_sign_ins_and_pairings_and_twice_is_harmless() {
        let db = Database::open_memory().unwrap();
        let now = chrono::Utc::now().timestamp();
        crate::web_auth::mint(&db, "Chrome on Windows", now, None).unwrap();
        crate::push_subscriptions::upsert(
            &db,
            "https://fcm.googleapis.com/fcm/send/x",
            "k",
            "a",
            None,
            None,
        )
        .unwrap();
        crate::bridge::add_peer(&db, &"ab".repeat(32), "Laptop", &[], &[]).unwrap();

        let gone = forget_old_phone(&db, now).unwrap();
        assert_eq!(gone.device_sign_ins, 1);
        assert_eq!(gone.push_subscriptions, 1);
        assert_eq!(gone.paired_devices, 1);
        assert!(crate::web_auth::list(&db, now).unwrap().is_empty());
        assert!(crate::bridge::list(&db, false).unwrap().is_empty());

        assert_eq!(forget_old_phone(&db, now).unwrap(), Forgotten::default());
    }
}
