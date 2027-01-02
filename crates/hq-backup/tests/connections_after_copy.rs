//! A hub that takes over from a copy cannot know what the owner did to a connection after the
//! copy was taken. These drive the two ways a copy becomes a vault, the live standby copy and a
//! backup, with a connection disconnected after the copy, and check it does not come back.

use std::path::Path;

use hq_backup::mirror::{self, Outcome, Source, Standby};
use hq_backup::{Argon2Cost, BackupOptions, DB_RELATIVE, RestoreOptions, Secret, create, restore};
use hq_db::Database;
use hq_db::mcp_connector::{self as store, GrantScope, Refresh, TokenPair};
use hq_db::principals::{self, Standing};

const NOW: i64 = 1_000_000;
const CLIENT: &str = "https://example.com/client.json";
const RESOURCE: &str = "https://hq.example.com/mcp";
const PASSPHRASE: &str = "correct horse battery staple";

/// Connects a client the way the consent page does, and returns its tokens.
fn connect(db: &Database, client: &str) -> TokenPair {
    db.with_conn(|c| {
        store::arm(c, NOW + 600)?;
        let request = store::NewRequest {
            client_id: client,
            client_name: "Invented client",
            redirect_uri: "https://example.com/callback",
            state: None,
            code_challenge: "challenge",
            resource: RESOURCE,
            scope: "hq",
        };
        let store::Pending::Created(id) = store::create_request(c, &request, "binder", NOW)? else {
            panic!("the window is open");
        };
        let store::Approval::Issued { code, .. } =
            store::approve_request(c, &id, "binder", GrantScope::Full, "Invented", NOW)?
        else {
            panic!("approved");
        };
        let exchange = store::CodeExchange {
            code: &code,
            client_id: client,
            redirect_uri: "https://example.com/callback",
            challenge: "challenge",
            resource: Some(RESOURCE),
        };
        Ok(store::redeem_code(c, &exchange, NOW)?.expect("tokens"))
    })
    .unwrap()
}

/// A hub with one connected client and one agent key.
struct Hub {
    dir: tempfile::TempDir,
    db: Database,
    pair: TokenPair,
    key: String,
}

fn hub() -> Hub {
    let dir = tempfile::tempdir().unwrap();
    let vault = dir.path().join("vault");
    std::fs::create_dir_all(vault.join("Notebooks")).unwrap();
    let db = Database::open(&vault.join(DB_RELATIVE)).unwrap();
    let pair = connect(&db, CLIENT);
    let key = db
        .with_conn(|c| principals::create(c, "invented-agent", "local", "cli-local", "read"))
        .unwrap()
        .key;
    Hub { dir, db, pair, key }
}

impl Hub {
    /// What the owner does after the copy was taken.
    fn disconnect_everything(&self) {
        self.db
            .with_conn(|c| {
                store::revoke_grant(c, &self.pair.grant_id, "revoked by the owner", NOW + 60)?;
                principals::revoke(c, "pr_invented-agent")
            })
            .unwrap();
    }
}

fn live_copy(hub: &Hub) -> std::path::PathBuf {
    let vault = hub.dir.path().join("vault");
    let mut source = Source::new(&vault, &vault.join(DB_RELATIVE));
    let copy = hub.dir.path().join("standby-copy");
    let mut standby = Standby::open(&copy).unwrap();
    let mut with_manifest = false;
    for _ in 0..50 {
        let answer = source.answer(&standby.request("standby", with_manifest), 1_000);
        match standby.accept(&answer.bytes, 1_000).unwrap() {
            Outcome::More => with_manifest = false,
            Outcome::NeedManifest => with_manifest = true,
            _ => return copy,
        }
    }
    panic!("the copy never settled");
}

/// What a hub started on `vault` lets the old credentials do.
fn assert_nothing_gets_in(vault: &Path, pair: &TokenPair, key: &str) {
    let db = Database::open(&vault.join(DB_RELATIVE)).unwrap();
    db.with_conn(|c| {
        assert_eq!(
            store::grant_for_access_token(c, &pair.access_token, NOW + 120)?,
            None,
            "the disconnected client's access token still works"
        );
        let refreshed = store::refresh(c, &pair.refresh_token, CLIENT, None, NOW + 120)?;
        assert!(
            !matches!(refreshed, Refresh::Issued(_)),
            "the disconnected client was given new tokens"
        );
        assert!(
            !matches!(principals::standing(c, key)?, Standing::Active(_)),
            "the revoked agent key still works"
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_disconnect_made_after_the_live_copy_stays_in_force_on_the_new_hub() {
    let hub = hub();
    let copy = live_copy(&hub);
    hub.disconnect_everything();
    let taken_over = hub.dir.path().join("taken-over");
    mirror::export(&copy, &taken_over).unwrap();
    assert_nothing_gets_in(&taken_over, &hub.pair, &hub.key);
}

#[test]
fn a_disconnect_made_after_a_backup_stays_in_force_after_a_restore() {
    let hub = hub();
    let secret = Secret::passphrase(PASSPHRASE).unwrap();
    let vault = hub.dir.path().join("vault");
    let made = create(&BackupOptions {
        vault: &vault,
        db: &vault.join(DB_RELATIVE),
        config_file: None,
        out: &hub.dir.path().join("out.hqbak"),
        secret: &secret,
        hq_version: "test",
        cost: Argon2Cost {
            memory_kib: 64,
            passes: 1,
            lanes: 1,
        },
        verify: false,
    })
    .unwrap();
    hub.disconnect_everything();
    let restored = hub.dir.path().join("restored");
    restore(&RestoreOptions {
        archive: &made.path,
        into: &restored,
        secret: &secret,
        config_out: None,
        reindex: false,
        max_bytes: None,
    })
    .unwrap();
    assert_nothing_gets_in(&restored, &hub.pair, &hub.key);
}

#[test]
fn a_copy_cut_off_by_the_network_still_holds_what_the_last_whole_copy_says() {
    let hub = hub();
    let copy = live_copy(&hub);
    hub.disconnect_everything();
    // Enough new bytes that the disconnect does not arrive in one round, then the link drops.
    let vault = hub.dir.path().join("vault");
    let big: Vec<u8> = (0..4_000_000u32).flat_map(u32::to_le_bytes).collect();
    std::fs::write(vault.join("Notebooks").join("large.bin"), big).unwrap();
    let mut source = Source::new(&vault, &vault.join(DB_RELATIVE));
    let mut standby = Standby::open(&copy).unwrap();
    let answer = source.answer(&standby.request("standby", false), 2_000);
    let first = standby.accept(&answer.bytes, 2_000).unwrap();
    assert!(
        matches!(first, Outcome::More | Outcome::NeedManifest),
        "the round was the whole copy: {first:?}"
    );
    drop(standby);

    let taken_over = hub.dir.path().join("taken-over");
    mirror::export(&copy, &taken_over).unwrap();
    assert_nothing_gets_in(&taken_over, &hub.pair, &hub.key);
}

#[test]
fn a_connection_made_after_the_copy_has_to_be_made_again() {
    let hub = hub();
    let copy = live_copy(&hub);
    let later = connect(&hub.db, "https://example.com/later.json");
    let taken_over = hub.dir.path().join("taken-over");
    mirror::export(&copy, &taken_over).unwrap();

    let db = Database::open(&taken_over.join(DB_RELATIVE)).unwrap();
    db.with_conn(|c| {
        let answer = store::refresh(
            c,
            &later.refresh_token,
            "https://example.com/later.json",
            None,
            NOW + 120,
        )?;
        // `invalid_grant` at the token endpoint: the app asks the owner to connect it again.
        assert!(matches!(answer, Refresh::Refused), "{answer:?}");
        Ok(())
    })
    .unwrap();
}

#[test]
fn what_the_owner_decides_on_the_new_hub_survives_a_restart() {
    let hub = hub();
    let copy = live_copy(&hub);
    let taken_over = hub.dir.path().join("taken-over");
    mirror::export(&copy, &taken_over).unwrap();
    let path = taken_over.join(DB_RELATIVE);

    // Restarted before any answer: still held.
    drop(Database::open(&path).unwrap());
    let db = Database::open(&path).unwrap();
    db.with_conn(|c| {
        assert_eq!(
            store::grant_for_access_token(c, &hub.pair.access_token, NOW + 120)?,
            None
        );
        assert!(hq_db::copy_hold::resume_grant(
            c,
            &hub.pair.grant_id,
            NOW + 120
        )?);
        Ok(())
    })
    .unwrap();
    drop(db);

    // Restarted after: the one turned on works, the one left alone is still held.
    let db = Database::open(&path).unwrap();
    db.with_conn(|c| {
        assert!(store::grant_for_access_token(c, &hub.pair.access_token, NOW + 180)?.is_some());
        assert!(!matches!(
            principals::standing(c, &hub.key)?,
            Standing::Active(_)
        ));
        store::revoke_grant(c, &hub.pair.grant_id, "revoked by the owner", NOW + 200)?;
        assert!(!hq_db::copy_hold::resume_grant(
            c,
            &hub.pair.grant_id,
            NOW + 210
        )?);
        assert_eq!(
            store::grant_for_access_token(c, &hub.pair.access_token, NOW + 220)?,
            None
        );
        Ok(())
    })
    .unwrap();
}

/// One of each standing yes the owner can give, and how to count the ones still in force.
const GIVE: &str = "
    INSERT INTO owner_command_grants (scope, host, cwd, kind, created_at, expires_at)
        VALUES ('web:main', 'laptop', '/work/demo', 'git commit', 1, 9999999999);
    INSERT INTO owner_folder_grants (scope, root, created_at, expires_at)
        VALUES ('web:main', '/work/demo', 1, 9999999999);
    INSERT INTO session_folder_grants (host, path, requested_by, approved_at)
        VALUES ('laptop', '/work/demo', 'handoff key', 1);
    INSERT INTO approval_rules (project, tool, shape, destination, created_at, expires_at)
        VALUES ('demo', 'git_push', 'branch', 'example/demo', 1, 9999999999);
    INSERT INTO fetch_trusted_domains (domain, added_at) VALUES ('example.com', '2027-01-01');
    INSERT INTO fetch_site_grants (host, scope, whole_site, updated_at)
        VALUES ('example.org', 'web:main', 1, '2027-01-01');
    INSERT INTO skip_permissions (id, started_at) VALUES ('sk-1', 1);
";
const IN_FORCE: &str = "SELECT
    (SELECT COUNT(*) FROM owner_command_grants WHERE revoked_at IS NULL)
  + (SELECT COUNT(*) FROM owner_folder_grants WHERE revoked_at IS NULL)
  + (SELECT COUNT(*) FROM session_folder_grants WHERE revoked_at IS NULL)
  + (SELECT COUNT(*) FROM approval_rules WHERE removed_at IS NULL)
  + (SELECT COUNT(*) FROM fetch_trusted_domains)
  + (SELECT COUNT(*) FROM fetch_site_grants)
  + (SELECT COUNT(*) FROM skip_permissions WHERE ended_at IS NULL)";

#[test]
fn what_the_owner_always_allowed_is_asked_again_after_a_surprise_move() {
    let hub = hub();
    hub.db.with_conn(|c| Ok(c.execute_batch(GIVE)?)).unwrap();
    let copy = live_copy(&hub);
    let taken_over = hub.dir.path().join("taken-over");
    mirror::export(&copy, &taken_over).unwrap();

    let db = Database::open(&taken_over.join(DB_RELATIVE)).unwrap();
    let left: i64 = db
        .with_conn(|c| Ok(c.query_row(IN_FORCE, [], |r| r.get(0))?))
        .unwrap();
    assert_eq!(left, 0, "a copy brought back what HQ may do without asking");
}
