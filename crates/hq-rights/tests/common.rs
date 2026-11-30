#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use hq_rights::Roots;
use sha2::{Digest, Sha256};
use tempfile::TempDir;

pub const NAME: &str = "Zyxqv Plumtree";

pub struct Fixture {
    pub dir: TempDir,
    pub roots: Roots,
}

pub fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

/// A vault, an HQ home and a log folder, each holding the name somewhere. `vault.db` is migrated
/// and holds the name too.
pub fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let vault = dir.path().join("vault");
    let home = dir.path().join("hqhome");
    let logs = dir.path().join("logs");
    let text = format!("a note about {NAME} and ZYXQV PLUMTREE\n");
    write(&vault.join("_data/books/customers.md"), text.as_bytes());
    write(&vault.join("_data/books/.ledger.md.tmp"), text.as_bytes());
    write(
        &vault.join("_data/books/exchange/f.snap.json"),
        text.as_bytes(),
    );
    write(
        &vault.join(format!("Notebooks/clients/{NAME}.md")),
        text.as_bytes(),
    );
    write(&vault.join("_threads/web.jsonl"), text.as_bytes());
    write(&vault.join("_system/MEMORY.md"), text.as_bytes());
    write(&vault.join("_graph/zyxqv-plumtree.md"), b"x");
    write(&vault.join("_trash/2026-01-01/x.md"), text.as_bytes());
    write(&vault.join("_data/spill/s/x.txt"), text.as_bytes());
    write(
        &vault.join("Notebooks/Projects/p/Branding/brand.yaml"),
        text.as_bytes(),
    );
    let mut bin = vec![0u8, 159, 146, 150];
    bin.extend_from_slice(NAME.as_bytes());
    write(&vault.join("_media/photo.bin"), &bin);
    write(&logs.join("hq-agent.log"), text.as_bytes());
    write(&home.join("logs/web.log"), text.as_bytes());
    write(&home.join("run/host/session.json"), text.as_bytes());
    write(&home.join("config.yaml"), b"vault: x\n");
    let db = vault.join("_data/vault.db");
    let database = hq_db::Database::open(&db).unwrap();
    database
        .with_conn(|c| {
            c.execute(
                "INSERT INTO chat_threads (thread_id, title, created_at, updated_at) VALUES ('t1', ?1, '2026-01-01', '2026-01-01')",
                [NAME],
            )?;
            Ok(())
        })
        .unwrap();
    drop(database);
    let roots = Roots {
        vault,
        database: Some(db),
        hq_home: Some(home),
        log_dirs: vec![logs],
    };
    Fixture { dir, roots }
}

pub fn hash_tree(root: &Path) -> BTreeMap<PathBuf, String> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            let m = fs::symlink_metadata(&p).unwrap();
            if m.is_dir() {
                stack.push(p);
            } else if m.is_file() {
                let h = format!("{:x}", Sha256::digest(fs::read(&p).unwrap()));
                out.insert(p, h);
            }
        }
    }
    out
}

/// Every file's modification time, so a scan that touched one shows.
pub fn mtimes(root: &Path) -> BTreeMap<PathBuf, std::time::SystemTime> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            let m = fs::symlink_metadata(&p).unwrap();
            if m.is_dir() {
                stack.push(p);
            } else {
                out.insert(p, m.modified().unwrap());
            }
        }
    }
    out
}
