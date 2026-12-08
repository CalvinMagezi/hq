//! The build each host last reported (`sql/170_host_builds.sql`). Read to say, in one line a turn,
//! which computers HQ can reach and whether their versions match HQ's own. Never leaves the device.

use anyhow::Result;
use rusqlite::params;

use crate::Database;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostBuild {
    pub host: String,
    pub version: String,
    pub git_sha: String,
    pub reachable: bool,
    pub checked_at: i64,
    pub answered_at: Option<i64>,
    /// Unix seconds of the last call this host refused for being too old, while it still runs the
    /// build that refused it.
    pub refused_at: Option<i64>,
}

/// The host answered at `now` and runs this build. A host too old to name its commit gives an
/// empty `git_sha`, and then only the version can be compared.
pub fn note_answered(
    db: &Database,
    host: &str,
    version: &str,
    git_sha: &str,
    now: i64,
) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO host_builds (host, version, git_sha, reachable, checked_at, answered_at) \
             VALUES (?1, ?2, ?3, 1, ?4, ?4) \
             ON CONFLICT(host) DO UPDATE SET version = excluded.version, git_sha = excluded.git_sha, \
             reachable = 1, checked_at = excluded.checked_at, answered_at = excluded.answered_at, \
             refused_at = CASE WHEN host_builds.version = excluded.version \
                                AND host_builds.git_sha = excluded.git_sha \
                               THEN host_builds.refused_at ELSE NULL END",
            params![host, version, git_sha, now],
        )?;
        Ok(())
    })
}

/// The host did not answer at `now`. What it last ran stays, so the line can say what it was.
pub fn note_silent(db: &Database, host: &str, now: i64) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO host_builds (host, reachable, checked_at) VALUES (?1, 0, ?2) \
             ON CONFLICT(host) DO UPDATE SET reachable = 0, checked_at = excluded.checked_at",
            params![host, now],
        )?;
        Ok(())
    })
}

pub fn list(db: &Database) -> Result<Vec<HostBuild>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT host, version, git_sha, reachable, checked_at, answered_at, refused_at \
             FROM host_builds ORDER BY host",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(HostBuild {
                host: r.get(0)?,
                version: r.get(1)?,
                git_sha: r.get(2)?,
                reachable: r.get::<_, i64>(3)? != 0,
                checked_at: r.get(4)?,
                answered_at: r.get(5)?,
                refused_at: r.get(6)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
}

/// The host refused a call at `now` because its build is too old for it. Only a host already
/// known is marked: the next look at the builds creates the row, and the next refusal marks it.
pub fn note_refused(db: &Database, host: &str, now: i64) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE host_builds SET refused_at = ?2 WHERE host = ?1",
            params![host, now],
        )?;
        Ok(())
    })
}

/// The host did what it was asked, so an earlier refusal no longer stands.
pub fn clear_refused(db: &Database, host: &str) -> Result<()> {
    db.with_conn(|c| {
        c.execute(
            "UPDATE host_builds SET refused_at = NULL WHERE host = ?1",
            params![host],
        )?;
        Ok(())
    })
}

/// Forgets hosts that are no longer configured.
pub fn keep_only(db: &Database, hosts: &[String]) -> Result<()> {
    let gone: Vec<String> = list(db)?
        .into_iter()
        .map(|r| r.host)
        .filter(|h| !hosts.contains(h))
        .collect();
    db.with_conn(|c| {
        for host in &gone {
            c.execute("DELETE FROM host_builds WHERE host = ?1", params![host])?;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_keeps_what_a_host_ran_while_it_is_silent() {
        let db = Database::open_memory().unwrap();
        note_answered(&db, "mac", "0.9.1-main.821", "aaaaaaa1", 100).unwrap();
        note_silent(&db, "mac", 200).unwrap();
        let rows = list(&db).unwrap();
        assert_eq!(rows.len(), 1);
        let r = &rows[0];
        assert_eq!(
            (r.version.as_str(), r.git_sha.as_str()),
            ("0.9.1-main.821", "aaaaaaa1")
        );
        assert!(!r.reachable);
        assert_eq!((r.checked_at, r.answered_at), (200, Some(100)));
        note_answered(&db, "mac", "0.9.1-main.824", "bbbbbbb2", 300).unwrap();
        let r = &list(&db).unwrap()[0];
        assert!(r.reachable && r.version == "0.9.1-main.824" && r.answered_at == Some(300));
    }

    #[test]
    fn a_refusal_stands_until_the_host_runs_a_different_build_or_does_the_thing() {
        let db = Database::open_memory().unwrap();
        // Nothing to mark before the host has been looked at.
        note_refused(&db, "mac", 50).unwrap();
        assert!(list(&db).unwrap().is_empty());
        note_answered(&db, "mac", "0.9.1-main.1000", "aaaaaaa1", 100).unwrap();
        note_refused(&db, "mac", 150).unwrap();
        assert_eq!(list(&db).unwrap()[0].refused_at, Some(150));
        // The same build answering again does not clear it, nor does a silent look.
        note_answered(&db, "mac", "0.9.1-main.1000", "aaaaaaa1", 200).unwrap();
        note_silent(&db, "mac", 250).unwrap();
        assert_eq!(list(&db).unwrap()[0].refused_at, Some(150));
        // A look that works clears it.
        clear_refused(&db, "mac").unwrap();
        assert_eq!(list(&db).unwrap()[0].refused_at, None);
        // A new build clears it too.
        note_refused(&db, "mac", 300).unwrap();
        note_answered(&db, "mac", "0.9.1-main.1090", "bbbbbbb2", 400).unwrap();
        assert_eq!(list(&db).unwrap()[0].refused_at, None);
    }

    #[test]
    fn a_host_never_seen_that_is_silent_has_no_build() {
        let db = Database::open_memory().unwrap();
        note_silent(&db, "office", 50).unwrap();
        let r = &list(&db).unwrap()[0];
        assert!(!r.reachable && r.version.is_empty() && r.answered_at.is_none());
    }

    #[test]
    fn hosts_no_longer_configured_are_forgotten() {
        let db = Database::open_memory().unwrap();
        note_answered(&db, "mac", "1", "", 1).unwrap();
        note_answered(&db, "old", "1", "", 1).unwrap();
        keep_only(&db, &["mac".to_string()]).unwrap();
        let names: Vec<_> = list(&db).unwrap().into_iter().map(|r| r.host).collect();
        assert_eq!(names, ["mac"]);
    }
}
