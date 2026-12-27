//! The note index, as the vault's checks and moves ask it (`hq_vault::known`).

use hq_vault::known::{IndexedNote, NoteIndex};
use rusqlite::Connection;

use crate::Database;

fn notes(conn: &Connection) -> anyhow::Result<Option<Vec<IndexedNote>>> {
    if !super::is_complete(conn) || !super::links::filled(conn) {
        return Ok(None);
    }
    let mut aliases = super::links::all_aliases(conn)?;
    let mut stmt = conn.prepare("SELECT path, mtime, size FROM note_index")?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, i64>(2)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (path, modified, size) = row?;
        out.push(IndexedNote {
            aliases: aliases.remove(&path).unwrap_or_default(),
            path,
            modified,
            size: u64::try_from(size).unwrap_or_default(),
        });
    }
    Ok(Some(out))
}

impl NoteIndex for Database {
    fn notes(&self) -> Option<Vec<IndexedNote>> {
        self.with_conn(notes).ok().flatten()
    }

    fn linking_to(&self, names: &[String]) -> Option<Vec<String>> {
        let keys: Vec<String> = names
            .iter()
            .filter_map(|n| super::links::target_key(n))
            .collect();
        self.with_conn(|c| super::links::sources_of(c, &keys)).ok()
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use hq_vault::client::VaultClient;
    use hq_vault::known::NoteIndex;

    use super::*;

    fn write(root: &Path, rel: &str, body: &str) {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, body).unwrap();
        // Old enough that its size and time are believed.
        let hour_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(hour_ago)
            .unwrap();
    }

    fn vault() -> (tempfile::TempDir, Database) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(
            root,
            "Notebooks/Plan.md",
            "---\naliases: [Big plan]\n---\n# Plan\n",
        );
        write(root, "Notebooks/a/By name.md", "[[Plan]] ![[chart.png]]\n");
        write(root, "Notebooks/a/By alias.md", "[[big plan]]\n");
        write(root, "Notebooks/a/By path.md", "[here](../Plan.md)\n");
        write(root, "Notebooks/a/Other.md", "[[By name]]\n");
        write(root, "Notebooks/a/chart.png", "x");
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| crate::search::sync_index(c, &root.join("Notebooks")))
            .unwrap();
        (dir, db)
    }

    fn all_text(root: &Path) -> Vec<(String, String)> {
        hq_vault::walk::walk(root, false)
            .notes
            .into_iter()
            .map(|n| (n.rel, std::fs::read_to_string(n.abs).unwrap()))
            .collect()
    }

    #[test]
    fn a_move_by_the_index_rewrites_what_a_full_read_does() {
        let (read_all, _) = vault();
        let (indexed, db) = vault();
        // A link written after the index was built is still found and rewritten.
        for dir in [&read_all, &indexed] {
            std::fs::write(dir.path().join("Notebooks/New.md"), "new [[Plan]]\n").unwrap();
        }
        let move_in = |dir: &tempfile::TempDir, index: Option<&dyn NoteIndex>| {
            VaultClient::new(dir.path().to_path_buf())
                .unwrap()
                .move_note_using("Notebooks/Plan.md", "Notebooks/b/Roadmap.md", false, index)
                .unwrap()
        };
        let full = move_in(&read_all, None);
        let quick = move_in(&indexed, Some(&db));
        assert_eq!(quick.referrers, full.referrers);
        assert_eq!(quick.links_rewritten, full.links_rewritten);
        assert_eq!(quick.links_rewritten, 3);
        assert_eq!(all_text(indexed.path()), all_text(read_all.path()));
    }

    #[test]
    fn a_folder_move_by_the_index_does_the_same() {
        let (read_all, _) = vault();
        let (indexed, db) = vault();
        let move_in = |dir: &tempfile::TempDir, index: Option<&dyn NoteIndex>| {
            VaultClient::new(dir.path().to_path_buf())
                .unwrap()
                .move_folder_using("Notebooks/a", "Notebooks/z/a", false, index)
                .unwrap()
        };
        let full = move_in(&read_all, None);
        let quick = move_in(&indexed, Some(&db));
        assert_eq!(quick.referrers, full.referrers);
        assert_eq!(quick.rewritten, full.rewritten);
        assert_eq!(all_text(indexed.path()), all_text(read_all.path()));
    }

    #[test]
    fn hints_and_link_checks_by_the_index_say_what_the_files_do() {
        let (dir, db) = vault();
        let root = dir.path();
        let check = |text: &str, index: Option<&dyn NoteIndex>| {
            hq_vault::check::broken_links_in(root, "Notebooks/n.md", text, index)
        };
        let hints = |rel: &str, index: Option<&dyn NoteIndex>| {
            hq_vault::filing::hints_for_new_note(root, rel, index)
        };
        for text in [
            "[[Plan]] [[Big plan]]",
            "![[chart.png]]",
            "[[Plam]] [[Nothing]]",
        ] {
            assert_eq!(check(text, Some(&db)), check(text, None), "{text}");
        }
        let rel = "Notebooks/A/Plan.md";
        assert_eq!(hints(rel, Some(&db)), hints(rel, None));
        assert!(!hints(rel, Some(&db)).is_empty());
    }

    #[test]
    fn an_unfinished_index_answers_nothing() {
        assert_eq!(Database::open_memory().unwrap().notes(), None);
    }
}
