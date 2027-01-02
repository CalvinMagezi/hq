//! Keys for apps that read notes, and what those apps sent (`docs/APP_NOTES.md`,
//! `sql/307_app_notes.sql`). A key is its own kind of credential: it is not a web sign-in, so no
//! other route takes it. The database keeps only its SHA-256.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, Row, params};
use sha2::{Digest, Sha256};

/// Every key starts with this, so a leaked one is easy to spot.
pub const KEY_PREFIX: &str = "hqx_";
/// The id part of a key: hex, not secret.
pub const ID_LEN: usize = 12;
/// A key in use moves `last_used_at` at most this often.
pub const LAST_USED_RESOLUTION_SECS: i64 = 5 * 60;

/// A key as the owner sees it. Never the key or its hash.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct AppKey {
    pub id: String,
    pub name: String,
    /// Vault-relative folders it may read.
    pub folders: Vec<String>,
    /// The one folder it may write.
    pub inbox: String,
    /// Whether notes marked `audience: private` are handed over too.
    pub include_private: bool,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
    /// Why the key is on hold. A held key is refused.
    pub hold: Option<String>,
}

/// A key just made: the only time the secret exists outside the app holding it.
pub struct Minted {
    pub id: String,
    pub key: String,
}

/// What an app last sent under one of its ids.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub client_id: String,
    pub path: String,
    /// SHA-256 of the note as HQ wrote it, to see a later edit.
    pub file_hash: String,
    pub picture_hash: Option<String>,
    /// SHA-256 of what the app sent, to see a resend.
    pub request_hash: String,
}

pub fn hash_key(key: &str) -> [u8; 32] {
    Sha256::digest(key.as_bytes()).into()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<[u8; 32]> {
    let mut out = [0u8; 32];
    if text.len() != 64 || !text.is_ascii() {
        return None;
    }
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

/// The id inside a well-formed key.
pub fn id_of(key: &str) -> Option<&str> {
    let (id, secret) = key.strip_prefix(KEY_PREFIX)?.split_once('_')?;
    (is_id(id) && !secret.is_empty()).then_some(id)
}

/// Whether `id` has the shape of a key id.
pub fn is_id(id: &str) -> bool {
    id.len() == ID_LEN && id.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Makes a key. `secret` is the random part, at least 32 bytes as text.
pub fn create(
    conn: &Connection,
    name: &str,
    folders: &[String],
    inbox: &str,
    include_private: bool,
    secret: &str,
    now: i64,
) -> Result<Minted> {
    let id: String = uuid::Uuid::new_v4().simple().to_string()[..ID_LEN].to_string();
    let key = format!("{KEY_PREFIX}{id}_{secret}");
    conn.execute(
        "INSERT INTO app_note_keys (id, name, key_hash, folders, inbox, include_private, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            id,
            name,
            hex(&hash_key(&key)),
            serde_json::to_string(folders)?,
            inbox,
            include_private,
            now
        ],
    )?;
    Ok(Minted { id, key })
}

const COLUMNS: &str = "id, name, folders, inbox, include_private, created_at, last_used_at, hold";

fn read(row: &Row<'_>) -> rusqlite::Result<AppKey> {
    let folders: String = row.get(2)?;
    Ok(AppKey {
        id: row.get(0)?,
        name: row.get(1)?,
        // A row that cannot be read grants nothing.
        folders: serde_json::from_str(&folders).unwrap_or_default(),
        inbox: row.get(3)?,
        include_private: row.get(4)?,
        created_at: row.get(5)?,
        last_used_at: row.get(6)?,
        hold: row.get(7)?,
    })
}

/// Every key, oldest first.
pub fn list(conn: &Connection) -> Result<Vec<AppKey>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLUMNS} FROM app_note_keys ORDER BY created_at, id"
    ))?;
    let rows = stmt.query_map([], read)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Removes a key. Returns whether there was one.
pub fn delete(conn: &Connection, id: &str) -> Result<bool> {
    let held: Option<bool> = conn
        .query_row(
            "SELECT hold IS NOT NULL FROM app_note_keys WHERE id = ?1",
            [id],
            |r| r.get(0),
        )
        .optional()?;
    let removed = conn.execute("DELETE FROM app_note_keys WHERE id = ?1", [id])? > 0;
    if held == Some(true) {
        crate::copy_hold::removed_app_key(conn)?;
    }
    Ok(removed)
}

/// The SHA-256 of the key with this id, for the server proof and to check a key. None for a key on
/// hold.
pub fn key_hash(conn: &Connection, id: &str) -> Result<Option<[u8; 32]>> {
    let stored: Option<String> = conn
        .query_row(
            "SELECT key_hash FROM app_note_keys WHERE id = ?1 AND hold IS NULL",
            [id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(stored.as_deref().and_then(unhex))
}

/// The key `presented` is, if any. Notes when it was last used.
pub fn verify(conn: &Connection, presented: &str, now: i64) -> Result<Option<AppKey>> {
    let Some(id) = id_of(presented) else {
        return Ok(None);
    };
    let Some(stored) = key_hash(conn, id)? else {
        return Ok(None);
    };
    let given = hash_key(presented);
    // No early exit, so the answer's timing says nothing about the stored hash.
    if stored
        .iter()
        .zip(given)
        .fold(0u8, |acc, (a, b)| acc | (a ^ b))
        != 0
    {
        return Ok(None);
    }
    conn.execute(
        "UPDATE app_note_keys SET last_used_at = ?2
         WHERE id = ?1 AND (last_used_at IS NULL OR last_used_at <= ?3)",
        params![id, now, now - LAST_USED_RESOLUTION_SECS],
    )?;
    Ok(conn
        .query_row(
            &format!("SELECT {COLUMNS} FROM app_note_keys WHERE id = ?1"),
            [id],
            read,
        )
        .optional()?)
}

pub fn item(conn: &Connection, inbox: &str, client_id: &str) -> Result<Option<Item>> {
    Ok(conn
        .query_row(
            "SELECT client_id, path, file_hash, picture_hash, request_hash
             FROM app_note_items WHERE inbox = ?1 AND client_id = ?2",
            [inbox, client_id],
            |r| {
                Ok(Item {
                    client_id: r.get(0)?,
                    path: r.get(1)?,
                    file_hash: r.get(2)?,
                    picture_hash: r.get(3)?,
                    request_hash: r.get(4)?,
                })
            },
        )
        .optional()?)
}

pub fn save_item(conn: &Connection, inbox: &str, item: &Item, now: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO app_note_items
             (inbox, client_id, path, file_hash, picture_hash, request_hash, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT(inbox, client_id) DO UPDATE SET path = ?3, file_hash = ?4, picture_hash = ?5,
             request_hash = ?6, updated_at = ?7",
        params![
            inbox,
            item.client_id,
            item.path,
            item.file_hash,
            item.picture_hash,
            item.request_hash,
            now
        ],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        crate::migrations::run(&conn).unwrap();
        conn
    }

    const SECRET: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn a_key_verifies_until_it_is_removed_and_only_its_hash_is_kept() {
        let c = db();
        let folders = vec!["Notebooks/Ideas".to_string()];
        let made = create(
            &c,
            "Example",
            &folders,
            "Notebooks/Inbox/Example",
            false,
            SECRET,
            100,
        )
        .unwrap();
        assert_eq!(id_of(&made.key), Some(made.id.as_str()));
        let found = verify(&c, &made.key, 1_000).unwrap().unwrap();
        assert_eq!((found.folders, found.last_used_at), (folders, Some(1_000)));
        assert!(
            verify(&c, &format!("{}x", made.key), 1_000)
                .unwrap()
                .is_none()
        );
        assert!(verify(&c, SECRET, 1_000).unwrap().is_none());
        let stored: String = c
            .query_row("SELECT key_hash FROM app_note_keys", [], |r| r.get(0))
            .unwrap();
        assert!(!stored.contains(SECRET));
        assert_eq!(key_hash(&c, &made.id).unwrap(), Some(hash_key(&made.key)));
        assert!(delete(&c, &made.id).unwrap());
        assert!(verify(&c, &made.key, 1_000).unwrap().is_none());
    }

    #[test]
    fn a_key_on_hold_is_refused_and_still_listed() {
        let c = db();
        let made = create(&c, "App", &[], "Notebooks/Inbox/App", false, "secret", 1).unwrap();
        c.execute("UPDATE app_note_keys SET hold = 'restored'", [])
            .unwrap();
        assert_eq!(verify(&c, &made.key, 2).unwrap(), None);
        assert_eq!(key_hash(&c, &made.id).unwrap(), None);
        assert_eq!(list(&c).unwrap()[0].hold.as_deref(), Some("restored"));
    }

    #[test]
    fn an_item_is_replaced_by_its_id_within_its_inbox() {
        let c = db();
        let mut it = Item {
            client_id: "abcdefgh".into(),
            path: "Notebooks/Inbox/a.md".into(),
            file_hash: "1".into(),
            picture_hash: None,
            request_hash: "2".into(),
        };
        save_item(&c, "Notebooks/Inbox", &it, 1).unwrap();
        it.path = "Notebooks/Inbox/b.md".into();
        save_item(&c, "Notebooks/Inbox", &it, 2).unwrap();
        assert_eq!(item(&c, "Notebooks/Inbox", "abcdefgh").unwrap(), Some(it));
        assert_eq!(item(&c, "Notebooks/Other", "abcdefgh").unwrap(), None);
    }
}
