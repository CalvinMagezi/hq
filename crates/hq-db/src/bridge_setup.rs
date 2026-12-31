//! What pairing set up with each peer (`hq/setup/1`, `docs/security/PAIRING.md` section 15), and
//! the hub's per-device MCP keys. A row is written only for a peer that is paired at that moment,
//! and `bridge::revoke` deletes it and revokes the keys in the same transaction, so every caller of
//! revoke undoes the setup without knowing about it.

use anyhow::Result;
use chrono::Utc;
use hq_core::config::{HqConfig, RemoteMcpServer};
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};

use crate::Database;

/// The peer is a hub (this side is a machine).
pub const ROLE_HUB: &str = "hub";
/// The peer is a machine (this side is a hub).
pub const ROLE_MACHINE: &str = "machine";
/// Recognizable prefix, so a leaked device key is easy to spot and scan for.
pub const DEVICE_KEY_PREFIX: &str = "hqd_";
/// Hex characters after the prefix.
pub const DEVICE_KEY_HEX: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Setup {
    pub peer_id: String,
    /// [`ROLE_HUB`] or [`ROLE_MACHINE`].
    pub peer_role: String,
    pub peer_name: String,
    pub local_port: u16,
    pub peer_offers: bool,
    pub peer_port: Option<u16>,
    pub mcp_key: Option<String>,
    pub offered: bool,
}

impl Setup {
    pub fn is_hub(&self) -> bool {
        self.peer_role == ROLE_HUB
    }
}

fn now() -> i64 {
    Utc::now().timestamp()
}

/// The sha256 of a device key, hex, as the hub stores it.
pub fn key_hash(secret: &str) -> String {
    Sha256::digest(secret.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A new per-device key: the prefix and 64 hex characters (256 random bits).
pub fn new_device_key() -> String {
    format!(
        "{DEVICE_KEY_PREFIX}{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

/// Whether `text` has the shape of a device key. Says nothing about whether it is live.
pub fn is_device_key(text: &str) -> bool {
    text.strip_prefix(DEVICE_KEY_PREFIX).is_some_and(|hex| {
        hex.len() == DEVICE_KEY_HEX && hex.bytes().all(|b| b.is_ascii_hexdigit())
    })
}

const COLUMNS: &str =
    "peer_id, peer_role, peer_name, local_port, peer_offers, peer_port, mcp_key, offered";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Setup> {
    Ok(Setup {
        peer_id: r.get(0)?,
        peer_role: r.get(1)?,
        peer_name: r.get(2)?,
        local_port: r.get(3)?,
        peer_offers: r.get(4)?,
        peer_port: r.get(5)?,
        mcp_key: r.get(6)?,
        offered: r.get(7)?,
    })
}

pub fn get(db: &Database, peer: &str) -> Result<Option<Setup>> {
    db.with_conn(|c| {
        Ok(c.query_row(
            &format!("SELECT {COLUMNS} FROM bridge_setup WHERE peer_id = ?1"),
            params![peer],
            row,
        )
        .optional()?)
    })
}

/// Every setup row of a peer that is still paired, oldest first.
pub fn list(db: &Database) -> Result<Vec<Setup>> {
    db.with_conn(list_in)
}

/// [`list`] on a connection, for a reader that opens the file read-only and never migrates it.
pub fn list_in(conn: &Connection) -> Result<Vec<Setup>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLUMNS} FROM bridge_setup s WHERE EXISTS \
         (SELECT 1 FROM bridge_peers p WHERE p.id = s.peer_id AND p.revoked_at IS NULL) \
         ORDER BY created_at ASC, peer_id ASC"
    ))?;
    let rows = stmt.query_map([], row)?.collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

/// Each paired computer HQ can run work on: its name, the forward to its gate, and when it was
/// last connected. The bridge notes a live connection every minute.
pub fn hosts_last_connected(conn: &Connection) -> Result<Vec<(String, u16, Option<i64>)>> {
    let mut stmt = conn.prepare(
        "SELECT s.peer_name, s.local_port, p.last_seen_at FROM bridge_setup s
           JOIN bridge_peers p ON p.id = s.peer_id
          WHERE p.revoked_at IS NULL AND s.peer_role = ?1 AND s.peer_offers = 1
          ORDER BY s.peer_name",
    )?;
    let rows = stmt
        .query_map([ROLE_MACHINE], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}

/// The path every machine reaches a hub's MCP endpoint at, through its forward.
pub const HUB_MCP_PATH: &str = "/mcp";

/// The hubs a machine was set up with, as remote MCP servers named after the hub. A hub whose key
/// the machine never got is skipped, since it could not be called.
pub fn hub_remotes(setups: &[Setup]) -> Vec<RemoteMcpServer> {
    setups
        .iter()
        .filter(|s| s.is_hub())
        .filter_map(|s| {
            Some(RemoteMcpServer {
                name: s.peer_name.clone(),
                url: format!("http://127.0.0.1:{}{HUB_MCP_PATH}", s.local_port),
                api_key: Some(s.mcp_key.clone()?),
                live_user_turn_only: true,
            })
        })
        .collect()
}

/// The remote MCP servers in force: `remote_mcp` from config plus the hubs pairing set up, with
/// the configured entry winning a name clash ([`HqConfig::remote_mcp_with`]). Every reader of
/// remote servers (tools, `hq mcp-serve --remote`, `task_peer`) calls this. A missing or older
/// database means no hubs, never an error.
pub fn resolve_remote_mcp(config: &HqConfig) -> Vec<RemoteMcpServer> {
    config.remote_mcp_with(hub_remotes(&setups_of(config)))
}

/// The setup rows of the instance `config` names, none when its database is missing or too old.
pub fn setups_of(config: &HqConfig) -> Vec<Setup> {
    Database::open_existing(&config.db_path())
        .and_then(|db| list(&db))
        .unwrap_or_default()
}

/// A model a machine lends its hub, as the machine said it (`hq/share/1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedModel {
    pub model: String,
    /// Whether the machine's server says the model takes tool calls; `None` when it did not say.
    pub tools: Option<bool>,
    pub context: Option<u64>,
}

/// Whether the owner gave this paired computer full access. `false` for a computer that was not
/// asked about, a hub, an unknown peer and a revoked one.
pub fn full_access(db: &Database, peer: &str) -> Result<bool> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT EXISTS(SELECT 1 FROM bridge_setup s JOIN bridge_peers p ON p.id = s.peer_id \
             WHERE s.peer_id = ?1 AND s.peer_role = ?2 AND s.full_access = 1 \
             AND p.revoked_at IS NULL)",
            params![peer, ROLE_MACHINE],
            |r| r.get(0),
        )?)
    })
}

/// Sets how much a paired computer's key opens. Taking full access away also drops a model the
/// computer was lending. Returns whether there is such a computer.
///
/// Only the owner's own screens may call this: no tool and no MCP method does
/// (`crates/hq-tools/tests/computer_access_stays_with_the_owner.rs`).
pub fn set_full_access(db: &Database, peer: &str, full: bool) -> Result<bool> {
    db.with_conn(|c| {
        let changed = c.execute(
            "UPDATE bridge_setup SET full_access = ?2, \
             shared_model = CASE WHEN ?2 THEN shared_model END, \
             shared_tools = CASE WHEN ?2 THEN shared_tools END, \
             shared_context = CASE WHEN ?2 THEN shared_context END, \
             updated_at = ?3 WHERE peer_id = ?1 AND peer_role = ?4 AND EXISTS \
             (SELECT 1 FROM bridge_peers p WHERE p.id = ?1 AND p.revoked_at IS NULL)",
            params![peer, full, now(), ROLE_MACHINE],
        )?;
        Ok(changed > 0)
    })
}

/// Sets or clears what `peer` shares. Only a machine pairing set up with this hub, and that the
/// owner gave full access, may share: a lent model reads every prompt and answers as HQ's own.
/// Returns whether a row was changed, `false` for any other peer.
pub fn set_shared(db: &Database, peer: &str, shared: Option<&SharedModel>) -> Result<bool> {
    db.with_conn(|c| {
        let changed = c.execute(
            "UPDATE bridge_setup SET shared_model = ?2, shared_tools = ?3, shared_context = ?4, \
             updated_at = ?5 WHERE peer_id = ?1 AND peer_role = ?6 AND (?2 IS NULL OR full_access = 1)",
            params![
                peer,
                shared.map(|s| s.model.clone()),
                shared.and_then(|s| s.tools),
                shared.and_then(|s| s.context).map(|n| n as i64),
                now(),
                ROLE_MACHINE,
            ],
        )?;
        Ok(changed > 0)
    })
}

/// Every machine sharing a model with this hub, with its setup row.
pub fn shared(db: &Database) -> Result<Vec<(Setup, SharedModel)>> {
    let models: Vec<(String, String, Option<bool>, Option<i64>)> = db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT peer_id, shared_model, shared_tools, shared_context FROM bridge_setup \
             WHERE peer_role = ?1 AND shared_model IS NOT NULL AND full_access = 1 \
             ORDER BY created_at, peer_id",
        )?;
        let rows = stmt.query_map(params![ROLE_MACHINE], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()
            .map_err(Into::into)
    })?;
    let setups = list(db)?;
    Ok(models
        .into_iter()
        .filter_map(|(peer, model, tools, context)| {
            let setup = setups.iter().find(|s| s.peer_id == peer)?.clone();
            let context = context.and_then(|n| u64::try_from(n).ok());
            Some((
                setup,
                SharedModel {
                    model,
                    tools,
                    context,
                },
            ))
        })
        .collect())
}

/// Records a setup, and on a hub the hash of a key minted for it, in one transaction. Nothing is
/// written unless the peer is paired now: a revoke that won the race leaves no row behind.
/// Returns whether it was written.
pub fn record(db: &Database, setup: &Setup, new_key: Option<&str>) -> Result<bool> {
    db.with_conn(|c| {
        let tx = crate::write_tx::immediate(c)?;
        let paired: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM bridge_peers WHERE id = ?1 AND revoked_at IS NULL)",
            params![setup.peer_id],
            |r| r.get(0),
        )?;
        if !paired {
            return Ok(false);
        }
        tx.execute(
            "INSERT INTO bridge_setup (peer_id, peer_role, peer_name, local_port, peer_offers, \
             peer_port, mcp_key, offered, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9) \
             ON CONFLICT(peer_id) DO UPDATE SET peer_role = excluded.peer_role, \
             peer_name = excluded.peer_name, local_port = excluded.local_port, \
             peer_offers = excluded.peer_offers, peer_port = excluded.peer_port, \
             mcp_key = excluded.mcp_key, offered = excluded.offered, \
             updated_at = excluded.updated_at",
            params![
                setup.peer_id,
                setup.peer_role,
                setup.peer_name,
                setup.local_port,
                setup.peer_offers,
                setup.peer_port,
                setup.mcp_key,
                setup.offered,
                now()
            ],
        )?;
        if let Some(key) = new_key {
            tx.execute(
                "INSERT INTO bridge_device_keys (key_hash, peer_id, created_at) VALUES (?1, ?2, ?3)",
                params![key_hash(key), setup.peer_id, now()],
            )?;
        }
        tx.commit()?;
        Ok(true)
    })
}

/// Whether the peer has a device key that is not revoked.
pub fn has_live_key(db: &Database, peer: &str) -> Result<bool> {
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT EXISTS(SELECT 1 FROM bridge_device_keys WHERE peer_id = ?1 AND revoked_at IS NULL)",
            params![peer],
            |r| r.get(0),
        )?)
    })
}

/// How many device keys were ever minted for the peer, revoked ones included.
pub fn keys_minted(db: &Database, peer: &str) -> Result<usize> {
    db.with_conn(|c| {
        let n: i64 = c.query_row(
            "SELECT COUNT(*) FROM bridge_device_keys WHERE peer_id = ?1",
            params![peer],
            |r| r.get(0),
        )?;
        Ok(n as usize)
    })
}

/// Whether `secret` is a live device key of a paired peer. Anything else, an error included, is
/// "no" to the caller that treats it so.
pub fn device_key_live(db: &Database, secret: &str) -> Result<bool> {
    Ok(device_key_peer(db, secret)?.is_some())
}

/// The paired peer a live device key belongs to, so a call can be told apart by device.
pub fn device_key_peer(db: &Database, secret: &str) -> Result<Option<String>> {
    if !is_device_key(secret) {
        return Ok(None);
    }
    db.with_conn(|c| {
        Ok(c.query_row(
            "SELECT k.peer_id FROM bridge_device_keys k JOIN bridge_peers p \
             ON p.id = k.peer_id WHERE k.key_hash = ?1 AND k.revoked_at IS NULL \
             AND p.revoked_at IS NULL",
            params![key_hash(secret)],
            |r| r.get(0),
        )
        .optional()?)
    })
}

/// Revokes the peer's keys and deletes its setup row. `bridge::revoke` calls it in its transaction,
/// and so does `bridge::add_peer`: a new pairing starts setup over, with a new key.
pub(crate) fn forget(conn: &Connection, peer: &str) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE bridge_device_keys SET revoked_at = ?2 WHERE peer_id = ?1 AND revoked_at IS NULL",
        params![peer, now()],
    )?;
    conn.execute("DELETE FROM bridge_setup WHERE peer_id = ?1", params![peer])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge as peers;

    const PEER: &str = "aa11";

    fn machine_row() -> Setup {
        Setup {
            peer_id: PEER.into(),
            peer_role: ROLE_MACHINE.into(),
            peer_name: "laptop".into(),
            local_port: 47_401,
            peer_offers: true,
            peer_port: Some(47_402),
            mcp_key: None,
            offered: false,
        }
    }

    #[test]
    fn device_keys_have_a_fixed_shape() {
        let key = new_device_key();
        assert!(is_device_key(&key), "{key}");
        assert_ne!(key, new_device_key());
        for bad in ["", "hqd_", "hqs_00", &format!("hqd_{}", "z".repeat(64))] {
            assert!(!is_device_key(bad), "{bad}");
        }
    }

    #[test]
    fn only_a_machine_row_lends_a_model_and_a_revoke_takes_it() {
        let db = Database::open_memory().unwrap();
        let qwen = SharedModel {
            model: "qwen3:8b".into(),
            tools: Some(false),
            context: Some(32_768),
        };
        assert!(
            !set_shared(&db, PEER, Some(&qwen)).unwrap(),
            "no row, nothing lent"
        );
        peers::add_peer(&db, PEER, "laptop", &[], &[]).unwrap();
        let mut hub = machine_row();
        hub.peer_role = ROLE_HUB.into();
        assert!(record(&db, &hub, None).unwrap());
        assert!(
            !set_shared(&db, PEER, Some(&qwen)).unwrap(),
            "a hub does not lend to its hub"
        );
        assert!(
            !set_full_access(&db, PEER, true).unwrap(),
            "nor gets access"
        );
        assert!(record(&db, &machine_row(), None).unwrap());
        assert!(
            !set_shared(&db, PEER, Some(&qwen)).unwrap(),
            "a limited computer does not become HQ's model"
        );
        assert!(set_full_access(&db, PEER, true).unwrap());
        assert!(set_shared(&db, PEER, Some(&qwen)).unwrap());
        assert_eq!(shared(&db).unwrap(), vec![(machine_row(), qwen.clone())]);
        // Taking access away drops the model at once, and giving it back does not restore it.
        assert!(set_full_access(&db, PEER, false).unwrap());
        assert!(shared(&db).unwrap().is_empty());
        assert!(set_full_access(&db, PEER, true).unwrap());
        assert!(shared(&db).unwrap().is_empty());
        assert!(set_shared(&db, PEER, Some(&qwen)).unwrap());
        assert!(record(&db, &machine_row(), None).unwrap());
        assert_eq!(
            shared(&db).unwrap().len(),
            1,
            "setup again keeps what is lent"
        );
        assert!(set_shared(&db, PEER, None).unwrap());
        assert!(shared(&db).unwrap().is_empty());
        set_shared(&db, PEER, Some(&qwen)).unwrap();
        peers::revoke(&db, PEER).unwrap();
        assert!(
            shared(&db).unwrap().is_empty(),
            "a revoke removes the row and the model"
        );
    }

    #[test]
    fn a_paired_computer_says_when_it_was_last_connected() {
        let db = Database::open_memory().unwrap();
        peers::add_peer(&db, PEER, "laptop", &[], &[]).unwrap();
        assert!(record(&db, &machine_row(), None).unwrap());
        let seen = |db: &Database| db.with_conn(hosts_last_connected).unwrap();
        assert_eq!(seen(&db), vec![("laptop".to_string(), 47_401, None)]);
        peers::touch(&db, PEER).unwrap();
        assert!(seen(&db)[0].2.is_some());
        peers::revoke(&db, PEER).unwrap();
        assert!(seen(&db).is_empty());
    }

    #[test]
    fn full_access_is_given_one_computer_at_a_time_and_ends_with_the_pairing() {
        let db = Database::open_memory().unwrap();
        assert!(
            !set_full_access(&db, PEER, true).unwrap(),
            "nobody to give it"
        );
        peers::add_peer(&db, PEER, "laptop", &[], &[]).unwrap();
        assert!(record(&db, &machine_row(), None).unwrap());
        assert!(!full_access(&db, PEER).unwrap(), "a new pairing is limited");
        assert!(set_full_access(&db, PEER, true).unwrap());
        assert!(full_access(&db, PEER).unwrap());
        assert!(record(&db, &machine_row(), None).unwrap());
        assert!(full_access(&db, PEER).unwrap(), "setup again keeps it");
        peers::add_peer(&db, PEER, "laptop", &[], &[]).unwrap();
        assert!(record(&db, &machine_row(), None).unwrap());
        assert!(
            !full_access(&db, PEER).unwrap(),
            "pairing again starts over"
        );
        set_full_access(&db, PEER, true).unwrap();
        peers::revoke(&db, PEER).unwrap();
        assert!(!full_access(&db, PEER).unwrap());
    }

    #[test]
    fn a_setup_is_recorded_only_for_a_paired_peer() {
        let db = Database::open_memory().unwrap();
        assert!(!record(&db, &machine_row(), Some(&new_device_key())).unwrap());
        assert_eq!(get(&db, PEER).unwrap(), None);
        assert_eq!(keys_minted(&db, PEER).unwrap(), 0);
        peers::add_peer(&db, PEER, "laptop", &[], &[]).unwrap();
        assert!(record(&db, &machine_row(), None).unwrap());
        assert_eq!(list(&db).unwrap(), vec![machine_row()]);
    }

    #[test]
    fn revoking_the_peer_revokes_its_key_and_deletes_its_setup() {
        let db = Database::open_memory().unwrap();
        peers::add_peer(&db, PEER, "laptop", &[], &[]).unwrap();
        let key = new_device_key();
        assert!(record(&db, &machine_row(), Some(&key)).unwrap());
        assert!(device_key_live(&db, &key).unwrap());
        assert!(has_live_key(&db, PEER).unwrap());
        assert!(!device_key_live(&db, &new_device_key()).unwrap());

        assert!(peers::revoke(&db, PEER).unwrap());
        assert!(!device_key_live(&db, &key).unwrap());
        assert!(!has_live_key(&db, PEER).unwrap());
        assert_eq!(get(&db, PEER).unwrap(), None);
        assert_eq!(keys_minted(&db, PEER).unwrap(), 1, "the history stays");

        // Pairing again brings the peer back, not its old key.
        peers::add_peer(&db, PEER, "laptop", &[], &[]).unwrap();
        assert!(!device_key_live(&db, &key).unwrap());
    }

    /// One side revoked and paired again while the other kept its row: the new pairing must not
    /// leave the old key live, or the hub would answer the new setup with no key.
    #[test]
    fn pairing_an_active_peer_again_starts_its_setup_over() {
        let db = Database::open_memory().unwrap();
        peers::add_peer(&db, PEER, "laptop", &[], &[]).unwrap();
        let key = new_device_key();
        assert!(record(&db, &machine_row(), Some(&key)).unwrap());
        peers::add_peer(&db, PEER, "laptop", &[], &[]).unwrap();
        assert_eq!(get(&db, PEER).unwrap(), None);
        assert!(!has_live_key(&db, PEER).unwrap());
        assert!(peers::is_paired(&db, PEER).unwrap(), "still paired");
    }

    fn hub_row(key: Option<&str>) -> Setup {
        Setup {
            peer_role: ROLE_HUB.into(),
            peer_name: "phone".into(),
            local_port: 47_410,
            mcp_key: key.map(str::to_string),
            ..machine_row()
        }
    }

    #[test]
    fn a_hub_setup_becomes_a_remote_named_after_the_hub() {
        let key = new_device_key();
        let remotes = hub_remotes(&[machine_row(), hub_row(Some(&key))]);
        assert_eq!(remotes.len(), 1);
        assert_eq!(remotes[0].name, "phone");
        assert_eq!(remotes[0].url, "http://127.0.0.1:47410/mcp");
        assert_eq!(remotes[0].api_key.as_deref(), Some(key.as_str()));
        assert!(hub_remotes(&[hub_row(None)]).is_empty());
    }

    #[test]
    fn the_resolver_reads_the_vault_database_and_config_wins() {
        let dir = tempfile::tempdir().unwrap();
        let mut config = HqConfig {
            vault_path: dir.path().to_path_buf(),
            ..HqConfig::default()
        };
        assert!(resolve_remote_mcp(&config).is_empty(), "no database yet");
        let db = Database::open(&config.db_path()).unwrap();
        peers::add_peer(&db, PEER, "phone", &[], &[]).unwrap();
        assert!(record(&db, &hub_row(Some(&new_device_key())), None).unwrap());
        assert_eq!(
            resolve_remote_mcp(&config)[0].url,
            "http://127.0.0.1:47410/mcp"
        );
        config.remote_mcp.push(RemoteMcpServer {
            name: "phone".into(),
            url: "https://example.com/mcp".into(),
            api_key: None,
            live_user_turn_only: true,
        });
        let all = resolve_remote_mcp(&config);
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].url, "https://example.com/mcp");
    }
}
