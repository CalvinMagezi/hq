//! Unlocking the computer with a password the owner stored on it. The password is kept by the
//! system (the Mac Keychain), is set only from the computer itself, never crosses the network and
//! is never returned or logged. It is typed only while the system says the screen is locked, so it
//! cannot land in whatever window happens to be open.

use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::{Value, json};

use crate::{Display, Fail, Key, Screen};

/// Wrong tries in a row before HQ stops typing, so it never locks the account by trying on.
pub(crate) const STRIKES: u32 = 2;
/// How long the lock screen gets to show its password box, and to answer.
const SETTLE_MS: u64 = 1000;
const POLL_MS: u64 = 250;
const POLLS: u32 = 24;
const MAX_PASSWORD_CHARS: usize = 200;

/// The lock of a computer HQ knows how to open.
pub(crate) trait Lock: Sync {
    /// Whether the screen is locked now, or `None` when the system will not say.
    fn locked(&self) -> Option<bool>;
    /// Whether a password is stored, found without reading it.
    fn is_set(&self) -> bool;
    fn password(&self) -> Option<String>;
    fn store(&self, password: &str) -> Result<(), Fail>;
    fn forget(&self) -> Result<(), Fail>;
}

fn none() -> Fail {
    (
        "unsupported",
        "HQ can only unlock a Mac, not this computer".into(),
    )
}

fn known(lock: &dyn Lock) -> Result<bool, Fail> {
    lock.locked().ok_or((
        "unsupported",
        "HQ cannot tell whether this computer is locked, so it types nothing".into(),
    ))
}

fn done(was_locked: bool) -> Value {
    json!({ "locked": false, "was_locked": was_locked })
}

/// Types the stored password into the lock screen, once.
pub(crate) fn unlock(screen: &mut dyn Screen, strikes: &AtomicU32) -> Result<Value, Fail> {
    let lock = screen.lock().ok_or_else(none)?;
    if !known(lock)? {
        return Ok(done(false));
    }
    if strikes.load(Ordering::SeqCst) >= STRIKES {
        return Err((
            "unlock_paused",
            "The stored password did not work twice, so HQ stopped trying. Store it again on the Mac: hq host screen-password".into(),
        ));
    }
    let password = lock.password().ok_or((
        "unlock_not_set",
        "No password is stored on this Mac. On the Mac, run: hq host screen-password".into(),
    ))?;
    screen.wake();
    // Moving the pointer ends a screen saver and brings up the password box.
    let displays = screen.displays()?;
    if let Some(Display {
        x,
        y,
        width,
        height,
        ..
    }) = displays.iter().find(|d| d.main).or(displays.first())
    {
        let middle = (x + (*width as i32) / 2, y + (*height as i32) / 2);
        screen.pointer(middle, None)?;
        screen.pointer((middle.0 + 8, middle.1 + 8), None)?;
    }
    screen.pause(SETTLE_MS);
    // Someone at the computer may have opened it while we waited.
    if !known(lock)? {
        return Ok(done(true));
    }
    screen.text(&password)?;
    screen.pause(100);
    let pressed = screen.key(Key::Return, true);
    screen.key(Key::Return, false)?;
    pressed?;
    for _ in 0..POLLS {
        screen.pause(POLL_MS);
        if !known(lock)? {
            strikes.store(0, Ordering::SeqCst);
            return Ok(done(true));
        }
    }
    strikes.fetch_add(1, Ordering::SeqCst);
    Err((
        "unlock_failed",
        "The Mac did not unlock. The stored password may be wrong, or macOS did not take the typing".into(),
    ))
}

/// Keeps a new password, or says why it will not.
pub(crate) fn store(
    screen: &mut dyn Screen,
    params: &Value,
    strikes: &AtomicU32,
) -> Result<Value, Fail> {
    let lock = screen.lock().ok_or_else(none)?;
    let password = params
        .get("password")
        .and_then(Value::as_str)
        .filter(|p| {
            !p.is_empty()
                && p.chars().count() <= MAX_PASSWORD_CHARS
                && !p.chars().any(char::is_control)
        })
        .ok_or(("invalid", "that is not a password HQ can type".to_string()))?;
    lock.store(password)?;
    strikes.store(0, Ordering::SeqCst);
    Ok(json!({ "unlock": true }))
}

pub(crate) fn forget(screen: &mut dyn Screen) -> Result<Value, Fail> {
    screen.lock().ok_or_else(none)?.forget()?;
    Ok(json!({ "unlock": false }))
}
