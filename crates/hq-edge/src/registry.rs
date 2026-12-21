//! Which devices the edge forwards for. The forwarder only sees the [`Registry`] trait, so the
//! pairing protocol's device store can replace the allowlist file without touching it.

use std::{
    collections::{HashMap, HashSet},
    io::{Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

use iroh::{EndpointId, RelayUrl};

use crate::{LABEL_BYTES, identity::ensure_private_dir};

/// How long a read of the allowlist is trusted before the file is checked again. It is also the
/// longest a revoked device keeps a new connection.
pub const RELOAD_EVERY: Duration = Duration::from_secs(1);
const PRIVATE_FILE_MODE: u32 = 0o600;
const GROUP_OTHER_WRITE_BITS: u32 = 0o022;

/// A device the edge may forward to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registered {
    pub id: EndpointId,
    /// The relay this device uses as its home, when it is not the edge's own.
    pub relay: Option<RelayUrl>,
}

/// The lookup the forwarder and the co-hosted relay make. Implementations answer from memory or a
/// cache: both are called on every connection, and a sweep asks about every known device each second.
pub trait Registry: Send + Sync + 'static {
    /// The device whose name label is `label` (see [`device_label`]), if it is registered.
    fn lookup(&self, label: &str) -> Option<Registered>;
    /// Whether `id` is a registered device (the relay admits only these and the edge itself).
    fn is_registered(&self, id: &EndpointId) -> bool;
    /// Whether the registry could be read completely. While it cannot, `lookup` and
    /// `is_registered` answer "no" to everyone (new connections are refused), but the sweeps that
    /// close connections to devices that have left must not read that as a mass revocation.
    fn is_readable(&self) -> bool {
        true
    }
    /// Records the relay a registered device says it is reachable through (`None`: the edge's
    /// own). Returns whether the device was on the list and the line was written. A registry that
    /// cannot record leaves things as they are.
    fn set_relay(&self, _id: &EndpointId, _relay: Option<&RelayUrl>) -> bool {
        false
    }
}

/// The DNS label a device is reached at: the first [`LABEL_BYTES`] bytes of its endpoint id as
/// lowercase hex. The device builds its own name with this same function.
pub fn device_label(id: &EndpointId) -> String {
    hex::encode(&id.as_bytes()[..LABEL_BYTES])
}

#[derive(Debug, thiserror::Error)]
pub enum ListError {
    #[error("{0} is not a plain file")]
    NotPlain(PathBuf),
    #[error("{0} is not owned by the user running the edge")]
    WrongOwner(PathBuf),
    #[error("{0} can be written by others; chmod 600 it")]
    WritableByOthers(PathBuf),
    #[error("the directory {0} can be written by others or belongs to another user")]
    UntrustedDir(PathBuf),
    #[error("line {line}: {why}")]
    BadLine { line: usize, why: String },
    #[error("devices {first} and {second} share the name label {label}; remove one of them")]
    Collision {
        first: String,
        second: String,
        label: String,
    },
    #[error("{0} is already on the list")]
    Duplicate(String),
    #[error("could not read or write the list: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Default)]
struct Snapshot {
    by_label: HashMap<String, Registered>,
    ids: HashSet<EndpointId>,
}

/// A text file with one device per line: `<64 hex endpoint id> [relay URL]`, `#` starts a comment.
///
/// The file must be a plain file owned by the user running the edge and not writable by others,
/// and it must parse completely: anything else makes the registry empty (nobody is forwarded)
/// until it is fixed, because a list the edge cannot fully trust is not a list to forward by.
pub struct AllowlistFile {
    path: PathBuf,
    owner: u32,
    state: Mutex<State>,
}

struct State {
    checked: Instant,
    snapshot: Snapshot,
    /// The last refusal that was logged, so a list that stays bad is reported once, not every second.
    last_error: Option<String>,
}

impl AllowlistFile {
    /// Opens the list and reads it once. A bad list is an error here, at start-up, rather than a
    /// log line on the first connection.
    pub fn open(path: impl Into<PathBuf>) -> Result<Self, ListError> {
        let path = path.into();
        // SAFETY: geteuid has no preconditions and cannot fail.
        let owner = unsafe { libc::geteuid() };
        let snapshot = read_snapshot(&path, owner)?;
        Ok(Self {
            path,
            owner,
            state: Mutex::new(State {
                checked: Instant::now(),
                snapshot,
                last_error: None,
            }),
        })
    }

    fn with_fresh<T>(&self, f: impl FnOnce(&Snapshot, bool) -> T) -> T {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.checked.elapsed() >= RELOAD_EVERY {
            match read_snapshot(&self.path, self.owner) {
                Ok(snapshot) => {
                    state.snapshot = snapshot;
                    state.last_error = None;
                }
                Err(e) => {
                    let why = e.to_string();
                    if state.last_error.as_deref() != Some(&why) {
                        tracing::warn!("the device list is refused, nobody is forwarded: {why}");
                    }
                    state.last_error = Some(why);
                    state.snapshot = Snapshot::default();
                }
            }
            state.checked = Instant::now();
        }
        f(&state.snapshot, state.last_error.is_none())
    }
}

impl Registry for AllowlistFile {
    fn lookup(&self, label: &str) -> Option<Registered> {
        self.with_fresh(|s, _| s.by_label.get(label).cloned())
    }

    fn is_registered(&self, id: &EndpointId) -> bool {
        self.with_fresh(|s, _| s.ids.contains(id))
    }

    fn is_readable(&self) -> bool {
        self.with_fresh(|_, readable| readable)
    }

    fn set_relay(&self, id: &EndpointId, relay: Option<&RelayUrl>) -> bool {
        match set_device_relay(&self.path, id, relay) {
            Ok(found) => found,
            Err(e) => {
                tracing::warn!("could not record a device's relay: {e}");
                false
            }
        }
    }
}

fn read_snapshot(path: &Path, owner: u32) -> Result<Snapshot, ListError> {
    build(read_entries(path, owner)?)
}

/// Indexes the entries by label and id, refusing two devices that share a label.
fn build(entries: Vec<Registered>) -> Result<Snapshot, ListError> {
    build_with(entries, device_label)
}

fn build_with(
    entries: Vec<Registered>,
    label_of: impl Fn(&EndpointId) -> String,
) -> Result<Snapshot, ListError> {
    let mut snapshot = Snapshot::default();
    for entry in entries {
        let label = label_of(&entry.id);
        if let Some(other) = snapshot.by_label.get(&label) {
            return Err(ListError::Collision {
                first: other.id.fmt_short().to_string(),
                second: entry.id.fmt_short().to_string(),
                label,
            });
        }
        snapshot.ids.insert(entry.id);
        snapshot.by_label.insert(label, entry);
    }
    Ok(snapshot)
}

/// Opens the list without following a symlink, checks the open file's kind, owner and mode (so
/// there is no gap between the check and the read), then parses it. A missing file is an empty list.
fn read_entries(path: &Path, owner: u32) -> Result<Vec<Registered>, ListError> {
    check_dir(path, owner)?;
    read_file(path, owner)
}

fn read_file(path: &Path, owner: u32) -> Result<Vec<Registered>, ListError> {
    let mut file = match std::fs::OpenOptions::new()
        .read(true)
        // O_NONBLOCK so that a FIFO cannot hang the open; it is refused as not a plain file below.
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) if e.raw_os_error() == Some(libc::ELOOP) => {
            return Err(ListError::NotPlain(path.to_owned()));
        }
        Err(e) => return Err(e.into()),
    };
    let meta = file.metadata()?;
    if !meta.file_type().is_file() {
        return Err(ListError::NotPlain(path.to_owned()));
    }
    if meta.uid() != owner {
        return Err(ListError::WrongOwner(path.to_owned()));
    }
    if meta.permissions().mode() & GROUP_OTHER_WRITE_BITS != 0 {
        return Err(ListError::WritableByOthers(path.to_owned()));
    }
    let mut text = String::new();
    file.read_to_string(&mut text)?;
    parse(&text)
}

/// The directory holding the list must be one only this user (or root) can change.
fn check_dir(path: &Path, owner: u32) -> Result<(), ListError> {
    let dir = path.parent().unwrap_or(Path::new("."));
    if crate::identity::dir_is_trusted(dir, owner)? {
        return Ok(());
    }
    Err(ListError::UntrustedDir(dir.to_owned()))
}

fn parse(text: &str) -> Result<Vec<Registered>, ListError> {
    let mut entries = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        let line = index + 1;
        let content = raw.split('#').next().unwrap_or("").trim();
        if content.is_empty() {
            continue;
        }
        let mut fields = content.split_whitespace();
        let bad = |why: &str| ListError::BadLine {
            line,
            why: why.into(),
        };
        let id: EndpointId = fields
            .next()
            .unwrap_or_default()
            .parse()
            .map_err(|_| bad("not an endpoint id (64 hex characters)"))?;
        let relay = fields
            .next()
            .map(|url| url.parse::<RelayUrl>())
            .transpose()
            .map_err(|_| bad("not a relay URL"))?;
        if fields.next().is_some() {
            return Err(bad("expected an endpoint id and at most a relay URL"));
        }
        entries.push(Registered { id, relay });
    }
    Ok(entries)
}

/// Serializes the writers of the list (`hq edge allow`, `hq edge revoke`, and an invitation's
/// relay record): each reads the list, changes it and writes it back, so two at once could lose
/// one change. Readers take no lock; they see either the old file or the new one.
struct WriteLock(#[allow(dead_code)] std::fs::File);

impl WriteLock {
    fn take(path: &Path) -> Result<Self, ListError> {
        use std::os::fd::AsRawFd;
        if let Some(dir) = path.parent() {
            ensure_private_dir(dir).map_err(|e| std::io::Error::other(e.to_string()))?;
        }
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .custom_flags(libc::O_NOFOLLOW)
            .mode(PRIVATE_FILE_MODE)
            .open(path.with_extension("lock"))?;
        // SAFETY: flock takes a file descriptor this process owns and has no other preconditions.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(Self(file))
    }
}

/// Adds a device to the list at `path`, which `hq edge allow` calls. The existing list must be
/// valid and the device new and without a name collision.
pub fn allow_device(path: &Path, device: Registered) -> Result<(), ListError> {
    refuse_fragment(device.relay.as_ref())?;
    let _lock = WriteLock::take(path)?;
    // SAFETY: geteuid has no preconditions and cannot fail.
    let owner = unsafe { libc::geteuid() };
    let mut entries = read_entries(path, owner)?;
    if entries.iter().any(|e| e.id == device.id) {
        return Err(ListError::Duplicate(device.id.to_string()));
    }
    entries.push(device.clone());
    build(entries)?;
    if let Some(dir) = path.parent() {
        ensure_private_dir(dir).map_err(|e| std::io::Error::other(e.to_string()))?;
    }
    let mut text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e.into()),
    };
    // The list may not end in a newline (an editor left it so): without one, the new id would
    // join the last line, or vanish into a trailing comment.
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&device.id.to_string());
    if let Some(relay) = &device.relay {
        text.push(' ');
        text.push_str(&relay.to_string());
    }
    text.push('\n');
    // A whole new file renamed over the list, as a revoke writes it: an append in place could be
    // read half written, and the edge refuses a list it cannot parse (every device, briefly).
    replace_file(path, text.as_bytes())
}

/// Removes a device from the list. Returns whether it was there. Open connections to it are cut
/// within a second.
pub fn revoke_device(path: &Path, id: &EndpointId) -> Result<bool, ListError> {
    let _lock = WriteLock::take(path)?;
    // SAFETY: geteuid has no preconditions and cannot fail.
    let owner = unsafe { libc::geteuid() };
    read_entries(path, owner)?;
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.into()),
    };
    let mut kept = String::new();
    let mut removed = false;
    for raw in text.lines() {
        let first = raw
            .split('#')
            .next()
            .unwrap_or("")
            .split_whitespace()
            .next();
        if first.is_some_and(|f| f.parse::<EndpointId>().is_ok_and(|line_id| line_id == *id)) {
            removed = true;
            continue;
        }
        kept.push_str(raw);
        kept.push('\n');
    }
    if removed {
        replace_file(path, kept.as_bytes())?;
    }
    Ok(removed)
}

/// Records the relay a registered device uses as its home, replacing the one on its line (and
/// keeping a trailing `#` note). Returns whether the device was on the list. Written the way a
/// revoke is: a whole new file, synced, then renamed over the list, so a reader never sees half
/// of it, and under the writers' lock.
pub fn set_device_relay(
    path: &Path,
    id: &EndpointId,
    relay: Option<&RelayUrl>,
) -> Result<bool, ListError> {
    refuse_fragment(relay)?;
    let _lock = WriteLock::take(path)?;
    // SAFETY: geteuid has no preconditions and cannot fail.
    let owner = unsafe { libc::geteuid() };
    read_entries(path, owner)?;
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e.into()),
    };
    let mut out = String::new();
    let mut found = false;
    for raw in text.lines() {
        let first = raw
            .split('#')
            .next()
            .unwrap_or("")
            .split_whitespace()
            .next();
        if first.is_some_and(|f| f.parse::<EndpointId>().is_ok_and(|line_id| line_id == *id)) {
            found = true;
            out.push_str(&id.to_string());
            if let Some(relay) = relay {
                out.push(' ');
                out.push_str(&relay.to_string());
            }
            // The operator's note on the line stays.
            if let Some(at) = raw.find('#') {
                out.push(' ');
                out.push_str(&raw[at..]);
            }
            out.push('\n');
            continue;
        }
        out.push_str(raw);
        out.push('\n');
    }
    if found {
        // An operator replaces the list atomically without taking the lock: if the file is not
        // what was read, give up (the device asks again) rather than undo their change.
        return replace_file_if(path, out.as_bytes(), Some(&text));
    }
    Ok(found)
}

/// A relay URL with a `#` is a comment on the line when it is read back, a different URL from the
/// one written, so it is refused.
fn refuse_fragment(relay: Option<&RelayUrl>) -> Result<(), ListError> {
    match relay {
        Some(r) if r.to_string().contains('#') => Err(ListError::BadLine {
            line: 0,
            why: "a relay URL cannot contain #".into(),
        }),
        _ => Ok(()),
    }
}

/// A fresh file written whole and synced before it replaces the list.
fn replace_file(path: &Path, bytes: &[u8]) -> Result<(), ListError> {
    replace_file_if(path, bytes, None).map(|_| ())
}

/// As [`replace_file`], but with `expected` given, renames only if the list still holds exactly
/// that text just before the rename. Returns whether it replaced the list.
fn replace_file_if(path: &Path, bytes: &[u8], expected: Option<&str>) -> Result<bool, ListError> {
    let tmp = path.with_extension("tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(PRIVATE_FILE_MODE)
        .open(&tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    if let Some(expected) = expected
        && std::fs::read_to_string(path).ok().as_deref() != Some(expected)
    {
        let _ = std::fs::remove_file(&tmp);
        return Ok(false);
    }
    std::fs::rename(&tmp, path)?;
    Ok(true)
}

/// Reads the list for display (`hq edge list`).
pub fn list_devices(path: &Path) -> Result<Vec<Registered>, ListError> {
    // SAFETY: geteuid has no preconditions and cannot fail.
    let owner = unsafe { libc::geteuid() };
    read_entries(path, owner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh::SecretKey;
    use std::os::unix::fs::symlink;

    fn id() -> EndpointId {
        SecretKey::generate().public()
    }

    fn write(path: &Path, text: &str, mode: u32) {
        std::fs::write(path, text).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn the_label_is_sixteen_lowercase_hex_characters_of_the_id() {
        let id = id();
        let label = device_label(&id);
        assert_eq!(label.len(), 16);
        assert!(id.to_string().starts_with(&label));
        assert_eq!(label, label.to_ascii_lowercase());
    }

    #[test]
    fn registered_devices_are_found_by_label_and_by_id() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("devices.txt");
        let (a, b) = (id(), id());
        write(
            &path,
            &format!("# the phone\n{a}\n\n{b} https://relay.example.com # home\n"),
            0o600,
        );
        let list = AllowlistFile::open(&path).unwrap();
        assert_eq!(list.lookup(&device_label(&a)).unwrap().id, a);
        let found = list.lookup(&device_label(&b)).unwrap();
        assert_eq!(
            found.relay.unwrap().to_string(),
            "https://relay.example.com/"
        );
        assert!(list.is_registered(&a));
        assert!(!list.is_registered(&id()));
        assert!(list.lookup("0000000000000000").is_none());
    }

    #[test]
    fn a_list_that_is_not_trusted_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("devices.txt");
        let a = id();

        write(&path, &format!("{a}\n"), 0o666);
        assert!(matches!(
            AllowlistFile::open(&path),
            Err(ListError::WritableByOthers(_))
        ));

        std::fs::remove_file(&path).unwrap();
        let real = dir.path().join("real.txt");
        write(&real, &format!("{a}\n"), 0o600);
        symlink(&real, &path).unwrap();
        assert!(matches!(
            AllowlistFile::open(&path),
            Err(ListError::NotPlain(_))
        ));
    }

    #[test]
    fn a_list_owned_by_someone_else_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("devices.txt");
        write(&path, "", 0o600);
        // Reading it as though another user ran the edge is the same check as a foreign owner.
        // SAFETY: geteuid has no preconditions and cannot fail.
        let someone_else = unsafe { libc::geteuid() } + 1;
        assert!(matches!(
            read_file(&path, someone_else),
            Err(ListError::WrongOwner(_))
        ));
    }

    #[test]
    fn two_devices_with_one_label_are_refused() {
        // Two real keys sharing a 64-bit prefix cannot be made, so the labeler is replaced by one
        // that gives every device the same label.
        let entries = vec![
            Registered {
                id: id(),
                relay: None,
            },
            Registered {
                id: id(),
                relay: None,
            },
        ];
        assert!(matches!(
            build_with(entries.clone(), |_| "same".into()),
            Err(ListError::Collision { .. })
        ));
        assert!(build_with(entries, device_label).is_ok());
    }

    #[test]
    fn allow_survives_a_list_without_a_final_newline_or_ending_in_a_comment() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("devices.txt");
        let (a, b, c) = (id(), id(), id());
        write(&path, &a.to_string(), 0o600); // no trailing newline
        allow_device(&path, Registered { id: b, relay: None }).unwrap();
        let ids: Vec<_> = list_devices(&path).unwrap().iter().map(|d| d.id).collect();
        assert_eq!(ids, vec![a, b], "the new id must not join the last line");

        write(&path, &format!("{a}\n# the phone"), 0o600); // ends in a comment, no newline
        allow_device(&path, Registered { id: c, relay: None }).unwrap();
        let ids: Vec<_> = list_devices(&path).unwrap().iter().map(|d| d.id).collect();
        assert_eq!(
            ids,
            vec![a, c],
            "the new id must not vanish into the comment"
        );
    }

    /// An append in place can be read half written; a reader of the list must only ever see the
    /// old file or the new one.
    #[test]
    fn allow_replaces_the_list_instead_of_appending_to_it() {
        use std::os::unix::fs::MetadataExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("devices.txt");
        let (a, b) = (id(), id());
        write(&path, &format!("{a}\n"), 0o600);
        let before = std::fs::metadata(&path).unwrap().ino();
        let mut reader = std::fs::File::open(&path).unwrap();
        allow_device(&path, Registered { id: b, relay: None }).unwrap();
        let mut seen = String::new();
        reader.read_to_string(&mut seen).unwrap();
        assert_eq!(
            seen,
            format!("{a}\n"),
            "an open reader keeps the whole old list"
        );
        assert_ne!(std::fs::metadata(&path).unwrap().ino(), before);
        let ids: Vec<_> = list_devices(&path).unwrap().iter().map(|d| d.id).collect();
        assert_eq!(ids, vec![a, b]);
        assert!(!path.with_extension("tmp").exists());
    }

    #[test]
    fn revoking_from_a_list_that_does_not_exist_says_not_found_not_an_io_error() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!revoke_device(&dir.path().join("devices.txt"), &id()).unwrap());
    }

    #[test]
    fn a_fifo_in_place_of_the_list_is_refused_and_does_not_hang() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("devices.txt");
        let c_path = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
        // SAFETY: c_path is a valid NUL-terminated path for the duration of the call.
        assert_eq!(unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) }, 0);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(matches!(
                AllowlistFile::open(&path),
                Err(ListError::NotPlain(_))
            ));
        });
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5)),
            Ok(true),
            "opening a FIFO must fail, not block"
        );
    }

    #[test]
    fn a_list_that_is_not_a_regular_file_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("devices.txt");
        std::fs::create_dir(&path).unwrap();
        assert!(matches!(
            AllowlistFile::open(&path),
            Err(ListError::NotPlain(_))
        ));
    }

    #[test]
    fn a_list_in_a_directory_others_can_write_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("devices.txt");
        write(&path, &format!("{}\n", id()), 0o600);
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o777)).unwrap();
        assert!(matches!(
            AllowlistFile::open(&path),
            Err(ListError::UntrustedDir(_))
        ));
    }

    #[test]
    fn a_collision_names_short_ids_not_whole_ones() {
        let (a, b) = (id(), id());
        let entries = vec![
            Registered { id: a, relay: None },
            Registered { id: b, relay: None },
        ];
        let message = build_with(entries, |_| "same".into())
            .err()
            .unwrap()
            .to_string();
        assert!(!message.contains(&a.to_string()), "{message}");
    }

    #[test]
    fn bad_lines_name_their_line() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("devices.txt");
        write(&path, &format!("{}\nnot-an-id\n", id()), 0o600);
        match AllowlistFile::open(&path) {
            Err(ListError::BadLine { line: 2, .. }) => {}
            other => panic!("expected a bad line 2, got {:?}", other.err()),
        }
    }

    #[test]
    fn allow_then_revoke_round_trips_and_a_change_is_picked_up() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("devices.txt");
        let a = id();
        allow_device(&path, Registered { id: a, relay: None }).unwrap();
        assert!(matches!(
            allow_device(&path, Registered { id: a, relay: None }),
            Err(ListError::Duplicate(_))
        ));
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            PRIVATE_FILE_MODE
        );
        let live = AllowlistFile::open(&path).unwrap();
        assert!(live.is_registered(&a));

        assert!(revoke_device(&path, &a).unwrap());
        assert!(!revoke_device(&path, &a).unwrap());
        std::thread::sleep(RELOAD_EVERY + Duration::from_millis(100));
        assert!(!live.is_registered(&a), "a revoked device must drop out");
        assert!(list_devices(&path).unwrap().is_empty());
    }

    #[test]
    fn a_relay_with_a_fragment_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let path = dir.path().join("devices.txt");
        let a = id();
        allow_device(&path, Registered { id: a, relay: None }).unwrap();
        let url: RelayUrl = "https://relay.example.com/#x".parse().unwrap();
        assert!(set_device_relay(&path, &a, Some(&url)).is_err());
        let again = Registered {
            id: id(),
            relay: Some(url),
        };
        assert!(allow_device(&path, again).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), format!("{a}\n"));
    }

    #[test]
    fn a_list_replaced_meanwhile_is_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let path = dir.path().join("devices.txt");
        let a = id();
        allow_device(&path, Registered { id: a, relay: None }).unwrap();
        // The operator's replacement lands after the read: the stale rewrite must give up.
        let stale = format!("{a}\n");
        let new = id();
        write(&path, &format!("{new}\n"), 0o600);
        let done = replace_file_if(
            &path,
            format!("{a} https://r.example.com\n").as_bytes(),
            Some(&stale),
        );
        assert!(!done.unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), format!("{new}\n"));
    }
}
