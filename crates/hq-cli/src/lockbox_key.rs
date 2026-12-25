//! Which Lockbox this program uses, and where this machine keeps the key that opens it.
//!
//! | Machine | The key is in |
//! |---|---|
//! | Android | the app's Android Keystore, handed over once at start on standard input |
//! | macOS | the Keychain |
//! | Linux | an owner-only file outside the Lockbox folder |
//! | Windows | nowhere yet: nothing can be put in |

use std::sync::{Arc, OnceLock};

use hq_core::config::HqConfig;
use hq_lockbox::{KeySource, Lockbox, MasterKey, OnceKey};

/// Set by the phone app when the first line on standard input is the key. Standard input and not a
/// variable: every process of the same user can read a program's variables for as long as it runs.
const ON_STDIN: &str = "HQ_LOCKBOX_KEY_STDIN";
/// A key is 44 characters; anything longer is not one.
const MAX_LINE: u64 = 200;

static HANDED_OVER: OnceLock<MasterKey> = OnceLock::new();

/// Takes the key the app hands over. Called from `main` before any thread exists.
pub fn take_from_stdin() {
    if std::env::var_os(ON_STDIN).is_none() {
        return;
    }
    // SAFETY: called from main() before the tokio runtime is built, so no other threads exist yet.
    // A child of this one must not wait for a line of its own.
    unsafe { std::env::remove_var(ON_STDIN) };
    if let Some(key) = read_key(&mut std::io::stdin().lock()) {
        let _ = HANDED_OVER.set(key);
    }
}

fn read_key(input: &mut impl std::io::Read) -> Option<MasterKey> {
    // One byte at a time: what follows the line, if anything, is not this function's to take.
    let mut line = zeroize::Zeroizing::new(Vec::with_capacity(MAX_LINE as usize));
    let mut byte = [0u8; 1];
    while (line.len() as u64) < MAX_LINE && input.read(&mut byte).ok()? == 1 && byte[0] != b'\n' {
        line.push(byte[0]);
    }
    MasterKey::from_text(std::str::from_utf8(&line).ok()?)
}

/// Sets the Lockbox of this process. It opens nothing and asks for nothing.
pub fn install() {
    hq_lockbox::install(Lockbox::new(HqConfig::hq_dir().join("lockbox"), source()));
}

fn source() -> Arc<dyn KeySource> {
    if let Some(key) = HANDED_OVER.get() {
        return Arc::new(OnceKey(key.clone()));
    }
    machine_source()
}

#[cfg(target_os = "android")]
fn machine_source() -> Arc<dyn KeySource> {
    Arc::new(hq_lockbox::NoKey("the phone app has to be updated first"))
}

#[cfg(target_os = "macos")]
fn machine_source() -> Arc<dyn KeySource> {
    Arc::new(Keychain)
}

#[cfg(all(unix, not(any(target_os = "android", target_os = "macos"))))]
fn machine_source() -> Arc<dyn KeySource> {
    Arc::new(hq_lockbox::FileKey(
        HqConfig::hq_dir().join("secrets/lockbox.key"),
    ))
}

#[cfg(not(unix))]
fn machine_source() -> Arc<dyn KeySource> {
    Arc::new(hq_lockbox::NoKey("Windows is not supported yet"))
}

#[cfg(target_os = "macos")]
struct Keychain;

#[cfg(target_os = "macos")]
impl Keychain {
    const SERVICE: &'static str = "hq.secrets.lockbox";
    const NAME: &'static str = "KEY";
}

#[cfg(target_os = "macos")]
impl KeySource for Keychain {
    fn load(&self) -> hq_lockbox::Result<Option<MasterKey>> {
        let no = |e: hq_host::secrets::SecretDeliverError| {
            hq_lockbox::LockboxError::NoKey(e.to_string())
        };
        let vault = hq_host::secret_targets::system_vault().map_err(no)?;
        let Some(text) = vault.get(Self::SERVICE, Self::NAME).map_err(no)? else {
            return Ok(None);
        };
        let text = zeroize::Zeroizing::new(text);
        MasterKey::from_text(&text)
            .map(Some)
            .ok_or_else(|| hq_lockbox::LockboxError::NoKey("its Keychain entry is damaged".into()))
    }

    fn save(&self, key: &MasterKey) -> hq_lockbox::Result<()> {
        let no = |e: hq_host::secrets::SecretDeliverError| {
            hq_lockbox::LockboxError::NoKey(e.to_string())
        };
        hq_host::secret_targets::system_vault()
            .map_err(no)?
            .put(Self::SERVICE, Self::NAME, &key.to_text())
            .map_err(no)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_is_the_first_line_and_nothing_after_it_is_taken() {
        let key = MasterKey::generate();
        let text = format!("{}\nnext line", key.to_text().as_str());
        let mut input = std::io::Cursor::new(text.into_bytes());
        let got = read_key(&mut input).unwrap();
        assert_eq!(got.to_text().as_str(), key.to_text().as_str());
        let mut rest = String::new();
        std::io::Read::read_to_string(&mut input, &mut rest).unwrap();
        assert_eq!(rest, "next line");
    }

    #[test]
    fn a_line_that_is_not_a_key_is_no_key() {
        for bad in ["", "\n", "short\n", &"a".repeat(5_000)] {
            assert!(read_key(&mut bad.as_bytes()).is_none());
        }
    }
}
