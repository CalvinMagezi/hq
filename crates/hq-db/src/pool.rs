use anyhow::Result;
use r2d2::{ManageConnection, Pool};
use rusqlite::Connection;
use std::path::Path;
use tracing::{info, warn};

use crate::disk_guard::DiskGuard;
use crate::migrations;

/// What `busy_timeout` in [`PRAGMAS`] is, for putting a connection back after a shorter wait.
const DEFAULT_BUSY_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

/// How long a chat turn or tool call that a person is waiting on lets another writer hold the
/// lock before it answers that the database is busy. Background work keeps the 30 seconds.
pub const INTERACTIVE_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// Performance pragmas applied to every new connection in the pool.
///
/// `busy_timeout` is deliberately generous: the vault DB is legitimately shared
/// with long-lived peers (`hq mcp-serve`, CLI invocations, the web app).
/// A WAL checkpoint against a large WAL routinely exceeds 5s, and giving up that
/// early was the direct cause of the launchd crash loop on 2026-07-29.
///
/// `journal_size_limit` cuts the WAL file back after a checkpoint. SQLite reuses the file but never
/// shortens it by itself, so one large write (an import, a prune) used to hold its size for good.
const PRAGMAS: &str = "
    PRAGMA busy_timeout=30000;
    PRAGMA journal_size_limit=16777216;
    PRAGMA synchronous=NORMAL;
    PRAGMA mmap_size=67108864;
    PRAGMA cache_size=2000;
    PRAGMA foreign_keys=ON;
";

/// A simple r2d2 connection manager for rusqlite.
/// We implement this ourselves to avoid version conflicts with r2d2_sqlite.
pub struct SqliteConnectionManager {
    connection_string: String,
    is_memory: bool,
}

impl SqliteConnectionManager {
    pub fn file(path: impl AsRef<Path>) -> Self {
        Self {
            connection_string: path.as_ref().to_string_lossy().to_string(),
            is_memory: false,
        }
    }

    pub fn memory() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static ID_GEN: AtomicU64 = AtomicU64::new(0);
        let id = ID_GEN.fetch_add(1, Ordering::SeqCst);
        Self {
            // SQLite's `memdb` VFS, not shared cache: its connections lock like a file's, so
            // `busy_timeout` applies and a writer that meets another waits. Shared cache has no
            // busy wait and failed such a write at once with "table is locked". The leading
            // slash is what makes the name shared between connections.
            connection_string: format!("file:/memdb-{id}?vfs=memdb"),
            is_memory: true,
        }
    }
}

/// Number of attempts made when a connection or migration is blocked by a
/// concurrent writer.
const BUSY_RETRIES: u32 = 5;

/// Returns true when the error is transient lock contention rather than a real
/// failure. Only these are worth retrying — anything else should surface now.
fn is_busy(err: &rusqlite::Error) -> bool {
    use rusqlite::ErrorCode;
    match err {
        rusqlite::Error::SqliteFailure(e, _) => {
            matches!(e.code, ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
        }
        _ => false,
    }
}

/// Retry `f` with exponential backoff while it fails with BUSY/LOCKED.
/// Backoff is ~100ms, 200ms, 400ms, 800ms between the 5 attempts.
fn retry_busy<T, F>(what: &str, mut f: F) -> Result<T, rusqlite::Error>
where
    F: FnMut() -> Result<T, rusqlite::Error>,
{
    let mut delay = std::time::Duration::from_millis(100);
    for attempt in 1..=BUSY_RETRIES {
        match f() {
            Ok(v) => {
                if attempt > 1 {
                    info!(what, attempt, "database contention cleared");
                }
                return Ok(v);
            }
            Err(e) if is_busy(&e) && attempt < BUSY_RETRIES => {
                warn!(
                    what,
                    attempt,
                    backoff_ms = delay.as_millis() as u64,
                    "database busy — retrying"
                );
                std::thread::sleep(delay);
                delay *= 2;
            }
            Err(e) => return Err(e),
        }
    }
    unreachable!("retry_busy loop always returns on the final attempt")
}

impl ManageConnection for SqliteConnectionManager {
    type Connection = Connection;
    type Error = rusqlite::Error;

    fn connect(&self) -> Result<Connection, rusqlite::Error> {
        // Opening and applying pragmas can both hit SQLITE_BUSY when another
        // process holds a write lock. Previously any such blip failed the
        // connection, starved the pool, and surfaced as the misleading
        // "timed out waiting for connection".
        retry_busy("connect", || {
            let conn = Connection::open(&self.connection_string)?;

            // Only a file with nothing in it yet can take this, and switching to WAL writes the
            // first page, so it comes before that. The other way round every new database was
            // made without it and then rebuilt by a full VACUUM (`migrations::run`).
            conn.execute_batch("PRAGMA busy_timeout=30000; PRAGMA auto_vacuum=INCREMENTAL;")?;
            // WAL is not supported for in-memory DBs
            if !self.is_memory {
                conn.execute_batch("PRAGMA journal_mode=WAL;")?;
            }

            conn.execute_batch(PRAGMAS)?;
            Ok(conn)
        })
    }

    fn is_valid(&self, conn: &mut Connection) -> Result<(), rusqlite::Error> {
        conn.execute_batch("")
    }

    /// A connection still inside a transaction (its closure panicked) would hold the write lock
    /// from inside the pool, so it is closed, which undoes the transaction.
    fn has_broken(&self, conn: &mut Connection) -> bool {
        !conn.is_autocommit()
    }
}

/// Tightens the database file and, when it sits in a vault's `_data`, that folder and the vault.
/// A database anywhere else leaves its folder alone (it may be a shared one, such as `/tmp`).
/// Best effort: a path another user owns is left as it is.
fn make_private(db_path: &Path) {
    let data = db_path
        .parent()
        .filter(|p| p.file_name().is_some_and(|n| n == "_data"));
    let vault = data
        .and_then(Path::parent)
        .filter(|p| !p.as_os_str().is_empty());
    for path in [Some(db_path), data, vault].into_iter().flatten() {
        if let Err(e) = hq_core::fs_private::make_private(path) {
            warn!(path = %path.display(), "could not make it private: {e}");
        }
    }
}

/// WAL mode makes these files, or an older build made them with a looser mode.
fn make_side_files_private(db_path: &Path) {
    for suffix in ["-wal", "-shm"] {
        let mut side = db_path.as_os_str().to_owned();
        side.push(suffix);
        if let Err(e) = hq_core::fs_private::make_private(Path::new(&side)) {
            warn!(path = ?side, "could not make the database file private: {e}");
        }
    }
}

/// In a test, starts an empty database from an already migrated one (`test_template`). Any trouble
/// leaves the database empty, and the migrations then run as they do in an installed `hq`.
fn fill_from_test_template(conn: &mut Connection) {
    let Some(template) = crate::test_template::path() else {
        return;
    };
    let empty = conn
        .query_row("SELECT COUNT(*) FROM sqlite_master", [], |r| {
            r.get::<_, i64>(0)
        })
        .is_ok_and(|n| n == 0);
    if empty && let Err(e) = crate::test_template::copy_into(conn, template) {
        warn!("the test database template was not used: {e:#}");
    }
}

/// A closure that returns with its transaction still open (an early `?` between `BEGIN` and
/// `COMMIT`) must not give the connection back like that: it would keep the write lock, and every
/// other writer would wait 30 seconds and fail until the process ended. Its changes are undone, and
/// a closure that thought it had succeeded is told it did not.
fn undo_open_transaction<T>(conn: &Connection, out: Result<T>) -> Result<T> {
    if let Err(e) = conn.execute_batch("ROLLBACK") {
        warn!("could not undo a transaction that was left open: {e}");
    }
    match out {
        Ok(_) => {
            tracing::error!("a database write returned with its transaction open; it was undone");
            Err(anyhow::anyhow!(
                "the database change was not finished, so none of it was saved"
            ))
        }
        Err(e) => Err(e),
    }
}

type CacheEntry = ((u64, u64), Database);

/// The databases this process has open, by absolute path, each with the identity of the file it
/// was opened on.
fn open_cache()
-> &'static std::sync::Mutex<std::collections::HashMap<std::path::PathBuf, CacheEntry>> {
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<std::path::PathBuf, CacheEntry>>,
    > = std::sync::OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// Where the database is, spelled one way. None when the path cannot be resolved (it does not
/// exist yet).
fn cache_key(db_path: &Path) -> Option<std::path::PathBuf> {
    std::fs::canonicalize(db_path).ok()
}

/// Device and inode of the file, so a database replaced at the same path (a restore, a reset)
/// is not served from a pool that still holds the old file. Unix only: elsewhere nothing is
/// cached.
#[cfg(unix)]
fn file_identity(db_path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::metadata(db_path).ok()?;
    Some((meta.dev(), meta.ino()))
}

#[cfg(not(unix))]
fn file_identity(_db_path: &Path) -> Option<(u64, u64)> {
    None
}

/// The pool this process has on `db_path`, when the file there is still the one it was opened on.
fn already_open(
    cache: &std::collections::HashMap<std::path::PathBuf, CacheEntry>,
    db_path: &Path,
) -> Option<Database> {
    let (identity, db) = cache.get(&cache_key(db_path)?)?;
    (file_identity(db_path) == Some(*identity)).then(|| db.clone())
}

/// Thread-safe SQLite database wrapper backed by an r2d2 connection pool.
///
/// WAL mode allows true parallel reads; the pool hands out independent
/// connections so readers never block each other. Writes are still
/// serialized by SQLite at the filesystem level (which is correct).
#[derive(Clone)]
pub struct Database {
    pool: Pool<SqliteConnectionManager>,
    /// Frees the disk reserve beside a file database when space runs out. None for in-memory.
    guard: Option<std::sync::Arc<DiskGuard>>,
    /// Tells watchers when this file changed, so they need not poll it.
    hub: std::sync::Arc<crate::changes::ChangeHub>,
}

impl Database {
    /// Open (or create) the database at the given path. On unix the database, its WAL and
    /// shared-memory files are this user's alone (0600), folders this creates are 0700, and a
    /// vault's `_data` and the vault itself are tightened to 0700 when looser. The notes and
    /// every token HQ keeps are in there.
    ///
    /// One process keeps one pool per database file: a second `open` of the same file (75
    /// production call sites do it, three per chat turn) returns a clone of the first instead of
    /// building a pool, a connection and a migration check each time. A file that was replaced
    /// or deleted since is opened afresh.
    pub fn open(db_path: &Path) -> Result<Self> {
        let mut cache = open_cache().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(db) = already_open(&cache, db_path) {
            // A loosened mode is still put right on every open.
            make_private(db_path);
            make_side_files_private(db_path);
            return Ok(db);
        }
        let db = Self::open_uncached(db_path)?;
        if let (Some(key), Some(identity)) = (cache_key(db_path), file_identity(db_path)) {
            cache.insert(key, (identity, db.clone()));
        }
        Ok(db)
    }

    /// Open the database without joining the process's shared pool, so dropping the handle
    /// closes the file. For a test fixture or a one-off tool that must leave a clean, closed
    /// database behind; everything else uses [`Database::open`].
    pub fn open_unshared(db_path: &Path) -> Result<Self> {
        Self::open_uncached(db_path)
    }

    fn open_uncached(db_path: &Path) -> Result<Self> {
        if let Some(parent) = db_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            hq_core::fs_private::create_private_dir_all(parent)?;
        }
        hq_core::fs_private::create_private_file(db_path)?;
        make_private(db_path);

        let manager = SqliteConnectionManager::file(db_path);
        let hub = crate::changes::ChangeHub::new(crate::changes::source_for_file(db_path));
        let pool = Pool::builder()
            .max_size(8) // 8 connections: ample for daemon + CLI + web
            // Keep one idle connection and open the rest on demand. Leaving `min_idle` unset does
            // not mean "none": r2d2 then keeps `max_size` connections, so every open of the
            // database (and several code paths open it per call) built eight connections at once,
            // each with its own page cache and a 64 MB map of the file, at cold start, exactly when
            // the database is most contended. Extra connections are closed again after the pool's
            // idle timeout.
            .min_idle(Some(0))
            .connection_timeout(std::time::Duration::from_secs(60))
            .build(manager)?;

        // Run migrations on one connection. Migrations take a write lock, so
        // they get the same backoff treatment as connection setup.
        let mut conn = pool.get()?;
        fill_from_test_template(&mut conn);
        retry_busy("migrations", || {
            migrations::run(&conn).map_err(|e| {
                // Preserve a genuine rusqlite error so is_busy() can classify it;
                // anything else is wrapped as non-retryable.
                match e.downcast::<rusqlite::Error>() {
                    Ok(sqlite_err) => sqlite_err,
                    Err(other) => rusqlite::Error::ModuleError(other.to_string()),
                }
            })
        })?;

        make_side_files_private(db_path);

        info!(path = %db_path.display(), "database opened (pooled, max_size=8)");
        Ok(Self {
            pool,
            guard: Some(std::sync::Arc::new(DiskGuard::new(db_path))),
            hub,
        })
    }

    /// Open an existing database without creating it or running migrations, for a short-lived
    /// command (`hq notify-restart`) that may be a newer binary than the daemon using the file.
    ///
    /// A process that has the file open already gets that pool. One of its own cost three threads
    /// that stay for half a minute, and the chat asks twice for each reply.
    pub fn open_existing(db_path: &Path) -> Result<Self> {
        if !db_path.is_file() {
            anyhow::bail!("no database at {}", db_path.display());
        }
        let open = open_cache().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(db) = already_open(&open, db_path) {
            return Ok(db);
        }
        drop(open);
        let pool = Pool::builder()
            .max_size(1)
            .connection_timeout(std::time::Duration::from_secs(10))
            .build(SqliteConnectionManager::file(db_path))?;
        Ok(Self {
            pool,
            guard: Some(std::sync::Arc::new(DiskGuard::new(db_path))),
            hub: crate::changes::ChangeHub::new(crate::changes::source_for_file(db_path)),
        })
    }

    /// Open an in-memory database (for testing).
    pub fn open_memory() -> Result<Self> {
        let manager = SqliteConnectionManager::memory();
        let hub = crate::changes::ChangeHub::new(crate::changes::Source {
            connection_string: manager.connection_string.clone(),
        });
        let pool = Pool::builder()
            .max_size(8) // The named memdb is one database for every connection in the pool
            .min_idle(Some(1)) // One stays open, since the database goes with its last connection
            .build(manager)?;

        let mut conn = pool.get()?;
        fill_from_test_template(&mut conn);
        migrations::run(&conn)?;

        Ok(Self {
            pool,
            guard: None,
            hub,
        })
    }

    /// Execute a closure with a database connection from the pool.
    /// The connection is returned to the pool when the closure finishes.
    pub fn with_conn<F, T>(&self, f: F) -> Result<T>
    where
        F: FnOnce(&Connection) -> Result<T>,
    {
        self.run(None, f)
    }

    /// [`Self::with_conn`] for a path a person is waiting on: when another writer holds the
    /// lock, give up after `wait` (and say so in the error) instead of the usual 30 seconds.
    pub fn with_conn_waiting<F, T>(&self, wait: std::time::Duration, f: F) -> Result<T>
    where
        F: FnOnce(&Connection) -> Result<T>,
    {
        self.run(Some(wait), f)
    }

    /// A read someone is waiting on, worthless after `deadline`: waiting for a connection or a
    /// lock ends there, and a statement still running then is interrupted, so the thread doing it
    /// comes back instead of finishing work nobody will use. Reads only: an interrupted write
    /// would not be announced or undone here.
    pub fn with_conn_until<F, T>(&self, deadline: std::time::Instant, f: F) -> Result<T>
    where
        F: FnOnce(&Connection) -> Result<T>,
    {
        /// Takes the deadline off a pooled connection again, also when the work panicked.
        struct Bounded(r2d2::PooledConnection<SqliteConnectionManager>);
        impl Drop for Bounded {
            fn drop(&mut self) {
                let _ = self.0.progress_handler(0, None::<fn() -> bool>);
                let _ = self.0.busy_timeout(DEFAULT_BUSY_WAIT);
            }
        }
        let left = || deadline.saturating_duration_since(std::time::Instant::now());
        if left().is_zero() {
            anyhow::bail!("out of time before the database was read");
        }
        let conn = self
            .pool
            .get_timeout(left())
            .map_err(|e| anyhow::anyhow!("pool error: {}", e))?;
        let mut conn = Bounded(conn);
        conn.0.busy_timeout(left())?;
        conn.0
            .progress_handler(1_000, Some(move || std::time::Instant::now() >= deadline))?;
        f(&conn.0)
    }

    /// [`Self::with_conn`] on a blocking thread, for code that runs on an async worker. The
    /// closure may wait for the file's write lock (up to 30 seconds while the daemon writes);
    /// on a worker that would park a thread a phone has few of.
    pub async fn call<F, T>(&self, f: F) -> Result<T>
    where
        F: FnOnce(&Connection) -> Result<T> + Send + 'static,
        T: Send + 'static,
    {
        let db = self.clone();
        tokio::task::spawn_blocking(move || db.with_conn(f))
            .await
            .map_err(|e| anyhow::anyhow!("database task failed: {e}"))?
    }

    /// [`Self::call`] with the shorter lock wait of [`Self::with_conn_waiting`], for a chat
    /// turn or a tool call that a person is waiting on.
    pub async fn call_waiting<F, T>(&self, wait: std::time::Duration, f: F) -> Result<T>
    where
        F: FnOnce(&Connection) -> Result<T> + Send + 'static,
        T: Send + 'static,
    {
        let db = self.clone();
        tokio::task::spawn_blocking(move || db.with_conn_waiting(wait, f))
            .await
            .map_err(|e| anyhow::anyhow!("database task failed: {e}"))?
    }

    fn run<F, T>(&self, wait: Option<std::time::Duration>, f: F) -> Result<T>
    where
        F: FnOnce(&Connection) -> Result<T>,
    {
        if let Some(guard) = &self.guard {
            guard.before_write();
        }
        let conn = self
            .pool
            .get()
            .map_err(|e| anyhow::anyhow!("pool error: {}", e))?;
        let before = conn.total_changes();
        if let Some(wait) = wait {
            let _ = conn.busy_timeout(wait);
        }
        let mut out = f(&conn);
        if !conn.is_autocommit() {
            out = undo_open_transaction(&conn, out);
        }
        if wait.is_some() {
            let _ = conn.busy_timeout(DEFAULT_BUSY_WAIT);
        }
        if let (Err(e), Some(guard)) = (&out, &self.guard) {
            guard.after_error(e);
        }
        // A row written, changed or deleted in this process: tell the watchers now, so none of
        // them has to look on a timer.
        if conn.total_changes() != before {
            self.hub.announce();
        }
        out
    }

    /// A watcher's view of this database: [`crate::changes::Changes::wait`] returns when it
    /// changed, in this process at once and in another within seconds.
    pub fn changes(&self) -> crate::changes::Changes {
        self.hub.subscribe()
    }

    /// Wakes what waits on [`Database::changes`] although nothing was written: for a caller that
    /// sees work a watcher's own timer missed, as one does when the machine slept through it.
    pub fn wake_watchers(&self) {
        self.hub.announce();
    }

    /// Looks for other processes' writes every couple of seconds (and not every half minute)
    /// while the guard lives. Hold it for the length of a client connection.
    pub fn hold_fast_checks(&self) -> crate::changes::FastGuard {
        self.hub.hold_fast()
    }
}

impl std::fmt::Debug for Database {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Database")
            .field("pool_size", &self.pool.max_size())
            .finish()
    }
}

#[cfg(all(test, unix))]
mod private_files_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn mode(p: &Path) -> u32 {
        std::fs::metadata(p).unwrap().permissions().mode() & 0o7777
    }

    /// Mutation: `open` goes back to `create_dir_all` and lets SQLite create the file. The vault
    /// then comes out 0755 and the database 0644 under a usual umask.
    #[test]
    fn a_new_vault_database_is_this_users_alone() {
        let home = tempfile::TempDir::new().unwrap();
        std::fs::set_permissions(home.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
        let vault = home.path().join("vault");
        let db_path = vault.join("_data").join("vault.db");
        let db = Database::open(&db_path).unwrap();
        db.with_conn(|c| {
            Ok(c.execute_batch("CREATE TABLE t (a INTEGER); INSERT INTO t VALUES (1);")?)
        })
        .unwrap();
        assert_eq!(mode(&vault), 0o700);
        assert_eq!(mode(&vault.join("_data")), 0o700);
        assert_eq!(mode(&db_path), 0o600);
        for side in ["vault.db-wal", "vault.db-shm"] {
            let side = vault.join("_data").join(side);
            if side.exists() {
                assert_eq!(mode(&side), 0o600, "{}", side.display());
            }
        }
        assert_eq!(
            mode(home.path()),
            0o755,
            "the folder above the vault is not touched"
        );
    }

    #[test]
    fn an_existing_loose_vault_is_tightened_on_open() {
        let home = tempfile::TempDir::new().unwrap();
        let vault = home.path().join("vault");
        let data = vault.join("_data");
        std::fs::create_dir_all(&data).unwrap();
        let db_path = data.join("vault.db");
        drop(Database::open(&db_path).unwrap());
        for (path, loose) in [(&vault, 0o755), (&data, 0o755), (&db_path, 0o644)] {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(loose)).unwrap();
        }
        let wal = data.join("vault.db-wal");
        std::fs::write(&wal, b"").unwrap();
        std::fs::set_permissions(&wal, std::fs::Permissions::from_mode(0o644)).unwrap();
        drop(Database::open(&db_path).unwrap());
        assert_eq!(mode(&vault), 0o700);
        assert_eq!(mode(&data), 0o700);
        assert_eq!(mode(&db_path), 0o600);
        if wal.exists() {
            assert_eq!(mode(&wal), 0o600);
        }
    }

    #[test]
    fn a_database_outside_a_vault_leaves_its_folder_alone() {
        let dir = tempfile::TempDir::new().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
        let db_path = dir.path().join("other.db");
        drop(Database::open(&db_path).unwrap());
        assert_eq!(mode(dir.path()), 0o755);
        assert_eq!(mode(&db_path), 0o600);
    }
}

#[cfg(test)]
mod open_existing_tests {
    use super::*;

    #[test]
    fn open_existing_neither_creates_nor_migrates() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("vault.db");
        assert!(Database::open_existing(&path).is_err());
        assert!(!path.exists(), "a missing database is not created");

        Connection::open(&path)
            .unwrap()
            .execute_batch("CREATE TABLE unrelated (a INTEGER);")
            .unwrap();
        let db = Database::open_existing(&path).unwrap();
        let migrated: i64 = db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE name = 'schema_version'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(migrated, 0);
        assert!(crate::web_auth::is_revoked(&db, "operator-env-token").is_err());
    }
}

#[cfg(test)]
mod left_open_tests {
    use super::*;

    fn rows(db: &Database) -> i64 {
        db.with_conn(|c| Ok(c.query_row("SELECT COUNT(*) FROM t", [], |r| r.get(0))?))
            .unwrap()
    }

    /// Mutation: the open transaction is left as it is. The next writer on another connection then
    /// waits out its busy time and fails, and goes on failing until the process ends.
    #[test]
    fn a_transaction_left_open_is_undone_and_frees_the_write_lock() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("vault.db");
        let db = Database::open(&path).unwrap();
        db.with_conn(|c| Ok(c.execute_batch("CREATE TABLE t (a INTEGER)")?))
            .unwrap();

        let failed = db.with_conn(|c| -> Result<()> {
            c.execute_batch("BEGIN IMMEDIATE; INSERT INTO t VALUES (1);")?;
            anyhow::bail!("gave up half way")
        });
        assert_eq!(failed.unwrap_err().to_string(), "gave up half way");
        let forgot =
            db.with_conn(|c| Ok(c.execute_batch("BEGIN IMMEDIATE; INSERT INTO t VALUES (2);")?));
        assert!(forgot.is_err(), "an unfinished change is not a success");

        let other = Connection::open(&path).unwrap();
        other
            .busy_timeout(std::time::Duration::from_millis(50))
            .unwrap();
        other.execute("INSERT INTO t VALUES (3)", []).unwrap();
        assert_eq!(rows(&db), 1, "only the finished write is there");
    }

    #[test]
    fn a_panic_inside_a_transaction_does_not_put_it_back_in_the_pool() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("vault.db");
        let db = Database::open(&path).unwrap();
        db.with_conn(|c| Ok(c.execute_batch("CREATE TABLE t (a INTEGER)")?))
            .unwrap();
        let panicking = db.clone();
        let joined = std::thread::spawn(move || {
            let _ = panicking.with_conn(|c| -> Result<()> {
                c.execute_batch("BEGIN IMMEDIATE; INSERT INTO t VALUES (1);")?;
                panic!("inside a transaction")
            });
        })
        .join();
        assert!(joined.is_err());

        let other = Connection::open(&path).unwrap();
        other
            .busy_timeout(std::time::Duration::from_millis(50))
            .unwrap();
        other.execute("INSERT INTO t VALUES (3)", []).unwrap();
        assert_eq!(rows(&db), 1);
    }

    /// Mutation: `auto_vacuum` set after `journal_mode=WAL` again.
    #[test]
    fn a_new_database_can_give_space_back_without_being_rebuilt() {
        let dir = tempfile::TempDir::new().unwrap();
        let conn = SqliteConnectionManager::file(dir.path().join("new.db"))
            .connect()
            .unwrap();
        conn.execute_batch("CREATE TABLE t (a INTEGER)").unwrap();
        let mode: i64 = conn
            .query_row("PRAGMA auto_vacuum", [], |r| r.get(0))
            .unwrap();
        assert_eq!(mode, 2);
        let journal: String = conn
            .query_row("PRAGMA journal_mode", [], |r| r.get(0))
            .unwrap();
        assert_eq!(journal, "wal");
    }
}

#[cfg(test)]
mod idle_connection_tests {
    use super::*;

    /// Mutation: `min_idle(Some(0))` removed. r2d2 then keeps `max_size` connections open, so every
    /// `Database::open` (several call sites open one per call) made eight connections, each with
    /// its own page cache and a 64 MB map of the file, and kept them for ten idle minutes.
    #[test]
    fn opening_the_database_does_not_open_a_full_pool() {
        let dir = tempfile::TempDir::new().unwrap();
        let db = Database::open(&dir.path().join("vault.db")).unwrap();
        db.with_conn(|c| Ok(c.execute_batch("SELECT 1")?)).unwrap();
        let state = db.pool.state();
        assert!(
            state.connections <= 1,
            "a freshly opened database holds {} connections",
            state.connections
        );
    }

    /// Mutation: `min_idle(Some(0))` becomes `Some(1)`. A reserve connection is replaced on a
    /// background thread as soon as it is taken, and that connect raced with the first
    /// read-then-write transaction after an open ("database is locked", code 517; the backup
    /// roundtrip test for topics failed about one run in twelve). Nothing may open a connection
    /// behind the caller's back: after the work is done the pool holds only what was asked for.
    #[test]
    fn nothing_connects_behind_the_callers_back() {
        let dir = tempfile::TempDir::new().unwrap();
        let db = Database::open(&dir.path().join("vault.db")).unwrap();
        db.with_conn(|c| Ok(c.execute_batch("SELECT 1")?)).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(500));
        assert_eq!(
            db.pool.state().connections,
            1,
            "a background connect opened a second connection"
        );
    }

    /// The other half of the same change: a burst still gets its parallel connections, up to the
    /// pool's size, because they are opened on demand.
    #[test]
    fn a_burst_of_readers_still_opens_what_it_needs() {
        let dir = tempfile::TempDir::new().unwrap();
        let db = Database::open(&dir.path().join("vault.db")).unwrap();
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(4));
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let db = db.clone();
                let barrier = barrier.clone();
                std::thread::spawn(move || {
                    db.with_conn(|c| {
                        // All four hold a connection at the same moment, so the pool must give four.
                        barrier.wait();
                        Ok(c.execute_batch("SELECT 1")?)
                    })
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap().unwrap();
        }
        assert!(db.pool.state().connections >= 4);
    }

    /// The reserve is given up when a write really meets "database or disk is full". SQLite
    /// raises the same error when the file reaches `max_page_count`, which makes it testable
    /// without filling a disk.
    #[test]
    fn a_write_refused_for_space_frees_the_reserve_so_the_next_one_lands() {
        use hq_core::disk_reserve::{create, held_bytes, reserve_path};
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("vault.db");
        let db = Database::open(&path).unwrap();
        create(&reserve_path(&path), 1024 * 1024).unwrap();

        let outcome = db.with_conn(|c| {
            c.execute_batch("CREATE TABLE fill (v BLOB)")?;
            let pages: i64 = c.query_row("PRAGMA page_count", [], |r| r.get(0))?;
            c.pragma_update(None, "max_page_count", pages + 8)?;
            for _ in 0..200 {
                c.execute("INSERT INTO fill (v) VALUES (zeroblob(4096))", [])?;
            }
            Ok(())
        });
        let err = outcome.expect_err("the size limit must refuse the writes");
        assert!(crate::disk_guard::is_disk_full(&err), "{err:#}");
        assert_eq!(held_bytes(&reserve_path(&path)), 0, "the reserve was freed");

        // The reserve being gone is what lets later writes land on a real full disk; here the
        // limit is per connection, so the proof is that nothing else broke.
        db.with_conn(|c| Ok(c.execute_batch("SELECT 1")?)).unwrap();
    }

    #[test]
    fn an_error_that_is_not_about_space_leaves_the_reserve_alone() {
        use hq_core::disk_reserve::{create, held_bytes, reserve_path};
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("vault.db");
        let db = Database::open(&path).unwrap();
        create(&reserve_path(&path), 1024 * 1024).unwrap();
        assert!(
            db.with_conn(|c| Ok(c.execute_batch("SELECT * FROM no_such_table")?))
                .is_err()
        );
        assert_eq!(held_bytes(&reserve_path(&path)), 1024 * 1024);
    }
}

#[cfg(all(test, unix))]
mod one_database_per_path_tests {
    use super::*;

    /// Mutation: `open` builds a new pool on every call. The disk guard is built once per open,
    /// so two handles that share it share the pool.
    #[test]
    fn opening_the_same_file_twice_shares_one_pool() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("vault.db");
        let a = Database::open(&path).unwrap();
        let b = Database::open(&path).unwrap();
        assert!(std::sync::Arc::ptr_eq(
            a.guard.as_ref().unwrap(),
            b.guard.as_ref().unwrap()
        ));
        // Reading the paired machines asks this way twice for each reply.
        let c = Database::open_existing(&path).unwrap();
        assert!(std::sync::Arc::ptr_eq(
            a.guard.as_ref().unwrap(),
            c.guard.as_ref().unwrap()
        ));
    }

    #[test]
    fn a_database_replaced_at_the_same_path_is_opened_afresh() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("vault.db");
        let first = Database::open(&path).unwrap();
        first
            .with_conn(|c| Ok(c.execute_batch("CREATE TABLE marker (x);")?))
            .unwrap();
        std::fs::remove_file(&path).unwrap();
        let second = Database::open(&path).unwrap();
        let has_marker: i64 = second
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE name = 'marker'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(has_marker, 0, "a fresh file, not the old pool");
    }
}

#[cfg(test)]
mod deadline_tests {
    use super::*;
    use std::time::{Duration, Instant};

    const ENDLESS: &str =
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n) SELECT COUNT(*) FROM n";

    /// Mutation: the progress handler goes. The count then never returns.
    #[test]
    fn a_statement_still_running_at_the_deadline_is_stopped_and_the_connection_is_left_clean() {
        let db = Database::open_memory().unwrap();
        let started = Instant::now();
        let out: Result<i64> = db.with_conn_until(started + Duration::from_millis(100), |c| {
            Ok(c.query_row(ENDLESS, [], |r| r.get(0))?)
        });
        assert!(out.is_err());
        assert!(started.elapsed() < Duration::from_secs(20));

        // The same pool, with no deadline left on any of its connections.
        for _ in 0..16 {
            let sum: i64 = db
                .with_conn(|c| {
                    Ok(c.query_row(
                        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n
                          WHERE i < 10000) SELECT SUM(i) FROM n",
                        [],
                        |r| r.get(0),
                    )?)
                })
                .unwrap();
            assert_eq!(sum, 50_005_000);
        }
    }

    #[test]
    fn work_whose_time_is_already_up_is_not_started() {
        let db = Database::open_memory().unwrap();
        let mut ran = false;
        let out = db.with_conn_until(Instant::now(), |_| {
            ran = true;
            Ok(())
        });
        assert!(out.is_err() && !ran);
    }
}
