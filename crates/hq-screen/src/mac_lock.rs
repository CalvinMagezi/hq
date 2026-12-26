//! The Mac's lock: whether the screen is locked (the window server says), the stored password (a
//! Keychain item only this program may read without the system asking the person), and keeping the
//! Mac reachable on mains power while a password is stored.

use std::process::{Child, Command, Stdio};
use std::sync::Mutex;

use objc2_core_foundation::{CFBoolean, CFDictionary, CFNumber, CFString, CFType};
use objc2_core_graphics::CGSessionCopyCurrentDictionary;
use security_framework::item::{ItemClass, ItemSearchOptions};
use security_framework::passwords::{
    delete_generic_password, get_generic_password, set_generic_password,
};

use crate::Fail;
use crate::unlock::Lock;

const SERVICE: &str = "agent-hq.screen-unlock";
/// `errSecItemNotFound`.
const NOT_FOUND: i32 = -25300;

fn account() -> String {
    std::env::var("USER").unwrap_or_else(|_| "owner".into())
}

fn refused(what: &str, e: security_framework::base::Error) -> Fail {
    (
        "screen_failed",
        format!("the Keychain would not {what}: {e}"),
    )
}

pub(crate) struct MacLock;

impl Lock for MacLock {
    fn locked(&self) -> Option<bool> {
        let session = CGSessionCopyCurrentDictionary()?;
        // SAFETY: the session dictionary has CFString keys and CF values.
        let session: &CFDictionary<CFString, CFType> = unsafe { session.cast_unchecked() };
        // The key is only there while the screen is locked.
        let Some(value) = session.get(&CFString::from_static_str("CGSSessionScreenIsLocked"))
        else {
            return Some(false);
        };
        value
            .downcast_ref::<CFBoolean>()
            .map(CFBoolean::as_bool)
            .or_else(|| {
                value
                    .downcast_ref::<CFNumber>()
                    .and_then(CFNumber::as_i32)
                    .map(|n| n != 0)
            })
    }

    fn is_set(&self) -> bool {
        ItemSearchOptions::new()
            .class(ItemClass::generic_password())
            .service(SERVICE)
            .account(&account())
            .load_attributes(true)
            .search()
            .is_ok_and(|found| !found.is_empty())
    }

    fn password(&self) -> Option<String> {
        String::from_utf8(get_generic_password(SERVICE, &account()).ok()?).ok()
    }

    fn store(&self, password: &str) -> Result<(), Fail> {
        // A fresh item, so the program allowed to read it is the one storing it now.
        self.forget()?;
        set_generic_password(SERVICE, &account(), password.as_bytes())
            .map_err(|e| refused("keep the password", e))?;
        hold_reachable();
        Ok(())
    }

    fn forget(&self) -> Result<(), Fail> {
        match delete_generic_password(SERVICE, &account()) {
            Err(e) if e.code() != NOT_FOUND => Err(refused("forget the password", e)),
            _ => {
                hold_reachable();
                Ok(())
            }
        }
    }
}

static REACHABLE: Mutex<Option<Child>> = Mutex::new(None);

/// A sleeping Mac cannot be reached, so while a password is stored it does not sleep by itself on
/// mains power (`caffeinate -s` does nothing on battery). Ends with this process.
pub(crate) fn hold_reachable() {
    let mut held = REACHABLE.lock().unwrap_or_else(|e| e.into_inner());
    let running = held
        .as_mut()
        .is_some_and(|c| c.try_wait().is_ok_and(|done| done.is_none()));
    match (MacLock.is_set(), running) {
        (true, false) => {
            *held = Command::new("/usr/bin/caffeinate")
                .args(["-s", "-w", &std::process::id().to_string()])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .ok();
        }
        (false, true) => {
            if let Some(mut child) = held.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
        _ => {}
    }
}
